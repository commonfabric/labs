/**
 * A record of the SQLite connections a thread holds open, which another thread
 * of the process can read, so that the connections of a thread that ended
 * without closing them can be closed from outside it.
 *
 * `@db/sqlite` holds a connection as a raw handle, not as a resource of the
 * thread's runtime, so ending a worker thread closes nothing: the connection
 * keeps its file descriptors and its page cache, up to the `cache_size` the
 * engine sets, for as long as the process runs. A statement the thread left
 * part way through also keeps its read transaction open, which stops every
 * WAL checkpoint of the file from completing, and the WAL then grows without
 * bound. The record is how the thread that started the worker learns which
 * connections to close once the worker's thread has ended.
 *
 * The record is a `SharedArrayBuffer` of handle slots. The thread that opens a
 * connection writes the handle into a free slot before it does anything else
 * with it, and clears the slot before it closes the connection itself, so a
 * slot that still holds a handle once the thread has ended names a connection
 * nothing closed. The order is what keeps the record from naming a closed
 * connection: a thread ended between opening and recording, or between
 * clearing and closing, leaves a connection open and unrecorded, which leaks
 * it, and never a record of one it closed.
 *
 * {@link closeLeftConnections} closes what the slots name. It may be called
 * only once the thread that wrote them has ended, since closing a connection
 * that thread could still use would free memory under it.
 */

import type { Database } from "@db/sqlite";

import { describeFailure } from "@commonfabric/js-values/describe-failure";

import {
  libraryPath,
  type LibrarySource,
  librarySource,
} from "./column-origin.ts";

/** How many connections a record holds by default. */
export const DEFAULT_CONNECTION_LEDGER_SLOTS = 64;

/**
 * The connections one thread holds open, as handles in slots of a
 * `SharedArrayBuffer` that every thread holding the buffer reads alike.
 */
export class ConnectionLedger {
  #slots: BigInt64Array;

  /**
   * A record over `buffer`, which the thread that started this one shares
   * with it. Its length is a whole number of slots of eight bytes.
   */
  constructor(buffer: SharedArrayBuffer) {
    if (buffer.byteLength === 0 || buffer.byteLength % 8 !== 0) {
      throw new RangeError(
        `a connection ledger's buffer holds whole eight-byte slots; this ` +
          `one has ${buffer.byteLength} bytes`,
      );
    }
    this.#slots = new BigInt64Array(buffer);
  }

  /** The buffer the record is held in, to hand to another thread. */
  get buffer(): SharedArrayBuffer {
    return this.#slots.buffer as SharedArrayBuffer;
  }

  /** The handles the record names, in slot order. */
  get handles(): bigint[] {
    const handles: bigint[] = [];
    for (let slot = 0; slot < this.#slots.length; slot++) {
      const handle = Atomics.load(this.#slots, slot);
      if (handle !== 0n) handles.push(handle);
    }
    return handles;
  }

  /**
   * Writes `database`'s handle into a free slot, and returns the function
   * that clears it, which the caller calls just before closing `database`,
   * and which clears nothing after its first call. Returns `undefined`,
   * recording nothing, when every slot is taken, and throws for a closed
   * `database`.
   */
  record(database: Database): (() => void) | undefined {
    // A closed connection keeps its handle's address, which names freed
    // memory once it is closed.
    if (!database.open) {
      throw new Error("a closed SQLite connection cannot be recorded");
    }
    const handle = BigInt(Deno.UnsafePointer.value(database.unsafeHandle));
    for (let slot = 0; slot < this.#slots.length; slot++) {
      if (Atomics.compareExchange(this.#slots, slot, 0n, handle) === 0n) {
        // Clears once: a second call could otherwise clear the record of a
        // later connection that took the same slot at the same address.
        let cleared = false;
        return () => {
          if (cleared) return;
          cleared = true;
          Atomics.compareExchange(this.#slots, slot, handle, 0n);
        };
      }
    }
    return undefined;
  }

  /**
   * Clears every slot and returns the handles they held. Each handle is
   * returned to one caller only, however many threads take at once.
   */
  take(): bigint[] {
    const taken: bigint[] = [];
    for (let slot = 0; slot < this.#slots.length; slot++) {
      const handle = Atomics.exchange(this.#slots, slot, 0n);
      if (handle !== 0n) taken.push(handle);
    }
    return taken;
  }

  /** A record of `slots` slots over a buffer of its own. */
  static create(slots = DEFAULT_CONNECTION_LEDGER_SLOTS): ConnectionLedger {
    if (!Number.isSafeInteger(slots) || slots <= 0) {
      throw new RangeError(
        `a connection ledger holds a positive whole number of slots, not ` +
          `${slots}`,
      );
    }
    return new ConnectionLedger(new SharedArrayBuffer(slots * 8));
  }
}

/** What {@link closeLeftConnections} did. */
export type LeftConnections =
  | { closed: number }
  | { closed: 0; problem: string };

/**
 * Closes every connection `ledger` names and clears its slots: finalizes the
 * statements each still holds, then closes it. Call it only once every thread
 * that records into `ledger` has ended (the module's doc comment says why).
 * Returns how many it closed, or why it could close none: the symbols it
 * calls bind against the libsqlite3 file `source` names, which is the one
 * `@db/sqlite` loaded unless a test names another, and a process whose file
 * cannot be found or bound again leaves the connections open and recorded.
 */
export async function closeLeftConnections(
  ledger: ConnectionLedger,
  source: LibrarySource = librarySource(),
): Promise<LeftConnections> {
  if (ledger.handles.length === 0) return { closed: 0 };
  const bound = await bindCloseSymbols(source);
  if ("problem" in bound) return { closed: 0, problem: bound.problem };
  const { symbols } = bound.lib;
  let closed = 0;
  for (const value of ledger.take()) {
    const handle = Deno.UnsafePointer.create(value);
    for (
      let statement = symbols.sqlite3_next_stmt(handle, null);
      statement !== null;
      statement = symbols.sqlite3_next_stmt(handle, null)
    ) {
      symbols.sqlite3_finalize(statement);
    }
    symbols.sqlite3_close_v2(handle);
    closed += 1;
  }
  return { closed };
}

const CLOSE_SYMBOLS = {
  sqlite3_next_stmt: { parameters: ["pointer", "pointer"], result: "pointer" },
  sqlite3_finalize: { parameters: ["pointer"], result: "i32" },
  sqlite3_close_v2: { parameters: ["pointer"], result: "i32" },
} as const;

type CloseLibrary = Deno.DynamicLibrary<typeof CLOSE_SYMBOLS>;

/** The bindings of this thread, by the source they bind against. */
const closeBindings = new Map<
  string,
  Promise<{ lib: CloseLibrary } | { problem: string }>
>();

/**
 * Helper for {@link closeLeftConnections}, which binds the symbols it calls
 * against the file `source` names, once per thread and source.
 */
function bindCloseSymbols(
  source: LibrarySource,
): Promise<{ lib: CloseLibrary } | { problem: string }> {
  const key = source.kind === "path" ? `path:${source.path}` : source.kind;
  let binding = closeBindings.get(key);
  if (binding !== undefined) return binding;
  binding = (async () => {
    const found = await libraryPath(source);
    if ("problem" in found) return found;
    try {
      return { lib: Deno.dlopen(found.path, CLOSE_SYMBOLS) };
    } catch (e) {
      return {
        problem: `${found.label} names ${found.path}, whose connection ` +
          `symbols could not be bound (${describeFailure(e)})`,
      };
    }
  })();
  closeBindings.set(key, binding);
  return binding;
}
