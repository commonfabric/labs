/* Observe SQLite I/O and bound WAL writes. */

#include <sqlite3.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#ifdef __APPLE__
#include <fcntl.h>
#include <unistd.h>
#endif

typedef struct {
    sqlite3_file file;
    const sqlite3_io_methods *methods;
    int wal_frame_size;
    sqlite3_int64 wal_limit_bytes;
    sqlite3_int64 wal_first_frame;
    int wal_limit_hit;
    int wal_pad_commit;
    int wal_commit_reserved;
#ifdef __APPLE__
    const char *wal_path;
#endif
} ObservedFile;

static sqlite3_vfs vfs;
static sqlite3_vfs *original_vfs;
static _Thread_local uint64_t bytes_read;
static _Thread_local uint64_t bytes_written;
static _Thread_local uint64_t syncs;
static _Thread_local uint64_t full_syncs;
#ifdef __APPLE__
static _Thread_local int verify_fullfsync;
static _Thread_local uint64_t fullfsync_success;

void cf_store_begin_fullfsync_verification(void) {
    fullfsync_success = 0;
    verify_fullfsync = 1;
}

uint64_t cf_store_end_fullfsync_verification(void) {
    verify_fullfsync = 0;
    return fullfsync_success;
}
#endif

static sqlite3_file *underlying(sqlite3_file *file) {
    return (sqlite3_file *)((ObservedFile *)file + 1);
}

#define FORWARD(name, declaration, arguments)                              \
    static int name declaration {                                         \
        return ((ObservedFile *)file)->methods->x##name arguments;          \
    }

FORWARD(Close, (sqlite3_file *file), (underlying(file)))
FORWARD(Truncate, (sqlite3_file *file, sqlite3_int64 size),
        (underlying(file), size))
FORWARD(FileSize, (sqlite3_file *file, sqlite3_int64 *size),
        (underlying(file), size))
FORWARD(Lock, (sqlite3_file *file, int flags), (underlying(file), flags))
FORWARD(Unlock, (sqlite3_file *file, int flags), (underlying(file), flags))
FORWARD(CheckReservedLock, (sqlite3_file *file, int *result),
        (underlying(file), result))
FORWARD(FileControl, (sqlite3_file *file, int command, void *arg),
        (underlying(file), command, arg))
FORWARD(SectorSize, (sqlite3_file *file), (underlying(file)))
FORWARD(DeviceCharacteristics, (sqlite3_file *file), (underlying(file)))
FORWARD(ShmMap,
        (sqlite3_file *file, int page, int size, int extend, void volatile **result),
        (underlying(file), page, size, extend, result))
FORWARD(ShmLock, (sqlite3_file *file, int offset, int size, int flags),
        (underlying(file), offset, size, flags))
FORWARD(ShmUnmap, (sqlite3_file *file, int remove), (underlying(file), remove))

static void ShmBarrier(sqlite3_file *file) {
    ((ObservedFile *)file)->methods->xShmBarrier(underlying(file));
}

static int Read(sqlite3_file *file, void *buffer, int size, sqlite3_int64 offset) {
    int result = ((ObservedFile *)file)->methods->xRead(underlying(file), buffer, size, offset);
    if (result == SQLITE_OK) bytes_read += (uint64_t)size;
    return result;
}

enum { WAL_HEADER_SIZE = 32, WAL_FRAME_HEADER_SIZE = 24 };

static int exceeds_wal_budget(ObservedFile *file, const unsigned char *buffer,
                              int size, sqlite3_int64 offset) {
    if (file->wal_frame_size == 0 || offset < WAL_HEADER_SIZE) return 0;
    if (file->wal_first_frame == 0) file->wal_first_frame = offset;

    sqlite3_int64 end = offset + size;
    // With cache spill off, SQLite writes consecutive frames. A nonzero
    // database size in the frame header marks the commit. Reserve any sector
    // padding before publishing that header, so rejection can only leave
    // uncommitted frames in the WAL. Padding repeats the commit mark.
    if (!file->wal_commit_reserved && size == WAL_FRAME_HEADER_SIZE &&
        (offset - WAL_HEADER_SIZE) % file->wal_frame_size == 0 &&
        (buffer[4] || buffer[5] || buffer[6] || buffer[7])) {
        end = offset + file->wal_frame_size;
        sqlite3_file *inner = underlying(&file->file);
        if (file->wal_pad_commit) {
            int sector = file->methods->xSectorSize(inner);
            if (sector < 32) sector = 512;
            if (sector > 65536) sector = 65536;
            sqlite3_int64 boundary = (end + sector - 1) / sector * sector;
            end += (boundary - end + file->wal_frame_size - 1) /
                   file->wal_frame_size * file->wal_frame_size;
        }
        file->wal_commit_reserved = 1;
    }
    return end - file->wal_first_frame > file->wal_limit_bytes;
}

static int Write(sqlite3_file *file, const void *buffer, int size, sqlite3_int64 offset) {
    ObservedFile *observed = (ObservedFile *)file;
    if (exceeds_wal_budget(observed, buffer, size, offset)) {
        observed->wal_limit_hit = 1;
        return SQLITE_FULL;
    }
    int result = observed->methods->xWrite(underlying(file), buffer, size, offset);
    if (result == SQLITE_OK) bytes_written += (uint64_t)size;
    return result;
}

