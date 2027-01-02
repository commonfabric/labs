/** Checks source delivery and native compilation through the filled shell. */

import { expect } from "@std/expect";
import { fromFileUrl, join, toFileUrl } from "@std/path";

import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { buildFixture } from "../scripts/native-fixture.ts";
import { buildShell } from "../src/boot/assets.ts";
import {
  decodeClientMessage,
  decodeOutcomeQuery,
  decodeServerMessage,
} from "../src/protocol/mod.ts";
import { chrome, root, run, unitOnly, withShell } from "./browser.ts";
import type {} from "./source-page.ts";
import { type Wire, withProxy } from "./wire.ts";

const origin = "http://demo.localhost:8092";
const entry = "main.tsx";
const marker = "source-only-π";
const source =
  `import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
export const App = pattern((s: PatternState<{ title: string }>) => ({ [UI]: <div>{s.title}</div> }));
// ${marker} ${"x".repeat(32 * 1024)}
`;

/** Builds the root without installing any source in the database. */
async function prepare(dir: string) {
  const assets = join(dir, "public");
  await Deno.mkdir(assets);
  const { fixture, server } = await buildFixture(
    dir,
    fromFileUrl(new URL("./source.rs", import.meta.url)),
  );
  await run("bash", [
    "wasm/build-browser.sh",
    join(assets, "commonfabric_core_wasm.wasm"),
  ], new URL("runtime/core/", root));
  const { js, worker, map } = await buildShell("integration/source-page.ts");
  await Deno.writeFile(join(assets, "main.js"), js);
  await Deno.writeFile(join(assets, "worker.js"), worker);
  if (map) await Deno.writeFile(join(assets, "map.js"), map);
  return { fixture, server };
}

/** Selects the executable for the next shell launch and derives its manifest. */
async function selectRoot(dir: string, fixture: string, text: string) {
  const expected = JSON.parse(
    await run(fixture, [], toFileUrl(dir), [entry, { [entry]: text }]),
  );
  const planHash = Uint8Array.from(expected.planHash).toHex();
  const bundleHash = Uint8Array.from(expected.bundleHash).toHex();
  const lock = new TextEncoder().encode(expected.lock).toBase64();
  await Deno.writeTextFile(
    join(dir, "manifest.json"),
    JSON.stringify({
      root: planHash,
      plans: [{ hash: planHash }],
    }),
  );
  const config = join(dir, "server.json");
  await Deno.writeTextFile(
    config,
    JSON.stringify({
      listen: "127.0.0.1:0",
      static_dir: join(dir, "public"),
      data_dir: dir,
      compile: { mode: "isolated" },
    }),
  );
  await Deno.writeTextFile(
    join(dir, "demo.json"),
    JSON.stringify({
      lineage: JSON.parse(expected.lock).lineage,
      plans: [join(dir, "instance.plan")],
      bootstrap: expected.bootstrap,
    }),
  );
  const found = {
    kind: "found",
    planHash,
    bundleHash,
    entry,
    lock,
    modules: [[entry, new TextEncoder().encode(text).toBase64()]],
    debug: Uint8Array.from(expected.debug).toBase64(),
    compilerVersion: expected.compilerVersion,
    declaration: { module: entry, export: expected.export },
  };
  return { config, planHash, lock, found };
}

/** Starts a fresh Chrome process against the stock server and its shell. */
function visit(
  server: string,
  config: string,
  test: (page: Page, wire: Wire) => Promise<void>,
) {
  return withShell(
    [
      "runtime/client/integration/source-shell.ts",
      "--cache-assets",
      "--dev-origin",
      origin,
      config,
    ],
    (local) =>
      withProxy(
        local,
        true,
        (resolver, wire) => chrome((page) => test(page, wire), [resolver]),
      ),
    { ROW_FIXTURE_SERVER: server },
  );
}

