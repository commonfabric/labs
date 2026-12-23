/* Observe SQLite I/O and bound WAL writes. */

#include <sqlite3.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#if defined(__APPLE__) || defined(__linux__)
#include <errno.h>
#include <fcntl.h>
#include <unistd.h>

/* SQLite's file-control interface exposes sqlite3_file, but no Unix fd.
 * This prefix of the bundled unixFile must match the pinned amalgamation. */
#if SQLITE_VERSION_NUMBER != 3046000
#error Recheck the bundled SQLite unixFile layout before upgrading
#endif
typedef struct {
    sqlite3_file file;
    sqlite3_vfs *vfs;
    void *inode;
    int fd;
    unsigned char lock;
    unsigned short flags;
} UnixFilePrefix;

enum { UNIX_DIRSYNC = 0x08 };
static int (*open_directory)(const char *, int *);
#endif

typedef struct {
    sqlite3_file file;
    const sqlite3_io_methods *methods;
    int is_wal;
    int has_written;
#if CF_TEST_IO
    int entries;
    unsigned dirty_pages;
#endif
    int wal_frame_size;
    sqlite3_int64 wal_limit_bytes;
    sqlite3_int64 wal_first_frame;
    int wal_limit_hit;
    int wal_abort_unconfirmed;
    int wal_pad_commit;
    int wal_commit_reserved;
    const char *path;
#ifdef CF_MEASURE
    int passthrough;
#endif
#if defined(__APPLE__) || defined(__linux__)
    sqlite3_int64 last_synced_wal_size;
    sqlite3_int64 wal_write_end;
    int wal_header_unsynced;
    sqlite3_int64 wal_unsynced_commit;
    int synced_fd;
#endif
} ObservedFile;

static sqlite3_file *underlying(sqlite3_file *file);

#if CF_TEST_IO
#include <stdatomic.h>
static sqlite3_vfs test_vfs;
static sqlite3_io_methods test_methods_v1, test_methods_v2;
static _Atomic uint64_t process_syncs, entry_syncs, process_opens, process_reads;

// A test can identify two restore tables by the offsets of their root pages.
static _Atomic int64_t watched_pages[2];
static _Atomic uint64_t page_syncs[2];

void cf_store_watch_pages(int64_t first, int64_t second) {
    watched_pages[0] = first;
    watched_pages[1] = second;
}

void cf_store_page_syncs(uint64_t *counts) {
    counts[0] = page_syncs[0];
    counts[1] = page_syncs[1];
}

// The default VFS keeps SQLite's own write and sync semantics. Count the
// SERVER-48 database separately from its rollback journal and the space WAL.
static int TestWrite(sqlite3_file *file, const void *buffer, int size, sqlite3_int64 offset) {
    ObservedFile *observed = (ObservedFile *)file;
    int result = observed->methods->xWrite(underlying(file), buffer, size, offset);
    if (result == SQLITE_OK && observed->entries && offset > 0) {
        for (int i = 0; i < 2; i++) {
            if (offset == watched_pages[i]) observed->dirty_pages |= 1u << i;
        }
    }
    return result;
}

static int TestSync(sqlite3_file *file, int flags) {
    ObservedFile *observed = (ObservedFile *)file;
    int result = observed->methods->xSync(underlying(file), flags);
    if (result == SQLITE_OK) {
        process_syncs++;
        if (observed->entries) {
            uint64_t sync = ++entry_syncs;
            for (int i = 0; i < 2; i++) {
                if (observed->dirty_pages & (1u << i)) page_syncs[i] = sync;
            }
            observed->dirty_pages = 0;
        }
    }
    return result;
}
#endif

static sqlite3_vfs vfs;
#ifdef CF_MEASURE
static sqlite3_vfs passthrough;
typedef void (*IoObserver)(const char *, int, int);
static IoObserver observer;

