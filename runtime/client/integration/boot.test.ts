import { fromFileUrl, join, relative } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { buildPage, prepareShell } from "../src/boot/assets.ts";
import { ceilings, checkBudget, firstTransport } from "../src/boot/mod.ts";
import {
  decodeClientMessage,
  encodeMessage,
  type SubscribeMessage,
} from "../src/protocol/mod.ts";
import { requireOldestWebKit } from "../src/boot/syntax.ts";
import { inventory } from "../scripts/check-ui-replaced-imports.ts";

describe("first screen", () => {
  it("serves raw cacheable resources and keeps cold assets outside session JSON", async () => {
    const wasm = new Uint8Array(100_000).fill(255);
    const worker = Uint8Array.of(1, 2);
    const js = new TextEncoder().encode('console.log("</script>")');
    const shell = prepareShell(wasm, worker, js, true);
    const [wasmUrl, workerUrl, scriptUrl] = shell.assets.keys();
    for (
      const [path, expected] of [[wasmUrl, wasm], [workerUrl, worker], [
        scriptUrl,
        js,
      ]] as const
    ) {
      const response = shell.assets.get(path)!(
        new Request("http://localhost" + path),
      );
      expect(response.headers.get("cache-control")).toContain("immutable");
      expect(
        await new Response(
          response.body!.pipeThrough(new DecompressionStream("gzip")),
        ).bytes(),
      ).toEqual(expected);
    }
    for (
      const html of [
        "<main>é</main>",
        "<main>" + "界".repeat(40000) + "</main>",
      ]
    ) {
      const generation = crypto.randomUUID();
      const screen = { html, session: crypto.randomUUID(), digest: "digest" };
      const config = {
        generation,
        live: "/live/" + generation,
        viewer: 0,
        viewers: ["</script>"],
      };
      const cold = prepareShell(wasm, worker, js, false);
      const page = await new Response(
        cold.response(screen, config).body!.pipeThrough(
          new DecompressionStream("gzip"),
        ),
      ).text();
      expect(cold.assets.size).toBe(0);
      expect(page).toContain(
        '</script><script id="core" type="application/wasm">' + wasm.toBase64(),
      );
      expect(page).toContain(
        '<script id="worker" type="text/plain">' +
          new TextDecoder().decode(worker),
      );
      expect(page).not.toContain('console.log("</script>")');
      const response = shell.response(screen, config);
      expect(response.headers.get("content-encoding")).toBe("gzip");
      expect(response.headers.get("cache-control")).toBe("private, no-store");
      const body = response.body!.pipeThrough(new DecompressionStream("gzip"));
      const data = JSON.stringify({
        session: screen.session,
        digest: screen.digest,
        ...config,
        wasmUrl,
        workerUrl,
      }).replaceAll("<", "\\u003c");
      expect(await new Response(body).text()).toBe(
        html + '<script id="boot" type="application/json">' + data +
          '</script><script id="client" type="module" src="' + scriptUrl +
          '"></script>',
      );
    }
  });

  it("T-CLIENT-20 drains early frames after HTTP and sends a running subscription without changes", () => {
    const subscription: SubscribeMessage = {
      kind: "subscribe",
      requestId: 1,
      subId: 1,
      space: "0100",
      instance: "0080",
      view: 1,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 1 },
      heldPlanHashes: [],
      includeChanges: true,
    };
    const request = encodeMessage(subscription);
    const received: number[] = [];
    const forwarded: unknown[] = [];
    const openings: (string | undefined)[] = [];
    let reset: () => void;
    const transport = firstTransport(request, Uint8Array.of(1), {
      listen(listener) {
        reset = () => {
          listener.connected(false);
          listener.connected(true, "positionReset");
        };
        listener.receive(Uint8Array.of(2));
        return () => {};
      },
      send(bytes) {
        forwarded.push(decodeClientMessage(bytes));
        return true;
      },
      close() {},
    });
    transport.listen({
      connected(value, reason) {
        if (value) openings.push(reason);
      },
      receive(bytes) {
        received.push(bytes[0]);
      },
      fail(error) {
        throw error;
      },
    });
    expect(received).toEqual([]);
    expect(() => transport.send(Uint8Array.of(0))).toThrow();
    const other = { ...subscription, view: subscription.view + 1 };
    expect(() => transport.send(encodeMessage(other))).toThrow("Unrelated");
    // The host states the page's time with its request.
    transport.send(encodeMessage({ ...subscription, sentAtMs: 1000 }));
    expect(received).toEqual([1, 2]);
    reset!();
    expect(openings).toEqual([undefined, "positionReset"]);
    const running = {
      ...subscription,
      requestId: 2,
      subId: 2,
      includeChanges: false,
    };
    transport.send(encodeMessage(running));
    expect(forwarded).toEqual([running]);
  });
  it("enforces both JS budgets and the strict WASM limit at the next byte", () => {
    const sample = {
      ...ceilings,
      decodedWasm: 1_000_000,
      decodedTotal: ceilings.decodedJs + 1_000_000,
    };
    checkBudget(sample, true);
    expect(() =>
      checkBudget({
        ...sample,
        js: sample.js + 1,
        wasm: sample.wasm - 1,
      }, false)
    ).toThrow("client script");
    expect(() =>
      checkBudget({
        ...sample,
        decodedJs: sample.decodedJs + 1,
        decodedTotal: sample.decodedTotal + 1,
      }, false)
    ).toThrow("client script");
    expect(() =>
      checkBudget({
        ...sample,
        js: sample.js - 1,
        wasm: sample.wasm + 1,
      }, true)
    ).toThrow("CORE-17");
  });
  it("enforces the startup limit independently of strict WASM size", () => {
    const sample = {
      ...ceilings,
      decodedWasm: 1_000_000,
      decodedTotal: ceilings.decodedJs + 1_000_000,
    };
    checkBudget(sample, false);
    for (const startMs of [0, NaN, Infinity, ceilings.startMs + 1]) {
      expect(() => checkBudget({ ...sample, startMs }, false)).toThrow(
        "WASM startup",
      );
    }
  });
  it("builds no program that the oldest supported WebKit cannot read", async () => {
    const dir = await Deno.makeTempDir();
    const client = fromFileUrl(new URL("..", import.meta.url));
    const build = async (source: string) => {
      const entry = join(dir, "page.ts");
      await Deno.writeTextFile(entry, source);
      return await buildPage(relative(client, entry), new Uint8Array());
    };
    const open = "declare const open: () => Disposable;\n";
    try {
      await build(open + "const page = open(); console.log(page);");
      await expect(build(open + "{ using page = open(); console.log(page); }"))
        .rejects.toThrow(/page\.ts has syntax that safari26\.0 lacks: using /);
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
  it("accepts what the oldest supported WebKit reads and names the rest", async () => {
    const refused = async (code: string) => {
      try {
        await requireOldestWebKit("main.js", code);
      } catch (error) {
        return (error as Error).message;
      }
    };
    expect(
      await refused(
        "export class A { static #n = 0; static { A.#n ??= 1; } at = this?.b; }",
      ),
    ).toBeUndefined();
    expect(await refused("await fetch('/x'); export {};")).toBeUndefined();
    expect(await refused("const a = 1;\nclass A { accessor b = a; }")).toBe(
      "main.js has syntax that safari26.0 lacks: accessor b = a;",
    );
    expect(await refused("import defer * as x from './x.js'; x.y();"))
      .toContain("Deferred imports");
  });
  it("checks every migrated control for replaced package imports", async () => {
    await inventory();
  });
});
