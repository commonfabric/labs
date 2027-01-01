/** Bridges low-level FUSE callbacks to a row mount. Request buffers belong to
 * libfuse and have to be copied before the callback returns. */

import type {
  FuseOperationHandlers,
  FuseOperationsPlatform,
  FuseReplySymbols,
} from "../operations.ts";
import {
  EACCES,
  EFBIG,
  EINVAL,
  EIO,
  EISDIR,
  ENOENT,
  ENOTDIR,
  ERANGE,
  EROFS,
  type FusePlatform,
} from "../platform.ts";
import { MAX_FRAME_BYTES } from "@commonfabric/client/protocol";
import { HandleMap, validateVirtualFileRange } from "../handles.ts";
import { getMountOwnership } from "../stat.ts";
import { MountError } from "./peer.ts";
import type { RowMountVfs } from "./vfs.ts";

type Pointer = Deno.PointerValue;
const encoder = new TextEncoder();
const pointer = Deno.UnsafePointer.of;
function string(ptr: Pointer) {
  if (!ptr) throw new MountError("EINVAL");
  return new Deno.UnsafePointerView(ptr).getCString();
}

/** Uses a stable inode per path. Direct I/O keeps every read behind the session fence. */
export function rowHandlers(
  vfs: Pick<
    RowMountVfs,
    | "getattr"
    | "read"
    | "write"
    | "close"
    | "release"
    | "readdir"
    | "getxattr"
    | "listxattr"
    | "readlink"
  >,
  platform: FuseOperationsPlatform & Pick<FusePlatform, "FH_OFFSET">,
  reply: FuseReplySymbols,
): FuseOperationHandlers & { shutdown(): Promise<void> } {
  const ownership = getMountOwnership();
  const pending = new Set<Promise<void>>();
  const errno = {
    EACCES,
    EFBIG,
    EINVAL,
    EIO,
    EISDIR,
    ENOENT,
    ENOTDIR,
    EROFS,
    ENODATA: platform.ENODATA,
    EAGAIN: Deno.build.os === "darwin" ? 35 : 11,
    ENOTSUP: Deno.build.os === "darwin" ? 45 : 95,
  };
  const paths = new Map([[1n, "/"]]);
  const inodes = new Map([["/", 1n]]);
  let next = 1n;
  const handles = new HandleMap();
  function path(ino: bigint) {
    const value = paths.get(ino);
    if (value === undefined) throw new MountError("ENOENT");
    return value;
  }
  function inode(file: string) {
    let ino = inodes.get(file);
    if (!ino) {
      ino = ++next;
      inodes.set(file, ino);
      paths.set(ino, file);
    }
    return ino;
  }
  function child(parent: bigint, name: string) {
    if (!name || name.includes("/") || name === "." || name === "..") {
      throw new MountError("ENOENT");
    }
    return (parent === 1n ? "" : path(parent)) + "/" + name;
  }
  function run(req: Pointer, body: () => Promise<void>) {
    const operation = body().catch((error) => {
      reply.fuse_reply_err(
        req,
        error instanceof MountError ? errno[error.code] : EIO,
      );
    }).finally(() => pending.delete(operation));
    pending.add(operation);
  }
  function buf(req: Pointer, bytes: Uint8Array) {
    reply.fuse_reply_buf(req, pointer(bytes), BigInt(bytes.length));
  }
  function attr(req: Pointer, size: bigint, text: string) {
    const bytes = encoder.encode(text);
    if (!size) reply.fuse_reply_xattr(req, BigInt(bytes.length));
    else if (size < BigInt(bytes.length)) reply.fuse_reply_err(req, ERANGE);
    else buf(req, bytes);
  }
  const deny = (req: Pointer) => {
    reply.fuse_reply_err(req, EROFS);
  };
  const ok = (req: Pointer) => {
    reply.fuse_reply_err(req, 0);
  };
  // One revision guard covers the complete source, even when a multibyte
  // character straddles two writes. Duplicate flushes share one submission.
  const saving = new Map<bigint, Promise<number>>();
  async function flush(ino: bigint, fh: bigint) {
    const handle = handles.get(fh);
    if (!handle?.dirty) return await saving.get(fh);
    handle.dirty = false;
    const save = vfs.write(path(ino), handle.buffer.slice(), fh);
    saving.set(fh, save);
    try {
      return await save;
    } finally {
      saving.delete(fh);
    }
  }
  async function stat(ino: bigint, handle = 0n) {
    const value = await vfs.getattr(path(ino), handle);
    return {
      ino,
      ...value,
      nlink: 1,
      ...ownership,
    };
  }
  return {
    async shutdown() {
      vfs.close();
      await Promise.allSettled(pending);
    },
    lookup(req, parent, name) {
      run(req, async () => {
        const ino = inode(child(parent, string(name)));
        const entry = new ArrayBuffer(platform.ENTRY_PARAM_SIZE);
        platform.writeEntryParam(entry, {
          ino,
          attr: await stat(ino),
          attrTimeout: 0,
          entryTimeout: 0,
        });
        reply.fuse_reply_entry(req, pointer(new Uint8Array(entry)));
      });
    },
    forget(req) {
      reply.fuse_reply_none(req);
    },
    getattr(req, ino, fi) {
      run(req, async () => {
        const b = new ArrayBuffer(platform.STAT_SIZE);
        platform.writeStat(b, await stat(ino, platform.readFileInfo(fi).fh));
        reply.fuse_reply_attr(req, pointer(new Uint8Array(b)), 0);
      });
    },
    open(req, ino, fi) {
      if (!fi) {
        reply.fuse_reply_err(req, EINVAL);
        return;
      }
      platform.writeFileInfo(
        fi,
        handles.open(ino, platform.readFileInfo(fi).flags),
      );
      // direct_io is bit zero of FUSE 2's bitfield and bit one of FUSE 3's.
      const mac = platform.FH_OFFSET === 24;
      const flags = new Uint8Array(
        Deno.UnsafePointerView.getArrayBuffer(fi, 1, mac ? 20 : 4),
      );
      flags[0] |= mac ? 1 : 2;
      reply.fuse_reply_open(req, fi);
    },
    release(req, ino, fi) {
      const { fh } = platform.readFileInfo(fi);
      run(req, async () => {
        try {
          await flush(ino, fh);
          ok(req);
        } finally {
          handles.close(fh);
          vfs.release(fh);
        }
      });
    },
    flush(req, ino, fi) {
      const { fh } = platform.readFileInfo(fi);
      run(req, async () => {
        await flush(ino, fh);
        ok(req);
      });
    },
    opendir(req, _ino, fi) {
      reply.fuse_reply_open(req, fi);
    },
    releasedir: ok,
    readdir(req, ino, size, offset) {
      run(req, async () => {
        const names = await vfs.readdir(path(ino));
        const bytes = new Uint8Array(Number(size));
        let pos = 0;
        for (
          let i = Number(offset);
          i < names.length && pos < bytes.length;
          i++
        ) {
          const name = names[i], file = child(ino, name);
          const info = new ArrayBuffer(platform.STAT_SIZE);
          platform.writeStat(info, {
            ino: inode(file),
            mode: 0,
            nlink: 1,
            size: 0,
          });
          const length = Number(
            reply.fuse_add_direntry(
              req,
              pointer(bytes.subarray(pos)),
              BigInt(bytes.length - pos),
              encoder.encode(name + "\0"),
              pointer(new Uint8Array(info)),
              BigInt(i + 1),
            ),
          );
          if (pos + length > bytes.length) break;
          pos += length;
        }
        buf(req, bytes.subarray(0, pos));
      });
    },
    read(req, ino, size, offset, fi) {
      run(req, async () => {
        const { fh } = platform.readFileInfo(fi);
        const handle = handles.get(fh);
        const data = handle?.dirty
          ? handle.buffer
          : encoder.encode(await vfs.read(path(ino), fh));
        buf(req, data.subarray(Number(offset), Number(offset + size)));
      });
    },
    write(req, ino, data, size, offset, fi) {
      run(req, async () => {
        const { fh } = platform.readFileInfo(fi);
        const file = path(ino);
        const handle = handles.get(fh);
        if (!data || !handle || handle.ino !== ino || offset < 0n) {
          throw new MountError("EINVAL");
        }
        if (saving.has(fh)) throw new MountError("EAGAIN");
        if (
          !validateVirtualFileRange(
            Number(offset),
            Number(size),
            MAX_FRAME_BYTES,
          ).ok
        ) {
          handle.dirty = false;
          throw new MountError("EFBIG");
        }
        const bytes = new Uint8Array(
          Deno.UnsafePointerView.getArrayBuffer(data, Number(size)),
        ).slice();
        if (file.split("/")[3] === "~source") {
          if (offset > BigInt(handle.buffer.length)) {
            handle.dirty = false;
            throw new MountError("EINVAL");
          }
          if (!offset) handles.truncate(fh, 0);
          handles.write(fh, bytes, Number(offset));
          reply.fuse_reply_write(req, size);
          return;
        }
        if (offset !== 0n) throw new MountError("EINVAL");
        const count = await vfs.write(file, bytes, fh);
        reply.fuse_reply_write(req, BigInt(count));
      });
    },
    getxattr(req, ino, name, size) {
      run(
        req,
        async () =>
          attr(req, size, await vfs.getxattr(path(ino), string(name))),
      );
    },
    listxattr(req, ino, size) {
      run(
        req,
        async () =>
          attr(
            req,
            size,
            (await vfs.listxattr(path(ino))).map((k) => k + "\0").join(""),
          ),
      );
    },
    setattr: deny,
    readlink(req, ino) {
      run(req, async () => {
        const address = await vfs.readlink(path(ino));
        reply.fuse_reply_readlink(req, encoder.encode(address + "\0"));
      });
    },
    symlink: deny,
    mkdir: deny,
    unlink: deny,
    rmdir: deny,
    rename: deny,
    setxattr: deny,
    removexattr: deny,
    create: deny,
  };
}