static void observe(sqlite3_file *file, int read, int written) {
    if (observer && ((ObservedFile *)file)->path)
        observer(((ObservedFile *)file)->path, read, written);
}
#else
#define observe(file, read, written) ((void)0)
#endif
static sqlite3_vfs *original_vfs;
static _Thread_local uint64_t database_opens;
static _Thread_local uint64_t bytes_read;
static _Thread_local uint64_t bytes_written;
static _Thread_local uint64_t syncs;
static _Thread_local uint64_t full_syncs;
#if defined(__APPLE__) || defined(__linux__)
enum {
    FAIL_COMMIT_SYNC = 1,
    FAIL_WAL_CLEANUP = 2,
    FAIL_WAL_CLEANUP_SYNC = 3,
    FAIL_SYNCED_RECORD = 4,
};
static _Thread_local int fail_fullfsync;

void cf_store_fail_fullfsync(int fail) {
    fail_fullfsync = fail;
}
#endif

static sqlite3_file *underlying(sqlite3_file *file) {
    return (sqlite3_file *)((ObservedFile *)file + 1);
}

#define FORWARD(name, declaration, arguments)                              \
    static int name declaration {                                         \
        return ((ObservedFile *)file)->methods->x##name arguments;          \
    }

static int Close(sqlite3_file *file) {
    ObservedFile *observed = (ObservedFile *)file;
#if defined(__APPLE__) || defined(__linux__)
    if (observed->synced_fd >= 0) close(observed->synced_fd);
    observed->synced_fd = -1;
#endif
    return observed->methods->xClose(underlying(file));
}

static int Truncate(sqlite3_file *file, sqlite3_int64 size) {
    /* A negative count marks a file mutation without a byte payload. */
    observe(file, 0, -1);
    return ((ObservedFile *)file)->methods->xTruncate(underlying(file), size);
}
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
    if (result == SQLITE_OK) {
        observe(file, size, 0);
#ifdef CF_MEASURE
        if (!((ObservedFile *)file)->passthrough)
#endif
            bytes_read += (uint64_t)size;
#if CF_TEST_IO
        process_reads += (uint64_t)size;
#endif
    }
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

#if defined(__APPLE__) || defined(__linux__)
/* Finds the first commit frame written since the last sync. SQLite repeats
 * the frame when it pads a sector, and a sync can cut the last repeat. */
static void note_commit(ObservedFile *file, const unsigned char *buffer,
                        int size, sqlite3_int64 offset) {
    if (offset == 0) {
        file->wal_header_unsynced = 1;
        file->wal_unsynced_commit = 0;
    } else if (size == WAL_FRAME_HEADER_SIZE) {
        // A transaction that fails before its sync leaves its offsets to the
        // next one.
        if (offset <= file->wal_unsynced_commit) file->wal_unsynced_commit = 0;
        if (file->wal_unsynced_commit == 0 &&
            (buffer[4] || buffer[5] || buffer[6] || buffer[7])) {
            file->wal_unsynced_commit = offset;
        }
    }
}
#endif

