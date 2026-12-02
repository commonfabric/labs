// platform-linux.ts — Linux FUSE v3 low-level API implementation.
//
// The offsets here hold for every libfuse whose shared object version is listed
// in library-paths.ts, and cover only the parts of each struct that all of those
// releases lay out alike. verify-structs.test.ts compiles and runs
// verify-structs.c to compare them with the headers of the libfuse and the
// architecture it is built on. test/linux-mount.test.ts mounts a filesystem
// through the libfuse that is installed. test/linux-distributions.sh runs both
// on each of several Linux distributions.

import { LINUX_LIBFUSE_PATHS } from "./library-paths.ts";
import {
  COMMON_SYMBOLS,
  createFuseArgs,
  fileInfoAccessors,
  type FusePlatform,
  type LoadedFuse,
  loadFirstLibrary,
  makeWriteEntryParam,
  msToTimespec,
  type StatOpts,
} from "./platform.ts";

// Linux-specific FFI symbols (FUSE v3)
//
// Key differences from v2:
//   - fuse_session_new replaces fuse_lowlevel_new (same signature)
//   - fuse_session_mount(session, mountpoint) replaces fuse_mount(mountpoint, args)
//   - fuse_session_unmount(session) replaces fuse_unmount(mountpoint, chan)
//   - No channel concept — session manages mount directly

const LINUX_SYMBOLS = {
  ...COMMON_SYMBOLS,
  fuse_session_new: {
    parameters: ["pointer", "pointer", "usize", "pointer"],
    result: "pointer",
  },
  fuse_session_mount: {
    parameters: ["pointer", "buffer"],
    result: "i32",
  },
  fuse_session_exit: {
    parameters: ["pointer"],
    result: "void",
  },
  fuse_session_unmount: {
    parameters: ["pointer"],
    result: "void",
  },
} as const;

export type LinuxLib = Deno.DynamicLibrary<typeof LINUX_SYMBOLS>;

// struct stat (Linux):
//   dev_t st_dev       @ 0   (u64)
//   ino_t st_ino       @ 8   (u64)
//   ...the block below, which moves...
//   off_t st_size      @ 48  (i64)
//   st_atim @ 72, st_mtim @ 88, st_ctim @ 104 (struct timespec, 16 each)
//
// glibc gives `st_nlink` eight bytes on x86_64 and four on arm64, which moves
// `st_mode`, `st_uid` and `st_gid` and makes the whole struct shorter.
// Everything from `st_size` on sits in the same place on both.

/** Where the members that move sit, and how long the struct is. */
export const STAT_BY_ARCH = {
  x86_64: { size: 144, nlink: 16, nlinkBytes: 8, mode: 24, uid: 28, gid: 32 },
  aarch64: { size: 128, nlink: 20, nlinkBytes: 4, mode: 16, uid: 24, gid: 28 },
} as const;

/**
 * The layout for the architecture this is running on. verify-structs.c reads
 * the headers of whichever architecture it is compiled on, so the harness
 * confirms this table wherever it runs.
 */
export const STAT_LAYOUT = STAT_BY_ARCH[Deno.build.arch];

const STAT_SIZE = STAT_LAYOUT.size;
const STAT_ST_SIZE_OFFSET = 48;
const STAT_ST_MTIM_OFFSET = 88;

/** Fill a `struct stat` as `stat` places the members that move. */
export function writeStatWith(
  stat: typeof STAT_LAYOUT,
  buf: ArrayBuffer,
  opts: StatOpts,
): void {
  const view = new DataView(buf);
  new Uint8Array(buf).fill(0);
  view.setBigUint64(8, opts.ino, true); // st_ino @ 8
  if (stat.nlinkBytes === 8) {
    view.setBigUint64(stat.nlink, BigInt(opts.nlink), true);
  } else {
    view.setUint32(stat.nlink, opts.nlink, true);
  }
  view.setUint32(stat.mode, opts.mode, true);
  view.setUint32(stat.uid, opts.uid ?? 0, true);
  view.setUint32(stat.gid, opts.gid ?? 0, true);
  view.setBigInt64(STAT_ST_SIZE_OFFSET, BigInt(opts.size), true);
  const { sec, nsec } = msToTimespec(opts.mtime);
  for (const secOffset of [72, 88, 104]) { // st_atim/st_mtim/st_ctim
    view.setBigInt64(secOffset, sec, true);
    view.setBigInt64(secOffset + 8, nsec, true);
  }
}

