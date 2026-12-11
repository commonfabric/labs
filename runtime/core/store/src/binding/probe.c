/* Observe SQLite I/O, bound WAL writes, and resolve ties between indexed blob prefixes. */

#include <sqlite3.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

typedef struct {
    sqlite3_file file;
    const sqlite3_io_methods *methods;
    int wal_frame_size;
    sqlite3_int64 wal_limit_bytes;
    sqlite3_int64 wal_first_frame;
    int wal_limit_hit;
    int wal_pad_commit;
} ObservedFile;

static sqlite3_vfs vfs;
static sqlite3_vfs *original_vfs;
static _Thread_local uint64_t bytes_read;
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
    // uncommitted frames in the WAL.
    if (size == WAL_FRAME_HEADER_SIZE &&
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

// On macOS the bundled unixSync passes SQLITE_SYNC_FULL to full_fsync,
// which attempts fcntl(F_FULLFSYNC) and falls back to fsync on failure.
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
    memset(file, 0, sizeof(ObservedFile));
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

static _Thread_local uint64_t comparison_rows;
static _Thread_local uint64_t comparison_steps;
static _Thread_local int comparison_failed;

void cf_store_probe_counts(uint64_t counts[6]) {
    counts[0] = bytes_read;
    counts[1] = bytes_written;
    counts[2] = syncs;
    counts[3] = full_syncs;
    counts[4] = comparison_rows;
    counts[5] = comparison_steps;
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

enum { DIGEST_SIZE = 32, INDEX_PREFIX_SIZE = 512 };

typedef struct {
    const unsigned char *bytes;
    int len;
    const unsigned char *hash;
} ValueKey;

static int value_key(ValueKey *key, int len, const void *data) {
    const unsigned char *bytes = data;
    if (len < 1) return 0;
    key->bytes = bytes + 1;
    if (bytes[0] == 0) {
        key->len = len - 1;
        key->hash = NULL;
        return 1;
    }
    if (bytes[0] == 1 && len == 1 + INDEX_PREFIX_SIZE + DIGEST_SIZE) {
        key->len = INDEX_PREFIX_SIZE;
        key->hash = bytes + 1 + INDEX_PREFIX_SIZE;
        return 1;
    }
    return 0;
}

static int compare_bytes(const void *a, int na, const void *b, int nb) {
    int order = memcmp(a, b, na < nb ? na : nb);
    return order ? order : (na > nb) - (na < nb);
}

static int resolve_key(sqlite3 *db, ValueKey *key, sqlite3_stmt **stmt) {
    if (key->hash == NULL) return 1;
    int rc = sqlite3_prepare_v2(db, "SELECT bytes FROM blobs WHERE hash = ?",
                               -1, stmt, NULL);
    if (rc != SQLITE_OK) return 0;
    rc = sqlite3_bind_blob(*stmt, 1, key->hash, DIGEST_SIZE, SQLITE_STATIC);
    if (rc != SQLITE_OK) return 0;
    rc = sqlite3_step(*stmt);
    comparison_steps += sqlite3_stmt_status(*stmt, SQLITE_STMTSTATUS_VM_STEP, 0);
    if (rc != SQLITE_ROW) return 0;
    comparison_rows++;
    int len = sqlite3_column_bytes(*stmt, 0);
    const void *bytes = sqlite3_column_blob(*stmt, 0);
    if (len <= key->len || bytes == NULL || memcmp(bytes, key->bytes, key->len)) return 0;
    key->bytes = bytes;
    key->len = len;
    return 1;
}

static int CompareValue(void *context, int na, const void *a, int nb, const void *b) {
    sqlite3 *db = context;
    ValueKey x, y;
    if (value_key(&x, na, a) && value_key(&y, nb, b)) {
        int order = memcmp(x.bytes, y.bytes, x.len < y.len ? x.len : y.len);
        if (order) return order;
        if (x.len <= y.len && x.hash == NULL) {
            return x.len < y.len || y.hash != NULL ? -1 : 0;
        }
        if (y.len <= x.len && y.hash == NULL) return 1;
        if (x.hash != NULL && y.hash != NULL && !memcmp(x.hash, y.hash, DIGEST_SIZE)) return 0;

        // The nested statements share the caller's snapshot and only read
        // the hash-keyed blob table. The index stores at most 512 key bytes
        // and a digest, even when a tie requires comparing the full values.
        sqlite3_stmt *xs = NULL;
        sqlite3_stmt *ys = NULL;
        int ok = resolve_key(db, &x, &xs) && resolve_key(db, &y, &ys);
        if (ok) order = compare_bytes(x.bytes, x.len, y.bytes, y.len);
        sqlite3_finalize(xs);
        sqlite3_finalize(ys);
        if (ok) return order;
    }
    // Collations lack an error return. Interrupt the enclosing statement
    // and report the specific error at the Rust binding boundary.
    comparison_failed = 1;
    sqlite3_interrupt(db);
    return compare_bytes(a, na, b, nb);
}

int cf_store_install_collation(sqlite3 *db) {
    return sqlite3_create_collation(db, "cf_value", SQLITE_UTF8, db, CompareValue);
}

int cf_store_take_comparison_error(void) {
    int failed = comparison_failed;
    comparison_failed = 0;
    return failed;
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