static int Write(sqlite3_file *file, const void *buffer, int size, sqlite3_int64 offset) {
    ObservedFile *observed = (ObservedFile *)file;
    observe(file, 0, size);
#ifdef CF_MEASURE
    if (observed->passthrough)
        return observed->methods->xWrite(underlying(file), buffer, size, offset);
#endif
    if (exceeds_wal_budget(observed, buffer, size, offset)) {
        observed->wal_limit_hit = 1;
        return SQLITE_FULL;
    }
    sqlite3_file *inner = underlying(file);
    int starts_cycle = offset == 0 && size == WAL_HEADER_SIZE;
    // A connection without a guard is checked only at its first write.
    int starts_transaction = observed->wal_frame_size != 0
        ? offset == observed->wal_first_frame : !observed->has_written;
    if (observed->is_wal && (starts_cycle || starts_transaction)) {
        // A new header starts a cycle after SQLite has checkpointed the old
        // one. A transaction's first frame follows the last commit, and a
        // transaction that failed can have left frames there. Remove the old
        // frames before any offset can be partly overwritten. A commit mark
        // above an old page would read as damage after a crash.
        sqlite3_int64 length = 0;
        int rc = observed->methods->xFileSize(inner, &length);
        if (rc != SQLITE_OK) return rc;
        if (length > offset) {
            rc = observed->methods->xTruncate(inner, offset);
            if (rc != SQLITE_OK) return rc;
        }
    }
    int result = observed->methods->xWrite(inner, buffer, size, offset);
    if (result == SQLITE_OK) {
        observed->has_written = 1;
        bytes_written += (uint64_t)size;
#if defined(__APPLE__) || defined(__linux__)
        if (observed->is_wal) note_commit(observed, buffer, size, offset);
        if (observed->wal_frame_size != 0) {
            // The first write under the WAL writer lock gives the logical
            // end of the prior log. A restarted WAL begins at offset zero.
            if (observed->wal_write_end == 0) {
                observed->last_synced_wal_size = offset;
            }
            if (offset + size > observed->wal_write_end) {
                observed->wal_write_end = offset + size;
            }
        }
#endif
    }
    return result;
}

#if defined(__APPLE__) || defined(__linux__)
static int persist(int fd) {
#ifdef __APPLE__
    return fcntl(fd, F_FULLFSYNC, 0);
#else
    return fsync(fd);
#endif
}

static int sync_directory(ObservedFile *file, char *inner) {
    unsigned short control;
    char *bytes = inner + offsetof(UnixFilePrefix, flags);
    memcpy(&control, bytes, sizeof(control));
    if (!(control & UNIX_DIRSYNC)) return SQLITE_OK;

    int fd = -1;
    if (open_directory(file->path, &fd) != SQLITE_OK || fd < 0)
        return SQLITE_IOERR_DIR_FSYNC;
    int rc = fsync(fd);
    if (close(fd) != 0 || rc != 0) return SQLITE_IOERR_DIR_FSYNC;
    control &= ~UNIX_DIRSYNC;
    memcpy(bytes, &control, sizeof(control));
    return SQLITE_OK;
}

/** Persists removal or invalidation of a failed commit's WAL tail. */
static int discard_unsynced_wal(ObservedFile *file, int fd) {
    sqlite3_file *inner = underlying(&file->file);
    sqlite3_int64 restore_size = file->last_synced_wal_size;
    if (fail_fullfsync == FAIL_WAL_CLEANUP ||
        file->methods->xTruncate(inner, restore_size) != SQLITE_OK) {
        // Recovery stops at an invalid WAL magic number or frame page number.
        const unsigned char zero[4] = {0};
        int result = fail_fullfsync == FAIL_WAL_CLEANUP ? SQLITE_IOERR_WRITE :
            file->methods->xWrite(inner, zero, sizeof(zero), restore_size);
        if (result != SQLITE_OK) return result;
    }

    // Persist the cleanup so crash recovery cannot replay the failed commit.
    if (fail_fullfsync == FAIL_WAL_CLEANUP_SYNC ||
        persist(fd) != 0) {
        return SQLITE_IOERR_FSYNC;
    }
    full_syncs++;
    return SQLITE_OK;
}

/* Returns -1 with errno set to ENOENT when no store has prepared a record. */
static int open_synced(const ObservedFile *file) {
    int stem = (int)strlen(file->path) - (int)strlen("-wal");
    char *name = sqlite3_mprintf("%.*s-synced", stem, file->path);
    if (name == NULL) {
        errno = ENOMEM;
        return -1;
    }
    int fd = open(name, O_WRONLY | O_CLOEXEC);
    int error = errno;
    sqlite3_free(name);
    errno = error;
    return fd;
}

static uint32_t big_endian(const unsigned char *bytes) {
    return (uint32_t)bytes[0] << 24 | (uint32_t)bytes[1] << 16 |
           (uint32_t)bytes[2] << 8 | bytes[3];
}

