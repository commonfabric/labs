import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { browserCoreCodec } from "../../core/abi/browser-codec.ts";
import { provision } from "../demo/serve.ts";
import { openLocalSession } from "../demo/session.ts";
import { buildFixture } from "../scripts/native-fixture.ts";
import { buildShell, resolveFirst } from "../src/boot/assets.ts";
import { readCoreReply } from "../src/protocol/binary.ts";
import { decodeServerMessage, encodeMessage } from "../src/protocol/mod.ts";
import { bindWasmCore } from "../src/worker/mod.ts";
import { chrome, root, run, unitOnly, withShell } from "./browser.ts";

describe("installed members", { ignore: unitOnly }, () => {
  it("keeps the provider on its own subscription across a window refresh", async () => {
    const dir = await Deno.makeTempDir();
    try {
      await Deno.mkdir(join(dir, "public"));
      const { fixture, server } = await buildFixture(
        dir,
        fromFileUrl(new URL("./members.rs", import.meta.url)),
      );
      const hashes: number[][] = JSON.parse(await run(fixture, [dir]));
      const [hash, provider] = hashes.map((bytes) =>
        new Uint8Array(bytes).toHex()
      );
      const wasmPath = join(dir, "public", "commonfabric_core_wasm.wasm");
      await run(
        "bash",
        ["wasm/build-browser.sh", wasmPath],
        new URL("runtime/core/", root),
      );
      const wasm = await WebAssembly.compile(await Deno.readFile(wasmPath));
      {
        await using resources = new AsyncDisposableStack();
        let providerId = "";
        const { child, ids, signers } = await provision(
          resources,
          [{ dir }],
          dir,
          server,
          async (db) => {
            const bytes = JSON.parse(await run(fixture, [dir, db]));
            providerId = new Uint8Array(bytes).toHex();
          },
        );
        const origin = child.native + "/spaces/" + ids[0];
        const { frame, socket, sub } = await openLocalSession(origin, 0, {
          hash,
        }, signers);
        try {
          const filled = await resolveFirst(frame, wasm);
          const first = decodeServerMessage(filled);
          if (first.kind !== "first" || !first.changes) {
            throw new Error("Missing first paint");
          }
          const paint = browserCoreCodec.decodeChanges(first.changes);

          expect(
            paint.changes.some((change) =>
              change.kind === "Mount" &&
              change.templateKey.planHash === provider
            ),
          ).toBe(false);
          expect(new TextDecoder().decode(filled)).toContain(providerId);
          const core = bindWasmCore(
            (await WebAssembly.instantiate(wasm, {})).exports,
          );
          const receive = () => {
            const next = Promise.withResolvers<Uint8Array<ArrayBuffer>>();
            socket.onmessage = (message) =>
              next.resolve(new Uint8Array(message.data));
            socket.onclose = () =>
              next.reject(new Error("Subscription closed"));
            return next.promise;
          };
          const deliver = async (bytes: Uint8Array<ArrayBuffer>) => {
            const message = decodeServerMessage(bytes);
            if (message.kind !== "first" && message.kind !== "frame") {
              throw new Error("Expected delivery, got " + message.kind);
            }
            browserCoreCodec.decodeDelivery(
              readCoreReply(await core.deliver(bytes)),
              message.seq,
            );
            return browserCoreCodec.decodeChanges(
              readCoreReply(await core.tick(Date.now())),
            );
          };
          await deliver(filled);
          const part = receive();
          socket.send(encodeMessage({
            ...sub,
            subId: 2,
            requestId: 2,
            instance: providerId,
            view: 0,
            page: "public",
          }));
          const opened = await deliver(await part);
          expect(opened.changes.some((change) =>
            change.kind === "Mount" &&
            change.templateKey.planHash === provider
          )).toBe(true);

          const refreshed = receive();
          socket.send(
            encodeMessage({
              kind: "window",
              subId: sub.subId,
              requestId: 3,
              window: { ...sub.window, count: 1 },
            }),
          );
          const changed = await deliver(await refreshed);
          expect(
            changed.changes.some((change) =>
              change.kind === "Mount" &&
              change.templateKey.planHash === provider
            ),
          ).toBe(false);
        } finally {
          socket.close();
        }
      }
      const { js, worker, map } = await buildShell();
      await Deno.writeFile(join(dir, "public", "main.js"), js);
      await Deno.writeFile(join(dir, "public", "worker.js"), worker);
      if (map) await Deno.writeFile(join(dir, "public", "map.js"), map);
      await Deno.writeTextFile(
        join(dir, "manifest.json"),
        JSON.stringify({ root: hash, plans: [{ hash }, { hash: provider }] }),
      );
      await withShell([
        "runtime/client/demo/serve.ts",
        join(dir, "server.json"),
      ], async (address) => {
        await chrome(async (page) => {
          await page.goto("http://" + address + "/?viewer=0");
          await page.locator('body[data-ready="true"]').waitFor();

          await page.locator("main cf-part button").first().waitFor();
        });
      }, { ROW_FIXTURE_SERVER: server });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
