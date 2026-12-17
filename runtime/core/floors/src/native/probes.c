/* Observe SQLite reads and sync calls at the VFS boundary. */

#include <sqlite3.h>
#include <stddef.h>
#include <stdint.h>
#include <stdatomic.h>
#include <string.h>

typedef struct {
    sqlite3_file file;
    sqlite3_io_methods methods;
    const sqlite3_io_methods *original;
} ObservedFile;

static sqlite3_vfs vfs;
static sqlite3_vfs *original_vfs;
static atomic_uint_fast64_t bytes_read;
static atomic_uint_fast64_t pages_read;
static atomic_uint_fast64_t sync_calls;

static ObservedFile *observed(sqlite3_file *file) {
    return (ObservedFile *)file;
}

static sqlite3_file *underlying(sqlite3_file *file) {
    return (sqlite3_file *)((ObservedFile *)file + 1);
}

#define FORWARD(name, declaration, arguments) \
    static int name declaration { return observed(file)->original->x##name arguments; }

FORWARD(Close, (sqlite3_file *file), (underlying(file)))
FORWARD(Write, (sqlite3_file *file, const void *buffer, int size, sqlite3_int64 offset),
        (underlying(file), buffer, size, offset))
FORWARD(Truncate, (sqlite3_file *file, sqlite3_int64 size), (underlying(file), size))
FORWARD(FileSize, (sqlite3_file *file, sqlite3_int64 *size), (underlying(file), size))
FORWARD(Lock, (sqlite3_file *file, int flags), (underlying(file), flags))
FORWARD(Unlock, (sqlite3_file *file, int flags), (underlying(file), flags))
FORWARD(CheckReservedLock, (sqlite3_file *file, int *result), (underlying(file), result))
FORWARD(FileControl, (sqlite3_file *file, int command, void *arg), (underlying(file), command, arg))
FORWARD(SectorSize, (sqlite3_file *file), (underlying(file)))
FORWARD(DeviceCharacteristics, (sqlite3_file *file), (underlying(file)))
FORWARD(ShmMap, (sqlite3_file *file, int page, int size, int extend, void volatile **result),
        (underlying(file), page, size, extend, result))
FORWARD(ShmLock, (sqlite3_file *file, int offset, int size, int flags),
        (underlying(file), offset, size, flags))
FORWARD(ShmUnmap, (sqlite3_file *file, int remove), (underlying(file), remove))

static void ShmBarrier(sqlite3_file *file) {
    observed(file)->original->xShmBarrier(underlying(file));
}

static int Read(sqlite3_file *file, void *buffer, int size, sqlite3_int64 offset) {
    int result = observed(file)->original->xRead(underlying(file), buffer, size, offset);
    if (result == SQLITE_OK) {
        atomic_fetch_add_explicit(&bytes_read, size, memory_order_relaxed);
        /* Fixtures use 4096-byte pages and disable SQLite's mmap path. */
        if (size == 4096) {
            atomic_fetch_add_explicit(&pages_read, 1, memory_order_relaxed);
        }
    }
    return result;
}

static int Sync(sqlite3_file *file, int flags) {
    atomic_fetch_add_explicit(&sync_calls, 1, memory_order_relaxed);
    return observed(file)->original->xSync(underlying(file), flags);
}

static int Open(sqlite3_vfs *wrapper, const char *path, sqlite3_file *file, int flags, int *actual) {
    (void)wrapper;
    sqlite3_file *inner = underlying(file);
    int result = original_vfs->xOpen(original_vfs, path, inner, flags, actual);
    if (result != SQLITE_OK) {
        file->pMethods = NULL;
        return result;
    }
    ObservedFile *outer = observed(file);
    outer->original = inner->pMethods;
    outer->methods = (sqlite3_io_methods) {
        .iVersion = inner->pMethods->iVersion > 1 ? 2 : 1,
        .xClose = Close, .xRead = Read, .xWrite = Write, .xTruncate = Truncate,
        .xSync = Sync, .xFileSize = FileSize, .xLock = Lock, .xUnlock = Unlock,
        .xCheckReservedLock = CheckReservedLock, .xFileControl = FileControl,
        .xSectorSize = SectorSize, .xDeviceCharacteristics = DeviceCharacteristics,
        .xShmMap = ShmMap, .xShmLock = ShmLock, .xShmBarrier = ShmBarrier, .xShmUnmap = ShmUnmap,
    };
    file->pMethods = &outer->methods;
    return SQLITE_OK;
}

int floor_install_probes(void) {
    original_vfs = sqlite3_vfs_find(NULL);
    if (original_vfs == NULL) return SQLITE_ERROR;
    vfs = *original_vfs;
    vfs.pNext = NULL;
    vfs.zName = "floor_observed";
    vfs.szOsFile += sizeof(ObservedFile);
    vfs.xOpen = Open;
    return sqlite3_vfs_register(&vfs, 1);
}

void floor_take_probes(uint64_t counts[3]) {
    counts[0] = atomic_exchange_explicit(&pages_read, 0, memory_order_relaxed);
    counts[1] = atomic_exchange_explicit(&bytes_read, 0, memory_order_relaxed);
    counts[2] = atomic_exchange_explicit(&sync_calls, 0, memory_order_relaxed);
}

static atomic_uint_fast64_t vectors_read;

/* Pinned sqlite-vec KNN cursors enumerate each loaded chunk through SQLite.
 * With partition predicates alone, every live validity bit is scored. */
static int ObserveVectorChunk(unsigned event, void *context, void *statement, void *unused) {
    (void)event;
    (void)context;
    (void)unused;
    sqlite3_stmt *stmt = statement;
    const char *sql = sqlite3_sql(stmt);
    const char prefix[] = "select chunk_id, validity, rowids ";
    if (sql == NULL || strncmp(sql, prefix, sizeof(prefix) - 1) != 0) return 0;
    const unsigned char *bits = sqlite3_column_blob(stmt, 1);
    int length = sqlite3_column_bytes(stmt, 1);
    uint64_t live = 0;
    for (int i = 0; i < length; i++) {
        unsigned byte = bits[i];
        while (byte) {
            live++;
            byte &= byte - 1;
        }
    }
    atomic_fetch_add_explicit(&vectors_read, live, memory_order_relaxed);
    return 0;
}

int floor_watch_vector_chunks(sqlite3 *db) {
    return sqlite3_trace_v2(db, SQLITE_TRACE_ROW, ObserveVectorChunk, NULL);
}

uint64_t floor_take_vector_chunks(void) {
    return atomic_exchange_explicit(&vectors_read, 0, memory_order_relaxed);
}

#if defined(__APPLE__)
#include <mach/mach.h>
#elif defined(__linux__)
#include <stdio.h>
#endif

uint64_t floor_resident_bytes(void) {
#if defined(__APPLE__)
    mach_task_basic_info_data_t info;
    mach_msg_type_number_t size = MACH_TASK_BASIC_INFO_COUNT;
    if (task_info(mach_task_self(), MACH_TASK_BASIC_INFO, (task_info_t)&info, &size) == KERN_SUCCESS)
        return info.resident_size;
#elif defined(__linux__)
    FILE *rollup = fopen("/proc/self/smaps_rollup", "r");
    if (!rollup) return 0;
    char line[256];
    unsigned long long kib;
    while (fgets(line, sizeof(line), rollup)) {
        if (sscanf(line, "Rss: %llu kB", &kib) == 1) {
            fclose(rollup);
            return kib * 1024;
        }
    }
    fclose(rollup);
#endif
    return 0;
}
