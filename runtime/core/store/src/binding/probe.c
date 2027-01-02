/* Observe SQLite I/O, bound WAL writes, and write in portions. */

#ifdef __linux__
#define _GNU_SOURCE /* sync_file_range */
#endif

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
#if SQLITE_VERSION_NUMBER != 3055000
#error Recheck the unixFile layout and the order of log writes in this SQLite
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

#ifdef __linux__
/* STORE-92. A portion is at most this many places in the file or bytes. */
enum { PORTION_PLACES = 32, PORTION_BYTES = 1 << 20 };

typedef struct {
    sqlite3_int64 start, end;
} Place;

uint64_t cf_store_commit_starts(void);
void cf_store_commit_ends(uint64_t commit);
void cf_store_log_portion(void);
void cf_store_copy_starts(void);
void cf_store_copy_ends(void);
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
    /* Of the database file. The start of SQLite's shared index of the log. */
    void volatile *log_index;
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
#ifdef __linux__
    sqlite3_int64 wal_portion_start;
    /* Of the database file. A checkpoint is copying into it. */
    int copying;
    /* The places that checkpoints have written since the last portion or sync.
     * A checkpoint that does not reach the end of the log ends without one. */
    int place_count;
    sqlite3_int64 place_bytes;
    Place places[PORTION_PLACES];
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
    FAIL_PUBLICATION = 5,
    FAIL_PORTION = 6,
    FAIL_COPY = 7,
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

/* STORE-93. SQLite keeps the number of frames that are in the database file at
 * byte 96 of its index, in the format that it documents. Reads take the pages of
 * those frames from the database file, and the next checkpoint starts after
 * them. SQLite's own recovery also starts with 0.
 *
 * Inside a checkpoint, the caller fails a write or sync before SQLite raises the
 * number. So a frame was left to copy, and no writer could start the log again:
 * that needs every frame copied, which only a checkpoint with a successful sync
 * reaches. SQLite holds its checkpoint lock, under which alone the number rises,
 * and the lock that keeps out readers of the database file alone. Other readers
 * read the number once, when they start. With 0 they take every page of their
 * snapshot that the log has from the log.
 *
 * Outside a checkpoint, only the log is written or synced, or a database without
 * a log. Both have no index here. */
static void forget_copied_frames(ObservedFile *file) {
    enum { COPIED_FRAMES = 96 };
    if (file->log_index != NULL)
        *(uint32_t volatile *)((char volatile *)file->log_index + COPIED_FRAMES) = 0;
}

static int Truncate(sqlite3_file *file, sqlite3_int64 size) {
    /* A negative count marks a file mutation without a byte payload. */
    observe(file, 0, -1);
    int result = ((ObservedFile *)file)->methods->xTruncate(underlying(file), size);
    if (result != SQLITE_OK) forget_copied_frames((ObservedFile *)file);
    return result;
}
FORWARD(FileSize, (sqlite3_file *file, sqlite3_int64 *size),
        (underlying(file), size))
FORWARD(Lock, (sqlite3_file *file, int flags), (underlying(file), flags))
FORWARD(Unlock, (sqlite3_file *file, int flags), (underlying(file), flags))
FORWARD(CheckReservedLock, (sqlite3_file *file, int *result),
        (underlying(file), result))
static int FileControl(sqlite3_file *file, int command, void *arg) {
    ObservedFile *observed = (ObservedFile *)file;
#ifdef __linux__
    if (command == SQLITE_FCNTL_CKPT_START || command == SQLITE_FCNTL_CKPT_DONE)
        observed->copying = command == SQLITE_FCNTL_CKPT_START;
#endif
    return observed->methods->xFileControl(underlying(file), command, arg);
}
FORWARD(SectorSize, (sqlite3_file *file), (underlying(file)))
FORWARD(DeviceCharacteristics, (sqlite3_file *file), (underlying(file)))

