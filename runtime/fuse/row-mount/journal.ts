/** Persists exact CRAB writes before transport. Each authority has its own
 * queue, so a different signer or sandbox never inherits an unsettled call. */

import { join } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import {
  decodeClientMessage,
  encodeMessage,
  type EventMessage,
  type SavePattern,
} from "@commonfabric/row-client/protocol";

/** One write held until a terminal response. File handles are process-local. */
export type Write = EventMessage | (SavePattern & { clientEventId: string });

/** Publishes a complete record atomically without replacing an outstanding ID. */
export function journal(base: string, binding: string) {
  const dir = join(base, sha256(new TextEncoder().encode(binding)).toHex());
  Deno.mkdirSync(dir, { recursive: true, mode: 0o700 });
  function file(id: string) {
    if (!/^(?:[0-9a-f]{2}){1,64}$/.test(id)) {
      throw new Error("Invalid write identifier");
    }
    return join(dir, id + ".json");
  }
  function sync() {
    using directory = Deno.openSync(dir);
    directory.syncSync();
  }
  return {
    load() {
      return Array.from(Deno.readDirSync(dir)).filter((e) =>
        e.isFile && e.name.endsWith(".json")
      ).map((e) => {
        const record = JSON.parse(Deno.readTextFileSync(join(dir, e.name)));
        const message = decodeClientMessage(Uint8Array.fromHex(record.bytes));
        if (
          (message.kind !== "event" && message.kind !== "save") ||
          !message.clientEventId ||
          e.name !== message.clientEventId + ".json" ||
          typeof record.path !== "string"
        ) throw new Error("Invalid write journal");
        return {
          event: { ...message, clientEventId: message.clientEventId },
          path: record.path,
          handle: 0n,
        };
      });
    },
    put(path: string, event: Write) {
      const tmp = Deno.makeTempFileSync({ dir });
      try {
        Deno.writeTextFileSync(
          tmp,
          JSON.stringify({ path, bytes: encodeMessage(event).toHex() }),
          { mode: 0o600 },
        );
        using fd = Deno.openSync(tmp);
        fd.syncSync();
        Deno.linkSync(tmp, file(event.clientEventId));
        sync();
      } finally {
        Deno.removeSync(tmp);
      }
    },
    remove(id: string) {
      Deno.removeSync(file(id));
      sync();
    },
  };
}