function writeStat(buf: ArrayBuffer, opts: StatOpts): void {
  writeStatWith(STAT_LAYOUT, buf, opts);
}

//
// fuse_entry_param
//
// Layout: ino(u64) + generation(u64) + stat + attr_timeout(f64) +
// entry_timeout(f64), so its size follows the architecture's struct stat.
//

const ENTRY_PARAM_SIZE = 16 + STAT_SIZE + 16;
const writeEntryParam = makeWriteEntryParam(writeStat, STAT_SIZE);

//
// fuse_file_info
//
// libfuse makes every instance, and has put these two members in the same
// place in every release since 3.0. What follows them grew in 3.17.
//
//   int flags    @  0  (i32)
//   uint64_t fh  @ 16  (u64)
//

const FH_OFFSET = 16;

//
// O_* flags (Linux)
//

const O_CREAT = 0x40;
const O_TRUNC = 0x200;
const O_APPEND = 0x400;

//
// Errno constants (Linux)
//

const ENOTEMPTY = 39;
const ENOSYS = 38;
const ENODATA = 61; // Linux equivalent of macOS ENOATTR
const ENOTSUP = 95;

//
// fuse_lowlevel_ops
//
// The operations every libfuse 3 release starts its table with, in the order
// every release has them. Releases add operations after these.
//

const OPS_OFFSETS = {
  init: 0,
  destroy: 8,
  lookup: 16,
  forget: 24,
  getattr: 32,
  setattr: 40,
  readlink: 48,
  mknod: 56,
  mkdir: 64,
  unlink: 72,
  rmdir: 80,
  symlink: 88,
  rename: 96,
  link: 104,
  open: 112,
  read: 120,
  write: 128,
  flush: 136,
  release: 144,
  fsync: 152,
  opendir: 160,
  readdir: 168,
  releasedir: 176,
  fsyncdir: 184,
  statfs: 192,
  setxattr: 200,
  getxattr: 208,
  listxattr: 216,
  removexattr: 224,
  access: 232,
  create: 240,
} as const;

/**
 * The length of the table above. `fuse_session_new()` takes the length of the
 * table it is given, and treats every operation past that as absent.
 */
const OPS_SIZE = OPS_OFFSETS.create + 8;

const FUSE_ARGS_STRUCT_SIZE = 24;

//
// Loading libfuse
//

/**
 * Loads libfuse3 from the first of its usual locations that `load` opens.
 * FUSE v3 creates the session before mounting it, and notifies the kernel
 * through the session itself.
 */
export function openLinuxFuse(
  load: (path: string) => LinuxLib = (path) => Deno.dlopen(path, LINUX_SYMBOLS),
): LoadedFuse {
  return loadFirstLibrary(
    LINUX_LIBFUSE_PATHS,
    load,
    (lib) => ({
      symbols: lib.symbols,
      provider: "linux-libfuse",
      mount(mountpoint, argsBuf, opsBuf, opsSize) {
        const session = lib.symbols.fuse_session_new(
          Deno.UnsafePointer.of(new Uint8Array(argsBuf)),
          Deno.UnsafePointer.of(new Uint8Array(opsBuf)),
          opsSize,
          null,
        );
        if (!session) throw new Error("fuse_session_new failed");
        const rc = lib.symbols.fuse_session_mount(session, mountpoint);
        if (rc !== 0) {
          lib.symbols.fuse_session_destroy(session);
          throw new Error(
            `fuse_session_mount failed (rc=${rc}). Is the mountpoint valid? Is FUSE available?`,
          );
        }
        return { session, notifyTarget: session };
      },
      unmount(handle) {
        // Unmounting closes the device that the session loop, on a thread of
        // its own, is reading. The loop takes the failed read for an error
        // unless the session has been told to exit.
        lib.symbols.fuse_session_exit(handle.session);
        lib.symbols.fuse_session_unmount(handle.session);
      },
      cleanup(handle, _mountpoint, alreadyUnmounted) {
        if (!alreadyUnmounted) lib.symbols.fuse_session_unmount(handle.session);
        lib.symbols.fuse_session_destroy(handle.session);
      },
    }),
    `Could not open libfuse3. Install it with:\n` +
      `  sudo apt-get install fuse3   # Debian/Ubuntu\n` +
      `  sudo dnf install fuse3       # Fedora/RHEL\n` +
      `  sudo pacman -S fuse3         # Arch\n`,
  );
}

