/** Maps row filesystem operations to the native callback table. */
import type { AnyCallback, FuseLib, FusePlatform } from "./platform.ts";

/** The libfuse functions the operations reply through. */
export type FuseReplySymbols = Pick<
  FuseLib["symbols"],
  | "fuse_reply_err"
  | "fuse_reply_entry"
  | "fuse_reply_attr"
  | "fuse_reply_buf"
  | "fuse_reply_open"
  | "fuse_reply_readlink"
  | "fuse_reply_write"
  | "fuse_reply_create"
  | "fuse_reply_xattr"
  | "fuse_reply_none"
  | "fuse_add_direntry"
>;

/** The struct layouts and platform constants the operations use. */
export type FuseOperationsPlatform = Pick<
  FusePlatform,
  | "STAT_SIZE"
  | "ENTRY_PARAM_SIZE"
  | "STAT_ST_SIZE_OFFSET"
  | "writeStat"
  | "writeEntryParam"
  | "readFileInfo"
  | "writeFileInfo"
  | "O_TRUNC"
  | "ENODATA"
  | "ENOTSUP"
>;
/** The parameters of each operation, as libfuse calls it. */
const OPERATION_DEFINITIONS = {
  lookup: { parameters: ["pointer", "u64", "pointer"], result: "void" },
  forget: { parameters: ["pointer", "u64", "u64"], result: "void" },
  getattr: { parameters: ["pointer", "u64", "pointer"], result: "void" },
  setattr: {
    parameters: ["pointer", "u64", "pointer", "i32", "pointer"],
    result: "void",
  },
  readlink: { parameters: ["pointer", "u64"], result: "void" },
  symlink: {
    parameters: ["pointer", "pointer", "u64", "pointer"],
    result: "void",
  },
  mkdir: { parameters: ["pointer", "u64", "pointer", "u32"], result: "void" },
  unlink: { parameters: ["pointer", "u64", "pointer"], result: "void" },
  rmdir: { parameters: ["pointer", "u64", "pointer"], result: "void" },
  open: { parameters: ["pointer", "u64", "pointer"], result: "void" },
  read: {
    parameters: ["pointer", "u64", "usize", "i64", "pointer"],
    result: "void",
  },
  write: {
    parameters: ["pointer", "u64", "pointer", "usize", "i64", "pointer"],
    result: "void",
  },
  flush: { parameters: ["pointer", "u64", "pointer"], result: "void" },
  release: { parameters: ["pointer", "u64", "pointer"], result: "void" },
  opendir: { parameters: ["pointer", "u64", "pointer"], result: "void" },
  readdir: {
    parameters: ["pointer", "u64", "usize", "i64", "pointer"],
    result: "void",
  },
  releasedir: { parameters: ["pointer", "u64", "pointer"], result: "void" },
  listxattr: { parameters: ["pointer", "u64", "usize"], result: "void" },
  removexattr: { parameters: ["pointer", "u64", "pointer"], result: "void" },
  create: {
    parameters: ["pointer", "u64", "pointer", "u32", "pointer"],
    result: "void",
  },
} as const satisfies Record<string, Deno.UnsafeCallbackDefinition>;

type OperationDefinitions = typeof OPERATION_DEFINITIONS;

/**
 * Each operation's handler. The operations whose signatures differ between
 * platforms take the arguments `FusePlatform`'s callback factories pass on.
 */
export type FuseOperationHandlers =
  & {
    [K in keyof OperationDefinitions]: Deno.UnsafeCallbackFunction<
      OperationDefinitions[K]["parameters"],
      OperationDefinitions[K]["result"]
    >;
  }
  & {
    getxattr: Parameters<FusePlatform["createGetxattrCallback"]>[0];
    setxattr: Parameters<FusePlatform["createSetxattrCallback"]>[0];
    rename: Parameters<FusePlatform["createRenameCallback"]>[0];
  };
/** The native callbacks of a mount's operations, and the table holding them. */
export interface RegisteredFuseOperations {
  /** The `fuse_lowlevel_ops` table, holding a pointer to each callback. */
  readonly table: ArrayBuffer;

  /** Releases the callbacks; the table must no longer be in use. */
  close(): void;
}

/**
 * Wraps `handlers` as native callbacks and lays them out in `platform`'s
 * `fuse_lowlevel_ops` table. The extended attribute writes are left out of
 * the table unless `cfcWritebackXattrs` is set, so the kernel answers them
 * itself.
 */
export function registerFuseOperations(
  platform: Pick<
    FusePlatform,
    | "OPS_SIZE"
    | "OPS_OFFSETS"
    | "createGetxattrCallback"
    | "createSetxattrCallback"
    | "createRenameCallback"
  >,
  handlers: FuseOperationHandlers,
  cfcWritebackXattrs: boolean,
): RegisteredFuseOperations {
  const callbacks: AnyCallback[] = [];
  const table = new ArrayBuffer(platform.OPS_SIZE);
  const view = new DataView(table);
  const set = (name: string, callback: AnyCallback) => {
    callbacks.push(callback);
    view.setBigUint64(
      platform.OPS_OFFSETS[name],
      BigInt(Deno.UnsafePointer.value(callback.pointer)),
      true,
    );
  };
  const D = OPERATION_DEFINITIONS;
  set("lookup", new Deno.UnsafeCallback(D.lookup, handlers.lookup));
  set("forget", new Deno.UnsafeCallback(D.forget, handlers.forget));
  set("getattr", new Deno.UnsafeCallback(D.getattr, handlers.getattr));
  set("setattr", new Deno.UnsafeCallback(D.setattr, handlers.setattr));
  set("readlink", new Deno.UnsafeCallback(D.readlink, handlers.readlink));
  set("symlink", new Deno.UnsafeCallback(D.symlink, handlers.symlink));
  set("mkdir", new Deno.UnsafeCallback(D.mkdir, handlers.mkdir));
  set("unlink", new Deno.UnsafeCallback(D.unlink, handlers.unlink));
  set("rmdir", new Deno.UnsafeCallback(D.rmdir, handlers.rmdir));
  set("rename", platform.createRenameCallback(handlers.rename));
  set("open", new Deno.UnsafeCallback(D.open, handlers.open));
  set("read", new Deno.UnsafeCallback(D.read, handlers.read));
  set("write", new Deno.UnsafeCallback(D.write, handlers.write));
  set("flush", new Deno.UnsafeCallback(D.flush, handlers.flush));
  set("release", new Deno.UnsafeCallback(D.release, handlers.release));
  set("opendir", new Deno.UnsafeCallback(D.opendir, handlers.opendir));
  set("readdir", new Deno.UnsafeCallback(D.readdir, handlers.readdir));
  set(
    "releasedir",
    new Deno.UnsafeCallback(D.releasedir, handlers.releasedir),
  );
  set("getxattr", platform.createGetxattrCallback(handlers.getxattr));
  set("listxattr", new Deno.UnsafeCallback(D.listxattr, handlers.listxattr));
  if (cfcWritebackXattrs) {
    set("setxattr", platform.createSetxattrCallback(handlers.setxattr));
    set(
      "removexattr",
      new Deno.UnsafeCallback(D.removexattr, handlers.removexattr),
    );
  }
  set("create", new Deno.UnsafeCallback(D.create, handlers.create));
  return {
    table,
    close() {
      for (const callback of callbacks) callback.close();
    },
  };
}