static int ShmMap(sqlite3_file *file, int page, int size, int extend, void volatile **result) {
    ObservedFile *observed = (ObservedFile *)file;
    int rc = observed->methods->xShmMap(underlying(file), page, size, extend, result);
    if (rc == SQLITE_OK && page == 0) observed->log_index = *result;
    return rc;
}

static int ShmUnmap(sqlite3_file *file, int remove) {
    ObservedFile *observed = (ObservedFile *)file;
    observed->log_index = NULL;
    return observed->methods->xShmUnmap(underlying(file), remove);
}

FORWARD(ShmLock, (sqlite3_file *file, int offset, int size, int flags),
        (underlying(file), offset, size, flags))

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

/* The place of the first frame of a transaction, from its first write. SQLite
 * writes the page of a frame before the header. */
static sqlite3_int64 first_frame(int size, sqlite3_int64 offset) {
    return offset < WAL_HEADER_SIZE || size == WAL_FRAME_HEADER_SIZE
        ? offset : offset - WAL_FRAME_HEADER_SIZE;
}

static int exceeds_wal_budget(ObservedFile *file, const unsigned char *buffer,
                              int size, sqlite3_int64 offset) {
    if (file->wal_frame_size == 0 || offset < WAL_HEADER_SIZE) return 0;
    if (file->wal_first_frame == 0) file->wal_first_frame = first_frame(size, offset);

    sqlite3_int64 end = offset + size;
    // With cache spill off, SQLite writes consecutive frames, each with its
    // page first. A nonzero database size in the frame header marks the commit.
    // Reserve any sector padding before publishing that header, so rejection can
    // only leave uncommitted frames in the WAL. Padding repeats the commit mark.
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
        // A connection without a guard can leave the commit of a transaction
        // that failed before its sync.
        if (offset <= file->wal_unsynced_commit) file->wal_unsynced_commit = 0;
        if (file->wal_unsynced_commit == 0 &&
            (buffer[4] || buffer[5] || buffer[6] || buffer[7])) {
            file->wal_unsynced_commit = offset;
        }
    }
}
#endif

static uint32_t big_endian(const unsigned char *bytes) {
    return (uint32_t)bytes[0] << 24 | (uint32_t)bytes[1] << 16 |
           (uint32_t)bytes[2] << 8 | bytes[3];
}

static void put_big_endian(unsigned char *bytes, uint32_t value) {
    for (int i = 0; i < 4; i++) bytes[i] = (unsigned char)(value >> (24 - 8 * i));
}

/* Encodes the synced record (STORE-62): a mark, the WAL salts, the end of the
 * synced frames, and a checksum computed like SQLite's WAL checksum. */
void cf_store_encode_synced(const unsigned char salts[8], uint64_t end,
                            unsigned char record[32]) {
    memcpy(record, "cfsynced", 8);
    memcpy(record + 8, salts, 8);
    put_big_endian(record + 16, (uint32_t)(end >> 32));
    put_big_endian(record + 20, (uint32_t)end);
    uint32_t a = 0, b = 0;
    for (int i = 0; i < 24; i += 8) {
        a += big_endian(record + i) + b;
        b += big_endian(record + i + 4) + a;
    }
    put_big_endian(record + 24, a);
    put_big_endian(record + 28, b);
}

#if defined(__APPLE__) || defined(__linux__)
static int cut_wal(ObservedFile *file, sqlite3_int64 end);
static int same_cycle(ObservedFile *file, const unsigned char *header);
static int descriptor(ObservedFile *file);
#endif

#ifdef __linux__
/* Hands the places to the disk and waits until they are written. This makes
 * nothing durable. SQLite still syncs the file before it relies on them. */
