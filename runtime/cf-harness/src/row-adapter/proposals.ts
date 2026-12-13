/** Provides the trusted shell with a directory of unapproved CRAB events.
 * A reader must acquire fresh review evidence before submitting any event. */

import { join } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import {
  decodeClientMessage,
  encodeMessage,
  type EventMessage,
} from "@commonfabric/row-client/protocol";

/** Isolates handoffs by deployment, issuer, signer, space, target and plan. */
export function proposalStore(base: string, binding: string[]) {
  const dir = join(
    base,
    sha256(new TextEncoder().encode(JSON.stringify(binding))).toHex(),
  );
  function read(path: string) {
    const event = decodeClientMessage(Deno.readFileSync(path));
    if (event.kind !== "event" || event.evidence) {
      throw new Error("Invalid review proposal");
    }
    return event;
  }
  return {
    directory: dir,
    put(event: EventMessage) {
      Deno.mkdirSync(dir, { recursive: true, mode: 0o700 });
      const path = join(dir, event.clientEventId + ".crab");
      const tmp = Deno.makeTempFileSync({ dir });
      try {
        Deno.writeFileSync(tmp, encodeMessage(event), { mode: 0o600 });
        using file = Deno.openSync(tmp);
        file.syncSync();
        try {
          Deno.linkSync(tmp, path);
          using directory = Deno.openSync(dir);
          directory.syncSync();
        } catch (error) {
          if (!(error instanceof Deno.errors.AlreadyExists)) throw error;
          const prior = read(path);
          if (
            prior.handler !== event.handler ||
            prior.arguments.toHex() !== event.arguments.toHex()
          ) throw new Error("Conflicting review proposal");
        }
      } finally {
        Deno.removeSync(tmp);
      }
    },
    list() {
      try {
        return Array.from(Deno.readDirSync(dir)).filter((e) =>
          e.isFile && /^[0-9a-f]{64}\.crab$/.test(e.name)
        ).map((e) => read(join(dir, e.name)));
      } catch (error) {
        if (error instanceof Deno.errors.NotFound) return [];
        throw error;
      }
    },
  };
}
