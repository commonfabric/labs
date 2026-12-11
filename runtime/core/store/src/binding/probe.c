/* Forward to the default SQLite VFS and observe writes and syncs per thread. */

#include <sqlite3.h>
#include <stddef.h>
#include <stdint.h>

typedef struct {
    sqlite3_file file;
    const sqlite3_io_methods *methods;
} ObservedFile;

static sqlite3_vfs vfs;
static sqlite3_vfs *original_vfs;
static _Thread_local uint64_t bytes_written;
static _Thread_local uint64_t syncs;
static _Thread_local uint64_t full_syncs;

static sqlite3_file *underlying(sqlite3_file *file) {
    return (sqlite3_file *)((ObservedFile *)file + 1);
}

#define FORWARD(name, declaration, arguments)                              \
    static int name declaration {                                         \
        return ((ObservedFile *)file)->methods->x##name arguments;          \
    }

FORWARD(Close, (sqlite3_file *file), (underlying(file)))
FORWARD(Read, (sqlite3_file *file, void *buffer, int size, sqlite3_int64 offset),
        (underlying(file), buffer, size, offset))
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

static int Write(sqlite3_file *file, const void *buffer, int size, sqlite3_int64 offset) {
    int result = ((ObservedFile *)file)->methods->xWrite(underlying(file), buffer, size, offset);
    if (result == SQLITE_OK) bytes_written += (uint64_t)size;
    return result;
}

static int Sync(sqlite3_file *file, int flags) {
    syncs++;
    if ((flags & 0x0f) == SQLITE_SYNC_FULL) full_syncs++;
    return ((ObservedFile *)file)->methods->xSync(underlying(file), flags);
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
    sqlite3_file *inner = underlying(file);
    int result = original_vfs->xOpen(original_vfs, path, inner, flags, actual);
    if (inner->pMethods != NULL) {
        ((ObservedFile *)file)->methods = inner->pMethods;
        file->pMethods = inner->pMethods->iVersion >= 2 ? &methods_v2 : &methods_v1;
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

void cf_store_probe_counts(uint64_t counts[3]) {
    counts[0] = bytes_written;
    counts[1] = syncs;
    counts[2] = full_syncs;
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
