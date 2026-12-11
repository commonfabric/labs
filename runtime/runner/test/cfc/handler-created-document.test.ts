/**
 * Runs compiled patterns whose handlers make a new document holding a field
 * under `writeAuthorizedBy`, to hold the handler the policy names and one it
 * does not to the same requirement however each writes the document.
 */

import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { Runtime } from "../../src/runtime.ts";
import { StorageManager } from "../../src/storage/cache.deno.ts";

const signer = await Identity.fromPassphrase("cfc-handler-created-document");
const space = signer.did();

/** Ways a handler body writes `fresh`, a new document, from `event.text`. */
const writes = {
  "`set()`": `fresh.set({ note: event.text, title: "untitled" });`,
  "`setRaw()`": `fresh.setRaw({ note: event.text, title: "untitled" });`,
  "`setRaw()` of the field, then `set()` of another field":
    `fresh.setRaw({ note: event.text }); fresh.key("title").set("untitled");`,
  "`set()` of another field, then `setRaw()`": `fresh.key("title").set("first");
     fresh.setRaw({ note: event.text, title: "untitled" });`,
};

describe("prepare", () => {
  let runtime: Runtime;
  let manager: ReturnType<typeof StorageManager.emulate>;

  beforeEach(() => {
    manager = StorageManager.emulate({ as: signer });
    runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
      trustSnapshotProvider: () => ({
        id: signer.did(),
        actingPrincipal: signer.did(),
      }),
    });
  });

  afterEach(async () => {
    await runtime.dispose();
    await manager.close();
  });

  /**
   * Runs a pattern with two handlers that each make a new document with
   * `write` and append it to the list `out`: `record`, which the policy of
   * the document's `note` names, and `forge`, which it does not. Sends
   * `handler` one event and returns what `out` then holds.
   */
  const appended = async (
    handler: "record" | "forge",
    write: string,
  ): Promise<unknown> => {
    const body = `(event, { out }) => {
      // deno-lint-ignore no-explicit-any
      const fresh = Writable.for<Rec>("made " + event.text) as any;
      ${write}
      out.push(fresh);
    }`;
    const compiled = await runtime.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `/// <cts-enable />
          import { Default, handler, pattern, Writable, WriteAuthorizedBy } from "commonfabric";
          type Rec = { note: WriteAuthorizedBy<string, typeof record>; title: string };
          // The state of \`record\` leaves \`Rec\` out, which names \`record\`.
          // deno-lint-ignore no-explicit-any
          const record = handler<{ text: string }, { out: Writable<any[]> }>(${body});
          const forge = handler<{ text: string }, { out: Writable<Rec[]> }>(${body});
          export default pattern<{ out: Writable<Default<Rec[], []>> }>(
            ({ out }) => ({ out, record: record({ out }), forge: forge({ out }) }),
          );
        `,
      }],
    });
    const tx = runtime.edit();
    const result = runtime.run(
      tx,
      compiled,
      {},
      // deno-lint-ignore no-explicit-any
      runtime.getCell<any>(space, "result", compiled.resultSchema, tx),
    );
    runtime.prepareTxForCommit(tx);
    expect((await tx.commit().settled).error).toBeUndefined();
    const cancel = result.sink(() => {});
    await runtime.idle();
    result.key(handler).send({ text: "written" });
    await runtime.idle();
    await manager.synced();
    const out = await result.key("out").pull();
    cancel();
    return out;
  };

  describe("for a new document with a field under `writeAuthorizedBy`", () => {
    for (const [name, write] of Object.entries(writes)) {
      it(`leaves the list empty where a handler the policy does not name writes the document with ${name}`, async () => {
        expect(await appended("forge", write)).toEqual([]);
      });

      it(`appends the document where the handler the policy names writes it with ${name}`, async () => {
        expect(await appended("record", write)).toEqual([
          { note: "written", title: "untitled" },
        ]);
      });
    }
  });
});