static void put_big_endian(unsigned char *bytes, uint32_t value) {
    for (int i = 0; i < 4; i++) bytes[i] = (unsigned char)(value >> (24 - 8 * i));
}

/* Records the end of the commit whose sync just returned (STORE-62). The
 * layout matches `Synced` in park/synced.rs. The caller holds the WAL writer
 * lock and SQLite has not published the commit, so no checkpoint copies a
 * frame that the record leaves out. */
static int record_commit(ObservedFile *file, sqlite3_int64 commit) {
    if (fail_fullfsync == FAIL_SYNCED_RECORD) return SQLITE_IOERR_WRITE;
    if (file->synced_fd < 0) {
        file->synced_fd = open_synced(file);
        if (file->synced_fd < 0)
            return errno == ENOENT ? SQLITE_OK : SQLITE_IOERR_WRITE;
    }
    unsigned char header[WAL_FRAME_HEADER_SIZE];
    int rc = file->methods->xRead(underlying(&file->file), header, sizeof(header), 0);
    if (rc != SQLITE_OK) return rc;
    uint64_t end = (uint64_t)commit + WAL_FRAME_HEADER_SIZE + big_endian(header + 8);

    unsigned char record[32] = "cfsynced";
    memcpy(record + 8, header + 16, 8);
    put_big_endian(record + 16, (uint32_t)(end >> 32));
    put_big_endian(record + 20, (uint32_t)end);
    uint32_t a = 0, b = 0;
    for (int i = 0; i < 24; i += 8) {
        a += big_endian(record + i) + b;
        b += big_endian(record + i + 4) + a;
    }
    put_big_endian(record + 24, a);
    put_big_endian(record + 28, b);
    if (pwrite(file->synced_fd, record, sizeof(record), 0) != sizeof(record))
        return SQLITE_IOERR_WRITE;
    bytes_written += sizeof(record);
    return SQLITE_OK;
}

/* A checkpoint calls this after it has chosen its frames and before it copies
 * them. The database file then never holds part of a commit that recovery
 * could discard. */
static int sync_record(ObservedFile *file) {
    int fd = open_synced(file);
    if (fd < 0) return errno == ENOENT ? SQLITE_OK : SQLITE_IOERR_FSYNC;
    int rc = persist(fd) == 0 ? SQLITE_OK : SQLITE_IOERR_FSYNC;
    close(fd);
    if (rc != SQLITE_OK) return rc;
    observe(&file->file, 0, 0);
    syncs++;
    full_syncs++;
#if CF_TEST_IO
    process_syncs++;
#endif
    return SQLITE_OK;
}
#endif