/** Checks the prefilled HTTP response before the first editor request. */
async function open(
  page: Page,
  wire: Wire,
  viewer: number,
  bundleHash: string,
) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const requests: string[] = [];
  page.on("websocket", (socket) => {
    socket.on("socketerror", (error) => errors.push(String(error)));
    socket.on("framesent", ({ payload }) => {
      if (typeof payload === "string") errors.push("Expected binary request");
      else {
        const bytes = new Uint8Array(payload);
        requests.push(
          bytes[5] === 24
            ? decodeOutcomeQuery(bytes).kind
            : decodeClientMessage(bytes).kind,
        );
      }
    });
  });
  const opened = page.waitForEvent("websocket");
  const response = await page.goto(origin + "/?viewer=" + viewer);
  expect(response?.status()).toBe(200);
  const html = await response!.text();
  expect(new Set(html.match(/\/assets\/[a-f0-9]{64}\.(?:js|wasm)/g)).size).toBe(
    3,
  );
  const socket = await opened;
  await page.locator('body[data-ready="true"]').waitFor();
  expect(await page.locator("main").textContent()).toBe("Title");
  const { state } = JSON.parse((await page.locator("#first").textContent())!);
  const first = Uint8Array.fromBase64(state.first);
  const sub = decodeClientMessage(Uint8Array.fromBase64(state.request));
  if (sub.kind !== "subscribe") throw new Error("Expected subscription");
  expect(decodeServerMessage(first).kind).toBe("first");
  expect(html).not.toContain(marker);
  expect(html).not.toContain(bundleHash);
  expect(new TextDecoder().decode(first)).not.toContain(marker);
  expect(first.toHex()).not.toContain(bundleHash);
  const sizes = {
    html: new TextEncoder().encode(html).length,
    first: first.length,
  };
  const traffic = () => wire(new URL(socket.url()).pathname);
  expect(requests).toEqual([]);
  return { sizes, traffic, requests, errors, sub, socket };
}

/** Checks the negotiated extension and isolates the first binary reply. */
function firstReply({ inbound }: ReturnType<Wire>) {
  const split = inbound.indexOf("\r\n\r\n");
  expect(split).toBeGreaterThan(0);
  const headers = inbound.subarray(0, split).toString();
  expect(headers).toMatch(/^Sec-WebSocket-Protocol: cf-row-v1$/im);
  expect(headers).toMatch(
    /^Sec-WebSocket-Extensions: permessage-deflate; server_no_context_takeover; client_no_context_takeover$/im,
  );
  return inbound.subarray(split + 4);
}

/** Preserves the module and lock bytes across Playwright's JSON boundary. */
function fetchSource(page: Page, hash: string, space?: string) {
  return page.evaluate(async ({ hash, space }) => {
    const result = await document.sourceHost.fetchSource(hash, space);
    if (result.kind !== "found") return result;
    return {
      ...result,
      modules: Array.from(
        result.modules,
        ([path, bytes]) => [path, bytes.toBase64()],
      ),
      lock: result.lock?.toBase64(),
      debug: result.debug?.toBase64(),
    };
  }, { hash, space });
}

/** Submits the editor's snapshot on the mounted host's connection. */
function savePattern(
  page: Page,
  text: string,
  lock: string,
  condition: { kind: "first" } | { kind: "expectedRevision"; revision: number },
) {
  return page.evaluate(async ({ entry, text, lock, condition }) => {
    const result = await document.sourceHost.savePattern({
      entry,
      lock: Uint8Array.fromBase64(lock),
      modules: new Map([[entry, new TextEncoder().encode(text)]]),
      condition: condition.kind === "first"
        ? { kind: "first" }
        : { kind: "expectedRevision", revision: BigInt(condition.revision) },
    });
    if (
      result.kind === "recovered" && result.outcome.kind === "committed" &&
      result.outcome.result.kind === "value" &&
      result.outcome.result.value.kind === "bytes"
    ) {
      return {
        kind: "recovered" as const,
        planHash: result.outcome.result.value.value.toHex(),
      };
    }
    return result.kind === "accepted"
      ? { ...result, lock: result.lock.toBase64() }
      : result;
  }, { entry, text, lock, condition });
}