static int write_places(ObservedFile *file, const Place *places, int count) {
    if (fail_fullfsync == FAIL_PORTION) return SQLITE_IOERR_WRITE;
    int fd = descriptor(file);
    int rc = 0;
    for (int i = 0; rc == 0 && i < count; i++) {
        rc = sync_file_range(fd, places[i].start, places[i].end - places[i].start,
                             SYNC_FILE_RANGE_WRITE);
    }
    for (int i = 0; rc == 0 && i < count; i++) {
        rc = sync_file_range(fd, places[i].start, places[i].end - places[i].start,
                             SYNC_FILE_RANGE_WAIT_BEFORE | SYNC_FILE_RANGE_WRITE |
                             SYNC_FILE_RANGE_WAIT_AFTER);
    }
    // A system without the call, or a sandbox that forbids it, leaves all the
    // work to the sync. Any other error comes from the disk, also EINVAL,
    // because the arguments are valid. The kernel reports it only once: the next
    // sync of this descriptor would succeed.
    return rc == 0 || errno == ENOSYS || errno == EPERM ? SQLITE_OK : SQLITE_IOERR_WRITE;
}

/* Without portions, the sync at the end of a checkpoint would give the disk all
 * its pages at once, and a commit in another space would wait behind them. A
 * checkpoint writes the pages in the order of the file. */
static int copy_in_portions(ObservedFile *file, int size, sqlite3_int64 offset) {
    if (file->place_count > 0 && file->places[file->place_count - 1].end == offset) {
        file->places[file->place_count - 1].end += size;
    } else {
        file->places[file->place_count++] = (Place){offset, offset + size};
    }
    file->place_bytes += size;
    if (file->place_count < PORTION_PLACES && file->place_bytes < PORTION_BYTES)
        return SQLITE_OK;
    cf_store_copy_starts();
    int rc = write_places(file, file->places, file->place_count);
    cf_store_copy_ends();
    file->place_count = 0;
    file->place_bytes = 0;
    if (rc != SQLITE_OK) forget_copied_frames(file);
    return rc;
}

/* A commit whose log is larger than one portion writes it before its sync. The
 * frames after its commit mark are left to the sync, which discards the commit
 * if the disk fails. */
static int log_in_portions(ObservedFile *file) {
    Place log = {file->wal_portion_start, file->wal_write_end};
    if (log.end - log.start < PORTION_BYTES) return SQLITE_OK;
    file->wal_portion_start = log.end;
    cf_store_log_portion();
    return write_places(file, &log, 1);
}
#endif

