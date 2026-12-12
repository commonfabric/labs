/** Exercises the shipped boot entry with an authenticated native server release. */

import { expect } from "@std/expect";
import { prerenderWindow } from "../../ui/src/v2/test-utils/prerender.ts";
import type { Page } from "playwright-core";

import { build } from "../scripts/build-browser.ts";
import {
  buildShell,
  resolveFirst,
  shellResponses,
} from "../src/boot/assets.ts";
import { checkBudget, firstScreen, networkSample } from "../src/boot/mod.ts";
import {
  decodeServerMessage,
  encodeMessage,
  type SubscribeMessage,
} from "../src/protocol/mod.ts";
import { chrome, root, serve } from "./browser.ts";

/** Reads one release for a session authenticated by the native development signer. */
async function baseline(origin: string, viewer = 0) {
  const metadata = await (await fetch(origin + "/api/bootstrap")).json();
  const [instance] = metadata.instances;
  const sub: SubscribeMessage = {
    kind: "subscribe",
    requestId: 1,
    subId: 1,
    space: metadata.spaceId,
    instance: instance.instanceId,
    view: instance.rootViewId,
    parameters: new Uint8Array(),
    window: { cursor: new Uint8Array(), count: 65536 },
    heldPlanHashes: [],
    includeChanges: true,
  };
  const request = encodeMessage(sub);
  const headers = { Origin: origin };
  // Deno supplies origin headers through its extended socket constructor.
  const LocalSocket = WebSocket as typeof WebSocket & {
    new (
      url: string,
      options: { headers: HeadersInit; protocols: string[] },
    ): WebSocket;
  };
  const socket = new LocalSocket(origin.replace(/^http/, "ws") + "/ws", {
    headers,
    protocols: ["cf-row-v1"],
  });
  socket.binaryType = "arraybuffer";
  const next = () =>
    new Promise<MessageEvent>((resolve, reject) => {
      socket.onmessage = resolve;
      socket.onerror = reject;
      socket.onclose = () => reject(new Error("Subscription closed"));
    });
  try {
    const challenge = await next();
    const auth = await fetch(origin + "/auth/dev/" + viewer, {
      method: "POST",
      headers: { ...headers, "content-type": "application/json" },
      body: challenge.data,
    });
    if (!auth.ok) throw new Error("Development authentication failed");
    socket.send((await auth.json()).proof);
    socket.send(encodeMessage({ ...sub, includeChanges: false }));
    const frame = new Uint8Array((await next()).data);
    return { frame, request, socket };
  } catch (error) {
    socket.close();
    throw error;
  }
}

/** Bridges the session already authenticated for the HTTP response. */
function relay(upstream: WebSocket, authorized: (request: Request) => boolean) {
  const queued: ArrayBuffer[] = [];
  const committed = Promise.withResolvers<void>();
  let peer: WebSocket | undefined;
  upstream.onmessage = (event) => {
    const message = decodeServerMessage(new Uint8Array(event.data));
    if (
      message.kind === "frame" &&
      message.outcomes.some((outcome) => outcome.kind === "committed")
    ) committed.resolve();
    if (peer?.readyState === WebSocket.OPEN) peer.send(event.data);
    else if (queued.length < 256) queued.push(event.data);
    else upstream.close();
  };
  upstream.onclose = () => peer?.close();
  return {
    committed: committed.promise,
    connect(request: Request) {
      if (
        peer || !authorized(request) ||
        request.headers.get("origin") !== new URL(request.url).origin
      ) return new Response(null, { status: 403 });
      const { socket, response } = Deno.upgradeWebSocket(request);
      peer = socket;
      socket.binaryType = "arraybuffer";
      socket.onopen = () => {
        for (const bytes of queued.splice(0)) socket.send(bytes);
      };
      socket.onmessage = (event) => upstream.send(event.data);
      socket.onclose = () => upstream.close();
      return response;
    },
  };
}

const workloads = {
  "Lunch Poll": [
    "base/pattern-language/survey/lunch-poll/main.tsx",
    "lunch-poll",
    "Join poll",
  ],
  "Topics": ["base/pattern-language/survey/topics/ui.tsx", "topics", "Topics"],
  "Composer": ["runtime/row-client/integration/fixture.tsx", "", "Increment"],
};