static int Sync(sqlite3_file *file, int flags) {
    ObservedFile *observed = (ObservedFile *)file;
    syncs++;
    int result = observed->methods->xSync(underlying(file), flags);
    if (result == SQLITE_OK && (flags & 0x0f) == SQLITE_SYNC_FULL) {
        full_syncs++;
#ifdef __APPLE__
        // Verify the WAL can complete a full flush even when SQLite's sync
        // reports success after falling back to fsync. WAL locks live in shm.
        if (verify_fullfsync && observed->wal_path != NULL) {
            int fd = open(observed->wal_path, O_RDWR | O_CLOEXEC);
            if (fd >= 0) {
                if (fcntl(fd, F_FULLFSYNC, 0) == 0) fullfsync_success++;
                close(fd);
            }
        }
#endif
    }
    return result;
}

static const sqlite3_io_methods methods_v1 = {
    .iVersion = 1,
    .xClose = Close, .xRead = Read, .xWrite = Write, .xTruncate = Truncate,
    .xSync = Sync, .xFileSize = FileSize, .xLock = Lock, .xUnlock = Unlock,
    .xCheckReservedLock = CheckReservedLock, .xFileControl = FileControl,
    .xSectorSize = SectorSize, .xDeviceCharacteristics = DeviceCharacteristics,
};

static const sqlite3_io_methods methods_v2 = {
    .iVersion = 2,
    .xClose = Close, .xRead = Read, .xWrite = Write, .xTruncate = Truncate,
    .xSync = Sync, .xFileSize = FileSize, .xLock = Lock, .xUnlock = Unlock,
    .xCheckReservedLock = CheckReservedLock, .xFileControl = FileControl,
    .xSectorSize = SectorSize, .xDeviceCharacteristics = DeviceCharacteristics,
    .xShmMap = ShmMap, .xShmLock = ShmLock, .xShmBarrier = ShmBarrier,
    .xShmUnmap = ShmUnmap,
};

static int Open(sqlite3_vfs *wrapper, const char *path, sqlite3_file *file, int flags, int *actual) {
    (void)wrapper;
    memset(file, 0, sizeof(ObservedFile));
    sqlite3_file *inner = underlying(file);
    int result = original_vfs->xOpen(original_vfs, path, inner, flags, actual);
    if (inner->pMethods != NULL) {
        ((ObservedFile *)file)->methods = inner->pMethods;
        file->pMethods = inner->pMethods->iVersion >= 2 ? &methods_v2 : &methods_v1;
#ifdef __APPLE__
        // SQLite keeps the xOpen filename alive until xClose.
        if (flags & SQLITE_OPEN_WAL) ((ObservedFile *)file)->wal_path = path;
#endif
    }
    return result;
}

int cf_store_install_probe(void) {
    original_vfs = sqlite3_vfs_find(NULL);
    if (original_vfs == NULL) return SQLITE_ERROR;
    vfs = *original_vfs;
    vfs.pNext = NULL;
    vfs.zName = "cf_store_observed";
    vfs.szOsFile += sizeof(ObservedFile);
    vfs.xOpen = Open;
    return sqlite3_vfs_register(&vfs, 0);
}

void cf_store_probe_counts(uint64_t counts[4]) {
    counts[0] = bytes_read;
    counts[1] = bytes_written;
    counts[2] = syncs;
    counts[3] = full_syncs;
}

int cf_store_budget_begin(sqlite3 *db, int page_size, int frames) {
    sqlite3_file *main = NULL;
    int rc = sqlite3_file_control(db, "main", SQLITE_FCNTL_FILE_POINTER, &main);
    if (rc != SQLITE_OK) return rc;
    sqlite3_file *wal = NULL;
    rc = sqlite3_file_control(db, "main", SQLITE_FCNTL_JOURNAL_POINTER, &wal);
    if (rc != SQLITE_OK) return rc;
    if (main == NULL || wal == NULL || wal->pMethods != &methods_v2) return SQLITE_ERROR;
    ObservedFile *file = (ObservedFile *)wal;
    file->wal_frame_size = page_size + WAL_FRAME_HEADER_SIZE;
    file->wal_limit_bytes = (sqlite3_int64)frames * file->wal_frame_size;
    file->wal_first_frame = 0;
    file->wal_limit_hit = 0;
    file->wal_commit_reserved = 0;
    // SQLite takes the padding policy from the main file and the sector size
    // from the WAL file.
    file->wal_pad_commit = !(main->pMethods->xDeviceCharacteristics(main) &
                             SQLITE_IOCAP_POWERSAFE_OVERWRITE);
    return SQLITE_OK;
}

int cf_store_budget_end(sqlite3 *db) {
    sqlite3_file *wal = NULL;
    int rc = sqlite3_file_control(db, "main", SQLITE_FCNTL_JOURNAL_POINTER, &wal);
    if (rc != SQLITE_OK || wal == NULL || wal->pMethods != &methods_v2) return 0;
    ObservedFile *file = (ObservedFile *)wal;
    file->wal_frame_size = 0;
    return file->wal_limit_hit;
}

static _Thread_local int wal_frames;

static int ObserveWal(void *context, sqlite3 *db, const char *name, int frames) {
    (void)context;
    (void)db;
    (void)name;
    wal_frames = frames;
    return SQLITE_OK;
}

void cf_store_watch_wal(sqlite3 *db) {
    sqlite3_wal_hook(db, ObserveWal, NULL);
}

int cf_store_take_wal_frames(void) {
    int frames = wal_frames;
    wal_frames = 0;
    return frames;
}
