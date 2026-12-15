/** Persists exact CRAB writes before transport. Each authority has its own
 * queue, so a different signer or sandbox never inherits an unsettled call. */

import { join } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import {
  decodeClientMessage,
  encodeMessage,
  type EventMessage,
  FrameReader,
  FrameWriter,
  type SavePattern,
} from "@commonfabric/row-client/protocol";

/** One write held until a terminal response. File handles are process-local. */
export type Write = EventMessage | (SavePattern & { clientEventId: string });

/** Publishes a complete record atomically without replacing an outstanding ID. */
export function journal(base: string, binding: string) {
  const dir = join(base, sha256(new TextEncoder().encode(binding)).toHex());
  Deno.mkdirSync(dir, { recursive: true, mode: 0o700 });
  function file(id: string, suffix = ".crab") {
    if (!/^(?:[0-9a-f]{2}){1,64}$/.test(id)) {
      throw new Error("Invalid write identifier");
    }
    return join(dir, id + suffix);
  }
  function sync() {
    using directory = Deno.openSync(dir);
    directory.syncSync();
  }
  return {
    load() {
      return Array.from(Deno.readDirSync(dir)).filter((e) =>
        e.isFile && (e.name.endsWith(".crab") || e.name.endsWith(".json"))
      ).map((e) => {
        const name = join(dir, e.name);
        const legacy = e.name.endsWith(".json");
        const record = legacy
          ? JSON.parse(Deno.readTextFileSync(name))
          : undefined;
        const reader = legacy
          ? undefined
          : new FrameReader(Deno.readFileSync(name), "payload");
        const path = reader ? reader.text() : record.path;
        const message = decodeClientMessage(
          reader ? reader.blob() : Uint8Array.fromHex(record.bytes),
        );
        reader?.end();
        if (
          (message.kind !== "event" && message.kind !== "save") ||
          !message.clientEventId ||
          e.name !== message.clientEventId + (legacy ? ".json" : ".crab") ||
          typeof path !== "string"
        ) throw new Error("Invalid write journal");
        return {
          event: { ...message, clientEventId: message.clientEventId },
          path,
          handle: 0n,
        };
      });
    },
    put(path: string, event: Write) {
      const tmp = Deno.makeTempFileSync({ dir });
      try {
        const writer = new FrameWriter("payload");
        writer.text(path);
        writer.blob(encodeMessage(event));
        Deno.writeFileSync(tmp, writer.finish(), { mode: 0o600 });
        using fd = Deno.openSync(tmp);
        fd.syncSync();
        Deno.linkSync(tmp, file(event.clientEventId));
        sync();
      } finally {
        Deno.removeSync(tmp);
      }
    },
    remove(id: string) {
      try {
        Deno.removeSync(file(id));
      } catch (error) {
        if (!(error instanceof Deno.errors.NotFound)) throw error;
        Deno.removeSync(file(id, ".json"));
      }
      sync();
    },
  };
}