//
// Platform implementation
//

const linuxPlatform: FusePlatform = {
  openFuse: () => openLinuxFuse(),

  STAT_SIZE,
  ENTRY_PARAM_SIZE,
  OPS_SIZE,
  OPS_OFFSETS,
  FUSE_ARGS_STRUCT_SIZE,
  STAT_ST_SIZE_OFFSET,
  STAT_ST_MTIM_OFFSET,

  writeStat,
  writeEntryParam,
  ...fileInfoAccessors(FH_OFFSET),
  createFuseArgs(args: string[]) {
    return createFuseArgs(args, FUSE_ARGS_STRUCT_SIZE);
  },

  O_CREAT,
  O_TRUNC,
  O_APPEND,
  ENOTEMPTY,
  ENOSYS,
  ENODATA,
  ENOTSUP,
  FH_OFFSET,

  // Linux getxattr: no `position` parameter
  createGetxattrCallback(
    handler: (
      req: Deno.PointerValue,
      ino: bigint,
      namePtr: Deno.PointerValue,
      size: bigint,
    ) => void,
  ) {
    return new Deno.UnsafeCallback(
      {
        parameters: ["pointer", "u64", "pointer", "usize"],
        result: "void",
      } as const,
      (
        req: Deno.PointerValue,
        ino: number | bigint,
        namePtr: Deno.PointerValue,
        size: number | bigint,
      ) => handler(req, BigInt(ino), namePtr, BigInt(size)),
    );
  },

  createSetxattrCallback(
    handler: (
      req: Deno.PointerValue,
      ino: bigint,
      namePtr: Deno.PointerValue,
      valuePtr: Deno.PointerValue,
      size: bigint,
      flags: number,
    ) => void,
  ) {
    return new Deno.UnsafeCallback(
      {
        parameters: ["pointer", "u64", "pointer", "pointer", "usize", "i32"],
        result: "void",
      } as const,
      (
        req: Deno.PointerValue,
        ino: number | bigint,
        namePtr: Deno.PointerValue,
        valuePtr: Deno.PointerValue,
        size: number | bigint,
        flags: number,
      ) =>
        handler(
          req,
          BigInt(ino),
          namePtr,
          valuePtr,
          BigInt(size),
          flags,
        ),
    );
  },

  // Linux v3 rename: extra `flags` parameter (uint32_t)
  createRenameCallback(
    handler: (
      req: Deno.PointerValue,
      parent: bigint,
      namePtr: Deno.PointerValue,
      newparent: bigint,
      newnamePtr: Deno.PointerValue,
    ) => void,
  ) {
    return new Deno.UnsafeCallback(
      {
        parameters: ["pointer", "u64", "pointer", "u64", "pointer", "u32"],
        result: "void",
      } as const,
      (
        req: Deno.PointerValue,
        parentIno: number | bigint,
        namePtr: Deno.PointerValue,
        newParentIno: number | bigint,
        newNamePtr: Deno.PointerValue,
        _flags: number,
      ) =>
        handler(
          req,
          BigInt(parentIno),
          namePtr,
          BigInt(newParentIno),
          newNamePtr,
        ),
    );
  },
};

export default linuxPlatform;