/** Builds in a fresh directory with a new space, browser process and profile. */
export async function openScreen(
  workload: keyof typeof workloads,
  visit: (
    page: Page,
    origin: string,
    committed: Promise<void>,
  ) => Promise<void>,
  redaction = false,
) {
  const dir = await Deno.makeTempDir();
  const [path, bootstrap, text] = workloads[workload];
  try {
    const [cmd, ...args] = await build(
      new URL(path, root).pathname,
      dir,
      "127.0.0.1:0",
      bootstrap
        ? new URL("runtime/row-client/demo/" + bootstrap + ".json", root)
          .pathname
        : undefined,
    );
    const server = new Deno.Command(cmd, { args, stderr: "piped" }).spawn();
    const ready = Promise.withResolvers<string>();
    let log = "";
    const drain = server.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
      new WritableStream({
        write(chunk) {
          log += chunk;
          const match = log.match(/listening on (127\.0\.0\.1:\d+)\n/);
          if (match) ready.resolve("http://" + match[1]);
        },
        close() {
          ready.reject(new Error(log));
        },
      }),
    );
    try {
      const native = await ready.promise;
      const wasm = await Deno.readFile(
        dir + "/public/commonfabric_core_wasm.wasm",
      );
      const assets = await buildShell(wasm);
      const inline = workload === "Composer";
      const secret = crypto.randomUUID();
      for (const viewer of redaction ? [0, 1] : [0]) {
        const { request, frame, socket } = await baseline(native, viewer);
        const generation = crypto.randomUUID();
        const cookie = "session=" + crypto.randomUUID();
        const authorized = (req: Request) =>
          req.headers.get("cookie") === cookie;
        const live = relay(socket, authorized);
        const window = prerenderWindow();
        const screen = await firstScreen(
          window.document as unknown as Document,
          generation,
          request,
          await resolveFirst(frame, wasm),
        );
        await window.happyDOM.close();
        const respond = shellResponses(
          screen,
          generation,
          assets,
          inline,
          authorized,
          "/live",
        );
        await serve(
          (req) =>
            new URL(req.url).pathname === "/live"
              ? live.connect(req)
              : respond(req),
          (origin) =>
            chrome(async (page) => {
              expect((await page.request.get(origin)).status()).toBe(403);
              await page.context().addCookies([{
                name: "session",
                value: cookie.slice(8),
                url: origin,
                httpOnly: true,
                sameSite: "Strict",
              }]);
              const failed = Promise.withResolvers<never>();
              page.on("pageerror", failed.reject);
              const requests: string[] = [];
              page.on("request", (req) => requests.push(req.url()));
              await page.addInitScript(() => {
                let original: Element[] = [];
                const observer = new MutationObserver(() => {
                  original = Array.from(document.querySelectorAll("main *"));
                });
                observer.observe(document, { childList: true, subtree: true });
                document.addEventListener("row-mounted", () => {
                  observer.disconnect();
                  const main = document.querySelector("main")!;
                  if (
                    !original.length || original.some((node, i) =>
                      main.querySelectorAll("*")[i] !== node
                    )
                  ) throw new Error("Replaced server element");
                  new MutationObserver((records) => {
                    if (
                      records.some((record) =>
                        record.type === "childList" ||
                        record.type === "characterData"
                      )
                    ) {
                      document.body.dataset.changed = "true";
                    }
                  }).observe(main, {
                    childList: true,
                    characterData: true,
                    subtree: true,
                  });
                });
              });
              const response = await Promise.race([
                page.goto(origin),
                failed.promise,
              ]);
              await Promise.race([
                page.locator("body[data-ready]").waitFor({ state: "attached" }),
                failed.promise,
              ]);
              expect(await page.locator("main").textContent()).toContain(text);
              expect(await page.locator("body").getAttribute("data-changed"))
                .toBeNull();
              if (inline) expect(requests).toEqual([origin + "/"]);
              expect(
                await page.evaluate(() =>
                  (performance.getEntriesByName(
                    "row-first-tick",
                  )[0] as PerformanceMark).detail
                ),
              ).toBe(0);
              if (redaction && viewer === 0) {
                const editor = page.locator("cf-input input");
                await editor.fill(secret);
                await editor.press("Enter");
                await page.locator("p").getByText(secret, { exact: true })
                  .waitFor();
                await live.committed;
              } else {
                if (redaction) {
                  const html = await response!.text();
                  expect(html).not.toContain(secret);
                  const bytes = await page.evaluate(() =>
                    JSON.parse(document.getElementById("first")!.textContent!)
                      .state.first
                  );
                  const decoded = Uint8Array.fromBase64(bytes);
                  for (const encoding of ["utf-8", "utf-16le", "utf-16be"]) {
                    for (const offset of [0, 1]) {
                      expect(
                        new TextDecoder(encoding).decode(
                          decoded.subarray(offset),
                        ),
                      ).not.toContain(secret);
                    }
                  }
                  expect(await page.locator("p").textContent()).toBe("");
                }
                await visit(page, origin, live.committed);
              }
            }),
        );
        socket.close();
      }
    } finally {
      stop(server);
      await Promise.all([server.status, drain]);
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** Measures the same executable assets as inline boot, served at their cache URLs. */
export async function measure(
  workload: "Lunch Poll" | "Topics",
  strictWasm: boolean,
) {
  await openScreen(workload, async (page) => {
    const sample = await page.evaluate(networkSample);
    console.log(workload, JSON.stringify(sample));
    checkBudget(sample, strictWasm);
  });
}

if (import.meta.main) {
  const failures: unknown[] = [];
  for (const workload of ["Lunch Poll", "Topics"] as const) {
    try {
      await measure(workload, Deno.args.includes("--strict-wasm"));
    } catch (error) {
      failures.push(error);
    }
  }
  if (failures.length) {
    throw new AggregateError(failures, "Cold browser checks failed");
  }
}

/** A failed startup can close the server before teardown. */
function stop(server: Deno.ChildProcess) {
  try {
    server.kill();
  } catch (e) {
    if (!(e instanceof Deno.errors.NotFound)) throw e;
  }
}