describe("source", { ignore: unitOnly }, () => {
  it("saves only for the owner and delivers source only on demand over compressed WebSockets", async () => {
    // T-CLIENT-22, T-LABEL-31 and T-LIFE-14 share one durable installation.

    const dir = await Deno.makeTempDir();
    try {
      const { fixture, server } = await prepare(dir);
      const { config, planHash, lock, found } = await selectRoot(
        dir,
        fixture,
        source,
      );
      const edit = source.replaceAll("div>", "span>");
      let editedHash = "";
      await visit(server, config, async (owner, wire) => {
        const browser = owner.context().browser()!;
        const other = await browser.newPage();
        const cold = await open(owner, wire, 0, found.bundleHash);
        const guest = await open(other, wire, 1, found.bundleHash);
        const missing = { kind: "no-source", planHash };
        expect(await fetchSource(owner, planHash)).toEqual(missing);
        const unknown = "ff".repeat(32);
        expect(await fetchSource(owner, unknown)).toEqual({
          kind: "refused",
          planHash: unknown,
          reason: "refused",
        });
        expect(
          await savePattern(other, source, lock, {
            kind: "expectedRevision",
            revision: 1,
          }),
        ).toEqual({
          kind: "refused",
        });
        expect(guest.requests).toEqual(["save"]);
        firstReply(guest.traffic());
        expect(guest.traffic().outbound[0]).toBe(0xc2);
        expect(await fetchSource(owner, planHash)).toEqual(missing);

        const offset = cold.traffic().outbound.length;
        const saved = await savePattern(owner, source, lock, {
          kind: "expectedRevision",
          revision: 1,
        });
        if (
          saved.kind !== "accepted" || saved.outcome.kind !== "committed" ||
          saved.outcome.result.kind !== "value" ||
          saved.outcome.result.value.kind !== "bytes"
        ) {
          throw new Error(
            "Expected a committed installation digest, got " + saved.kind,
          );
        }
        expect(saved.outcome.result.value.value).toHaveLength(32);
        expect(saved).toEqual({
          kind: "accepted",
          planHash,
          lock,
          diagnostics: [],
          subPlanHashes: [],
          outcome: {
            kind: "committed",
            requestId: expect.any(Number),
            generation: 0n,
            positions: { space: BigInt(Number.MAX_SAFE_INTEGER) },
            minted: [],
            result: {
              kind: "value",
              value: { kind: "bytes", value: expect.any(Uint8Array) },
            },
          },
        });
        const request = cold.traffic().outbound.subarray(offset);
        // FIN and RSV1 on a binary message prove compression on the wire.
        expect(cold.requests.at(-1)).toBe("save");
        expect(request[0]).toBe(0xc2);
        expect(request.length).toBeLessThan(source.length);
        expect(await fetchSource(owner, saved.planHash)).toEqual(found);
        expect(await fetchSource(other, saved.planHash)).toEqual(found);

        const editor = owner.getByLabel(entry);
        await editor.fill("// line one\nconst =");
        await owner.getByRole("button", { name: "Save" }).click();
        const invalid = await owner.evaluate(() => document.editorSave);
        expect(invalid.kind).toBe("rejected");
        if (invalid.kind !== "rejected") {
          throw new Error("Expected compiler diagnostics");
        }
        expect(invalid.diagnostics[0]).toMatchObject({
          file: entry,
          line: 2,
          column: 7,
          rule: "parse",
          severity: "error",
        });
        const { message } = invalid.diagnostics[0];
        expect(message.length).toBeGreaterThan(0);
        const feedback = owner.getByRole("status");
        await feedback.getByText(`${entry}:2:7 error — ${message}`, {
          exact: true,
        }).waitFor();
        const excerpt = feedback.locator("pre");
        expect(await excerpt.innerText()).toBe("const =");
        const mark = excerpt.locator("mark");
        expect(await mark.isVisible()).toBe(true);
        expect(await mark.innerText()).toBe("=");
        expect(await fetchSource(owner, saved.planHash)).toEqual(found);

        const fresh = await browser.newPage();
        const stored = await open(fresh, wire, 0, found.bundleHash);
        expect(stored.sizes).toEqual(cold.sizes);
        expect(await fetchSource(fresh, saved.planHash)).toEqual(found);
        expect(stored.requests).toEqual(["source"]);
        const reply = firstReply(stored.traffic());
        expect(reply[0]).toBe(0xc2);
        expect(reply.length).toBeLessThan(source.length);
        expect(reply[1]).toBe(126);
        expect(reply.length).toBe(4 + reply.readUInt16BE(2));
        console.log({
          baseline: cold.sizes,
          stored: stored.sizes,
          planHash,
          bundleHash: found.bundleHash,
          saveBytes: request.length,
          foundBytes: reply.length,
          diagnostic: invalid.diagnostics[0],
        });

        // Both readers can see the instance of the replacement plan even
        // when neither page has it mounted (LABEL-96).
        await Promise.all([
          other.evaluate(
            (id) => document.sourceHost.unmount(id),
            guest.sub.subId,
          ),
          fresh.evaluate(
            (id) => document.sourceHost.unmount(id),
            stored.sub.subId,
          ),
        ]);
        const beforeEdit = cold.requests.length;
        const [, edited] = await Promise.all([
          Promise.all([guest, stored].map(({ socket }) =>
            socket.waitForEvent(
              "framereceived",
              ({ payload }) =>
                typeof payload === "string" && JSON.parse(payload).reset,
            )
          )),
          savePattern(owner, edit, lock, {
            kind: "expectedRevision",
            // Saving source over the configured plan advanced its revision.
            revision: 2,
          }),
        ]);
        expect(cold.requests.slice(beforeEdit).filter((k) => k === "save"))
          .toEqual(["save"]);
        if (edited.kind === "recovered") {
          expect(cold.requests.slice(beforeEdit)).toContain("outcome");
        }
        if (
          edited.kind !== "accepted" &&
          !(edited.kind === "recovered" && "planHash" in edited)
        ) {
          throw new Error("Expected accepted edit");
        }
        editedHash = edited.planHash;
        expect(editedHash).not.toBe(planHash);
        const replacement = await fetchSource(
          fresh,
          editedHash,
          stored.sub.space,
        );
        expect(replacement.kind).toBe("found");
        expect(await fetchSource(other, editedHash, guest.sub.space)).toEqual(
          replacement,
        );
        expect([...guest.requests, ...stored.requests]).not.toContain(
          "subscribe",
        );
        expect([...guest.errors, ...cold.errors, ...stored.errors]).toEqual([]);
      });

      // Reopen the same database with the edited plan as the subscribed root.
      const next = await selectRoot(dir, fixture, edit);
      expect(next.planHash).toBe(editedHash);
      await visit(server, next.config, async (owner, wire) => {
        const cold = await open(owner, wire, 0, next.found.bundleHash);
        expect(await fetchSource(owner, editedHash)).toEqual({
          ...next.found,
          history: [
            { planHash, bundleHash: found.bundleHash, sameBundle: false },
            {
              planHash: editedHash,
              bundleHash: next.found.bundleHash,
              sameBundle: false,
            },
          ],
        });
        expect(cold.requests).toEqual(["source"]);
        expect(firstReply(cold.traffic())[0]).toBe(0xc2);
        expect(cold.errors).toEqual([]);
        console.log({ editedHash, bundleHash: next.found.bundleHash });
      });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