static int Write(sqlite3_file *file, const void *buffer, int size, sqlite3_int64 offset) {
    ObservedFile *observed = (ObservedFile *)file;
    observe(file, 0, size);
#ifdef CF_MEASURE
    if (observed->passthrough)
        return observed->methods->xWrite(underlying(file), buffer, size, offset);
#endif
    sqlite3_file *inner = underlying(file);
    int starts_cycle = offset == 0 && size == WAL_HEADER_SIZE;
    // A connection without a guard is checked only at its first write.
    int starts_transaction = observed->wal_frame_size != 0
        ? observed->wal_first_frame == 0 && !starts_cycle : !observed->has_written;
    if (exceeds_wal_budget(observed, buffer, size, offset)) {
        observed->wal_limit_hit = 1;
        return SQLITE_FULL;
    }
    if (observed->is_wal && (starts_cycle || starts_transaction)) {
        // A new header starts a cycle after SQLite has checkpointed the old
        // one. A transaction's first frame follows the last commit, and a
        // transaction that failed can have left frames there. Remove the old
        // frames before any offset can be partly overwritten. A commit mark
        // above an old page would read as damage after a crash.
        sqlite3_int64 start = first_frame(size, offset);
        sqlite3_int64 length = 0;
        int rc = observed->methods->xFileSize(inner, &length);
        if (rc != SQLITE_OK) return rc;
        if (length > start) {
#if defined(__APPLE__) || defined(__linux__)
            // SQLite keeps the salts when the first transaction of a cycle
            // failed. Otherwise the record still describes the old cycle.
            rc = !starts_cycle || (length >= size && same_cycle(observed, buffer))
                ? cut_wal(observed, start)
                : observed->methods->xTruncate(inner, start);
#else
            rc = observed->methods->xTruncate(inner, start);
#endif
            if (rc != SQLITE_OK) return rc;
        }
#if defined(__APPLE__) || defined(__linux__)
        // A transaction that failed before its sync leaves its commit here.
        observed->wal_unsynced_commit = 0;
#endif
    }
    int result = observed->methods->xWrite(inner, buffer, size, offset);
    if (result != SQLITE_OK) forget_copied_frames(observed);
    if (result == SQLITE_OK) {
        observed->has_written = 1;
        bytes_written += (uint64_t)size;
#if defined(__APPLE__) || defined(__linux__)
        if (observed->is_wal) note_commit(observed, buffer, size, offset);
        if (observed->wal_frame_size != 0) {
            // The first write under the WAL writer lock gives the logical
            // end of the prior log. A restarted WAL begins at offset zero.
            if (observed->wal_write_end == 0) {
                observed->last_synced_wal_size = first_frame(size, offset);
#ifdef __linux__
                observed->wal_portion_start = observed->last_synced_wal_size;
#endif
            }
            if (offset + size > observed->wal_write_end) {
                observed->wal_write_end = offset + size;
            }
        }
#endif
#ifdef __linux__
        if (observed->copying) return copy_in_portions(observed, size, offset);
        // A frame is complete once it has its header.
        if (observed->wal_frame_size != 0 && observed->wal_unsynced_commit == 0 &&
            size == WAL_FRAME_HEADER_SIZE)
            return log_in_portions(observed);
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

/* Syncs the log. Large writes of other spaces let a writer pass whose log is
 * one portion or less. Larger commits are large writes themselves. The size is
 * known only for a transaction with a budget. The few others are small. */
static int persist_log(ObservedFile *file, int fd) {
#ifdef __linux__
    if (file->has_written &&
        (file->wal_frame_size == 0 ||
         file->wal_write_end - file->last_synced_wal_size <= PORTION_BYTES)) {
        uint64_t commit = cf_store_commit_starts();
        int rc = persist(fd);
        cf_store_commit_ends(commit);
        return rc;
    }
#endif
    (void)file;
    return persist(fd);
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

/* Opens the record for this connection's commits, if a store prepared one. */
static int keep_synced_open(ObservedFile *file) {
    if (file->synced_fd < 0) file->synced_fd = open_synced(file);
    return file->synced_fd >= 0 || errno == ENOENT ? SQLITE_OK : SQLITE_CANTOPEN;
}

/* Writes the salts from the WAL header and the end of the synced frames. */
static int write_record(ObservedFile *file, const unsigned char *header, uint64_t end) {
    if (file->synced_fd < 0) return SQLITE_OK;
    unsigned char record[32];
    cf_store_encode_synced(header + 16, end, record);
    if (pwrite(file->synced_fd, record, sizeof(record), 0) != sizeof(record))
        return SQLITE_IOERR_WRITE;
    bytes_written += sizeof(record);
    return SQLITE_OK;
}

static int read_wal_header(ObservedFile *file, unsigned char header[WAL_FRAME_HEADER_SIZE]) {
    return file->methods->xRead(underlying(&file->file), header, WAL_FRAME_HEADER_SIZE, 0);
}

static int same_cycle(ObservedFile *file, const unsigned char *header) {
    unsigned char old[WAL_FRAME_HEADER_SIZE];
    return read_wal_header(file, old) == SQLITE_OK &&
           memcmp(old + 16, header + 16, 8) == 0;
}

/* Records the end of the commit whose sync just returned (STORE-62). The
 * caller holds the WAL writer lock and SQLite has not published the commit, so
 * no checkpoint copies a frame that the record leaves out. */
static int record_commit(ObservedFile *file, sqlite3_int64 commit) {
    if (fail_fullfsync == FAIL_SYNCED_RECORD) return SQLITE_IOERR_WRITE;
    unsigned char header[WAL_FRAME_HEADER_SIZE];
    int rc = read_wal_header(file, header);
    if (rc != SQLITE_OK) return rc;
    return write_record(file, header,
                        (uint64_t)commit + WAL_FRAME_HEADER_SIZE + big_endian(header + 8));
}

static void count_sync(ObservedFile *file) {
    (void)file;
    observe(&file->file, 0, 0);
    syncs++;
    full_syncs++;
#if CF_TEST_IO
    process_syncs++;
#endif
}

static int descriptor(ObservedFile *file) {
    int fd;
    memcpy(&fd, (char *)underlying(&file->file) + offsetof(UnixFilePrefix, fd), sizeof(fd));
    return fd;
}

/* A checkpoint calls this after it has chosen its frames and before it copies
 * them. The database file then never holds part of a commit that recovery
 * could discard. */
static int sync_record(ObservedFile *file) {
    int fd = open_synced(file);
    if (fd < 0) return errno == ENOENT ? SQLITE_OK : SQLITE_IOERR_FSYNC;
    int rc = persist(fd) == 0 ? SQLITE_OK : SQLITE_IOERR_FSYNC;
    close(fd);
    if (rc == SQLITE_OK) count_sync(file);
    return rc;
}

/* Removes the frames that a failed transaction left after the last commit.
 * SQLite can fail a transaction after its commit was synced and recorded, so
 * the record steps back first. Both syncs come before the next transaction
 * writes here. After a power loss, a record past the end of the log would read
 * as a lost commit, and an old frame would read as proof that the commit
 * before it was synced. */
static int cut_wal(ObservedFile *file, sqlite3_int64 end) {
    unsigned char header[WAL_FRAME_HEADER_SIZE];
    int rc = read_wal_header(file, header);
    if (rc == SQLITE_OK) rc = keep_synced_open(file);
    if (rc == SQLITE_OK) rc = write_record(file, header, (uint64_t)end);
    if (rc == SQLITE_OK) rc = sync_record(file);
    if (rc == SQLITE_OK) rc = file->methods->xTruncate(underlying(&file->file), end);
    if (rc != SQLITE_OK) return rc;
    if (persist(descriptor(file)) != 0) return SQLITE_IOERR_FSYNC;
    count_sync(file);
    return SQLITE_OK;
}
#endif

/* Whether a test fails the sync of the database file after a checkpoint. */
static int fails_copy(const ObservedFile *file) {
#if defined(__APPLE__) || defined(__linux__)
    return fail_fullfsync == FAIL_COPY && !file->is_wal;
#else
    (void)file;
    return 0;
#endif
}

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
#ifdef __linux__
    observed->place_count = 0;
    observed->place_bytes = 0;
#endif
#if defined(__APPLE__) || defined(__linux__)
    // SQLite can request SQLITE_SYNC_NORMAL for a FULL synchronous WAL.
    if (full || observed->is_wal) {
        char *inner = (char *)underlying(file);
        int fd = descriptor(observed);
        sqlite3_int64 commit = observed->wal_unsynced_commit;
        int header_only = observed->wal_header_unsynced && commit == 0;
        observed->wal_unsynced_commit = 0;
        observed->wal_header_unsynced = 0;
        int fail = (fail_fullfsync && fail_fullfsync < FAIL_SYNCED_RECORD) ||
                   fails_copy(observed);
        // Open the record first, so that a failure still discards the commit.
        int rc = commit ? keep_synced_open(observed) : SQLITE_OK;
        if (rc == SQLITE_OK) {
            rc = fail || (observed->is_wal ? persist_log(observed, fd) : persist(fd)) != 0
                ? SQLITE_IOERR_FSYNC : sync_directory(observed, inner);
        }
        if (rc != SQLITE_OK) {
            forget_copied_frames(observed);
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
            // SQLite extends its shared memory after this sync, which can fail.
            if (commit && fail_fullfsync == FAIL_PUBLICATION) return SQLITE_IOERR_SHMSIZE;
        }
        return rc;
    }
#endif
    int result = fails_copy(observed) ? SQLITE_IOERR_FSYNC
                                      : observed->methods->xSync(underlying(file), flags);
    if (result != SQLITE_OK) forget_copied_frames(observed);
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
