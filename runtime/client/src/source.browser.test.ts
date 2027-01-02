/** Checks the browser decoder against the native directory's save receipt. */
import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import {
  receive,
  withCreatedSpace,
  withDeployment,
} from "../conformance/mod.ts";
import { chrome, run, unitOnly } from "../integration/browser.ts";
import type * as protocol from "./protocol/mod.ts";
import { signSocketInvocation } from "./host/transport.ts";

describe("directory source", { ignore: unitOnly }, () => {
  it("returns the installed plan digest in the committed save outcome", async () => {
    const bundle = await run(Deno.execPath(), [
      "bundle",
      "--platform",
      "browser",
      "runtime/client/src/protocol/mod.ts",
    ]);
    await withDeployment((d) =>
      d.withDirectory((origin) =>
        withCreatedSpace(
          d,
          origin,
          false,
          async (owner, space, _instance, _did, generation) => {
            const entry = "main.tsx";
            const source =
              `import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const App = pattern((s:PatternState<{title:string}>)=>({title:s.title}));`;
            owner.send(
              await signSocketInvocation(owner, {
                clientEventId: crypto.getRandomValues(new Uint8Array(32))
                  .toHex(),
                kind: "save",
                space,
                requestId: 5,
                lockMode: "init",
                condition: { kind: "first" },
                bundle: {
                  entry,
                  modules: new Map([[entry, new TextEncoder().encode(source)]]),
                },
              }),
            );
            const hex = (await receive(owner)).toHex();
            await chrome(async (page) => {
              const saved = await page.evaluate(async ({ bundle, hex }) => {
                const url = URL.createObjectURL(
                  new Blob([bundle], { type: "text/javascript" }),
                );
                try {
                  const codec: typeof protocol = await import(url);
                  const reply = codec.decodeServerMessage(
                    Uint8Array.fromHex(hex),
                  );
                  if (
                    reply.kind !== "saved" || reply.result.kind !== "accepted"
                  ) throw new Error("Save refused");
                  const { planHash, outcome } = reply.result;
                  if (
                    outcome.kind !== "committed" ||
                    outcome.result.kind !== "value" ||
                    outcome.result.value.kind !== "bytes"
                  ) throw new Error("Missing install digest");
                  return {
                    planHash,
                    outcome: {
                      ...outcome,
                      result: outcome.result.value.value.toHex(),
                    },
                  };
                } finally {
                  URL.revokeObjectURL(url);
                }
              }, { bundle, hex });
              expect(saved.outcome).toEqual({
                kind: "committed",
                requestId: 5,
                generation,
                positions: { space: BigInt(Number.MAX_SAFE_INTEGER) },
                result: saved.planHash,
                minted: [],
              });
            });
          },
        )
      )
    );
  });
});
