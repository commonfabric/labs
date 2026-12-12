import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { prepareShell } from "../src/boot/assets.ts";
import { ceilings, checkBudget, firstTransport } from "../src/boot/mod.ts";
import {
  decodeClientMessage,
  encodeMessage,
  type SubscribeMessage,
} from "../src/protocol/mod.ts";
import { inventory } from "../scripts/check-ui-replaced-imports.ts";

describe("first screen", () => {
  it("decodes each session and the complete inline module as one gzip member", async () => {
    const wasm = new Uint8Array(100_000).fill(255);
    const worker = Uint8Array.of(1, 2);
    const js = new TextEncoder().encode('console.log("</script>")');
    const shell = prepareShell(wasm, worker, js, false);
    expect(shell.assets.size).toBe(0);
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
      const response = shell.response(screen, config);
      expect(response.headers.get("content-encoding")).toBe("gzip");
      expect(response.headers.get("cache-control")).toBe("private, no-store");
      const body = response.body!.pipeThrough(new DecompressionStream("gzip"));
      const data = JSON.stringify({
        session: screen.session,
        digest: screen.digest,
        ...config,
        wasm: wasm.toBase64(),
        worker: worker.toBase64(),
      }).replaceAll("<", "\\u003c");
      expect(await new Response(body).text()).toBe(
        html + '<script id="boot" type="application/json">' + data +
          '</script><script id="client" type="module">console.log("<\\/script>")</script>',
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
    const transport = firstTransport(request, Uint8Array.of(1), {
      listen(listener) {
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
      connected() {},
      receive(bytes) {
        received.push(bytes[0]);
      },
      fail(error) {
        throw error;
      },
    });
    expect(received).toEqual([]);
    expect(() => transport.send(Uint8Array.of(0))).toThrow();
    transport.send(request);
    expect(received).toEqual([1, 2]);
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
      decodedWasm: 1000000,
    };
    checkBudget(sample, true);
    for (const limit of ["js", "decodedJs", "wasm"] as const) {
      expect(() =>
        checkBudget({ ...sample, [limit]: sample[limit] + 1 }, limit === "wasm")
      ).toThrow();
    }
  });
  it("enforces the startup limit independently of strict WASM size", () => {
    const sample = { ...ceilings, decodedWasm: 1000000 };
    checkBudget(sample, false);
    for (const startMs of [0, NaN, Infinity, ceilings.startMs + 1]) {
      expect(() => checkBudget({ ...sample, startMs }, false)).toThrow(
        "WASM startup",
      );
    }
  });
  it("checks every migrated control for replaced package imports", async () => {
    await inventory();
  });
});