static int Sync(sqlite3_file *file, int flags) {
    ObservedFile *observed = (ObservedFile *)file;
    int full = (flags & 0x0f) == SQLITE_SYNC_FULL;
    observe(file, 0, 0);
#ifdef CF_MEASURE
    if (observed->passthrough)
        return observed->methods->xSync(underlying(file), flags);
#endif
    syncs++;
#if CF_TEST_IO
    process_syncs++;
#endif
#if defined(__APPLE__) || defined(__linux__)
    // SQLite can request SQLITE_SYNC_NORMAL for a FULL synchronous WAL.
    if (full || observed->is_wal) {
        char *inner = (char *)underlying(file);
        int fd;
        memcpy(&fd, inner + offsetof(UnixFilePrefix, fd), sizeof(fd));
        sqlite3_int64 commit = observed->wal_unsynced_commit;
        int header_only = observed->wal_header_unsynced && commit == 0;
        observed->wal_unsynced_commit = 0;
        observed->wal_header_unsynced = 0;
        int fail = fail_fullfsync && fail_fullfsync != FAIL_SYNCED_RECORD;
        int rc = fail || persist(fd) != 0
            ? SQLITE_IOERR_FSYNC : sync_directory(observed, inner);
        if (rc != SQLITE_OK) {
            // A checkpoint sync can run on a connection that never wrote
            // these frames. Cleanup belongs to the writer holding the lock.
            if (observed->wal_frame_size != 0 &&
                observed->wal_write_end > observed->last_synced_wal_size) {
                int result = discard_unsynced_wal(observed, fd);
                if (result != SQLITE_OK) {
                    observed->wal_abort_unconfirmed = 1;
                    sqlite3_log(result, "Cannot persist WAL cleanup for %s",
                                observed->path);
                }
            }
            return rc;
        }
        if (observed->wal_frame_size != 0 && observed->wal_write_end != 0) {
            observed->last_synced_wal_size = observed->wal_write_end;
        }
        full_syncs++;
        if (observed->is_wal && !header_only) {
            rc = commit ? record_commit(observed, commit) : sync_record(observed);
            if (rc != SQLITE_OK && commit && observed->wal_frame_size != 0) {
                // The commit is on disk, so reopening the store recovers it.
                observed->wal_abort_unconfirmed = 1;
            }
        }
        return rc;
    }
#endif
    int result = observed->methods->xSync(underlying(file), flags);
    if (result == SQLITE_OK && full) full_syncs++;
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

/* Read-only relation loaders may use SQLite's mapped page path. Charge
 * successful mappings just like reads. SQLite falls back to xRead on NULL. */
static int Fetch(sqlite3_file *file, sqlite3_int64 offset, int size, void **page) {
    int result = ((ObservedFile *)file)->methods->xFetch(underlying(file), offset, size, page);
    if (result == SQLITE_OK && *page != NULL) {
        observe(file, size, 0);
#ifdef CF_MEASURE
        if (!((ObservedFile *)file)->passthrough)
#endif
            bytes_read += (uint64_t)size;
#if CF_TEST_IO
        process_reads += (uint64_t)size;
#endif
    }
    return result;
}

FORWARD(Unfetch, (sqlite3_file *file, sqlite3_int64 offset, void *page),
        (underlying(file), offset, page))

static sqlite3_io_methods reader_methods;

static int Open(sqlite3_vfs *wrapper, const char *path, sqlite3_file *file, int flags, int *actual) {
    (void)wrapper;
    memset(file, 0, sizeof(ObservedFile));
#if defined(__APPLE__) || defined(__linux__)
    ((ObservedFile *)file)->synced_fd = -1;
#endif
    sqlite3_file *inner = underlying(file);
    int result = original_vfs->xOpen(original_vfs, path, inner, flags, actual);
    if (result == SQLITE_OK && (flags & SQLITE_OPEN_MAIN_DB)) database_opens++;
    if (inner->pMethods != NULL) {
        ((ObservedFile *)file)->methods = inner->pMethods;
#if CF_TEST_IO
        if (result == SQLITE_OK && (flags & SQLITE_OPEN_MAIN_DB)) process_opens++;
        if (wrapper == &test_vfs) {
            const char *suffix = path ? strrchr(path, '.') : NULL;
            ((ObservedFile *)file)->dirty_pages = 0;
            ((ObservedFile *)file)->entries = suffix && strcmp(suffix, ".entries") == 0;
            file->pMethods = inner->pMethods->iVersion >= 2 ? &test_methods_v2 : &test_methods_v1;
            return result;
        }
#endif
        ((ObservedFile *)file)->is_wal = (flags & SQLITE_OPEN_WAL) != 0;
        file->pMethods = inner->pMethods->iVersion >= 2 ? &methods_v2 : &methods_v1;
        if ((flags & SQLITE_OPEN_READONLY) && (flags & SQLITE_OPEN_MAIN_DB) &&
            inner->pMethods->iVersion >= 3 && inner->pMethods->xFetch && inner->pMethods->xUnfetch) {
            file->pMethods = &reader_methods;
        }
        // SQLite keeps a named xOpen filename alive until xClose.
        ((ObservedFile *)file)->path = path;
#ifdef CF_MEASURE
        ((ObservedFile *)file)->passthrough = wrapper == &passthrough;
#endif
    }
    return result;
}

int cf_store_install_probe(void) {
#if defined(__APPLE__) || defined(__linux__)
    if (sqlite3_libversion_number() != SQLITE_VERSION_NUMBER) return SQLITE_ERROR;
    original_vfs = sqlite3_vfs_find("unix");
    if (original_vfs == NULL || original_vfs->iVersion < 3) return SQLITE_ERROR;
    open_directory = (int (*)(const char *, int *))
        original_vfs->xGetSystemCall(original_vfs, "openDirectory");
    if (open_directory == NULL) return SQLITE_ERROR;
#else
    original_vfs = sqlite3_vfs_find(NULL);
    if (original_vfs == NULL) return SQLITE_ERROR;
#endif
    reader_methods = methods_v2;
    reader_methods.iVersion = 3;
    reader_methods.xFetch = Fetch;
    reader_methods.xUnfetch = Unfetch;
    vfs = *original_vfs;
    vfs.pNext = NULL;
    vfs.zName = "cf_store_observed";
    vfs.szOsFile += sizeof(ObservedFile);
    vfs.xOpen = Open;
    return sqlite3_vfs_register(&vfs, 0);
}

#if CF_TEST_IO
// Called once before opening any databases in an isolated test binary.
int cf_store_observe_process(void) {
    test_methods_v1 = methods_v1;
    test_methods_v2 = methods_v2;
    test_methods_v1.xWrite = test_methods_v2.xWrite = TestWrite;
    test_methods_v1.xSync = test_methods_v2.xSync = TestSync;
    test_vfs = vfs;
    test_vfs.zName = "cf_test_observed";
    test_vfs.pNext = NULL;
    return sqlite3_vfs_register(&test_vfs, 1);
}

void cf_store_process_io(uint64_t *counts) {
    counts[0] = process_opens;
    counts[1] = process_syncs;
    counts[2] = entry_syncs;
    counts[3] = process_reads;
}
#endif

uint64_t cf_store_database_opens(void) {
    return database_opens;
}

#ifdef CF_MEASURE
/* For isolated measurements only. Install before starting any workers.
 * Include SQLite connections outside the store without changing their
 * write and sync policies or charging them to the store writer. */
int cf_store_observe_io(IoObserver callback) {
    if (observer || !original_vfs) return SQLITE_MISUSE;
    observer = callback;
    passthrough = vfs;
    passthrough.zName = "cf_measure_default";
    passthrough.pNext = NULL;
    return sqlite3_vfs_register(&passthrough, 1);
}
#endif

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
    file->wal_abort_unconfirmed = 0;
    file->wal_commit_reserved = 0;
#if defined(__APPLE__) || defined(__linux__)
    file->wal_write_end = 0;
#endif
    // SQLite takes the padding policy from the main file and the sector size
    // from the WAL file.
    file->wal_pad_commit = !(main->pMethods->xDeviceCharacteristics(main) &
                             SQLITE_IOCAP_POWERSAFE_OVERWRITE);
    return SQLITE_OK;
}

enum { WAL_STATUS_OK = 0, WAL_LIMIT_HIT = 1, WAL_ABORT_UNCONFIRMED = 2 };

int cf_store_budget_end(sqlite3 *db) {
    sqlite3_file *wal = NULL;
    int rc = sqlite3_file_control(db, "main", SQLITE_FCNTL_JOURNAL_POINTER, &wal);
    if (rc != SQLITE_OK || wal == NULL || wal->pMethods != &methods_v2) {
        return WAL_STATUS_OK;
    }
    ObservedFile *file = (ObservedFile *)wal;
    file->wal_frame_size = 0;
    if (file->wal_abort_unconfirmed) return WAL_ABORT_UNCONFIRMED;
    return file->wal_limit_hit ? WAL_LIMIT_HIT : WAL_STATUS_OK;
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
