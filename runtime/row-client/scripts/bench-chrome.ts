/** Observes actual page gestures, receipt delivery and the first frame with the expected DOM. */

import type { Browser, Page } from "playwright-core";

import {
  decodeClientMessage,
  decodeServerMessage,
  textHandler,
} from "../src/protocol/mod.ts";
import { transfers } from "./browser-transfers.ts";
import type { Demo } from "./bench-fixtures.ts";
import type { Samples } from "./bench-stats.ts";

declare global {
  interface Document {
    /** Browser-clock measurements for this navigation. */
    rowBench: {
      received: Promise<number>[];
      paint: Promise<number>;
      start: number;
    };
  }
}

/** Applies one-way delays to actual socket messages, which CDP leaves unthrottled. */
function transport(rtt: number) {
  document.rowBench ??= { received: [], paint: Promise.resolve(0), start: 0 };
  const { received } = document.rowBench;
  const now = () => performance.timeOrigin + performance.now();
  const schedule = (task: () => void) => {
    if (!rtt) return task();
    const scheduler = Reflect.get(globalThis, "scheduler");
    scheduler.postTask(task, { delay: rtt / 2 });
  };
  globalThis.WebSocket = class extends WebSocket {
    constructor(...args: ConstructorParameters<typeof WebSocket>) {
      super(...args);
      this.addEventListener("message", (event) => {
        if (!event.isTrusted) return;
        const delivered = Promise.withResolvers<number>();
        received.push(delivered.promise);
        if (!rtt) {
          delivered.resolve(now());
          return;
        }
        event.stopImmediatePropagation();
        schedule(() => {
          delivered.resolve(now());
          this.dispatchEvent(
            new MessageEvent("message", {
              data: event.data,
              origin: event.origin,
            }),
          );
        });
      });
    }
    override send(data: Parameters<WebSocket["send"]>[0]) {
      schedule(() => super.send(data));
    }
  };
}

/** Sets HTTP latency on the actual Chrome target. */
async function network(page: Page, rtt: number) {
  if (!rtt) return;
  const session = await page.context().newCDPSession(page);
  await session.send("Network.enable");
  await session.send("Network.emulateNetworkConditions", {
    offline: false,
    latency: rtt,
    downloadThroughput: -1,
    uploadThroughput: -1,
  });
}

/** Checks both unmodified and shaped empty WebSocket exchanges before recording a run. */
export async function calibrate(browser: Browser, port: number, rtt: number) {
  const server = Deno.serve(
    { hostname: "127.0.0.1", port, onListen() {} },
    (request) => {
      if (request.headers.get("upgrade") !== "websocket") {
        return new Response(
          "ready",
        );
      }
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onmessage = (e) => socket.send(e.data);
      return response;
    },
  );
  try {
    const page = await browser.newPage();
    try {
      await network(page, rtt);
      await page.goto("http://127.0.0.1:" + port);
      const echo = () =>
        page.evaluate(() =>
          new Promise<number>((resolve, reject) => {
            const socket = new WebSocket("ws://" + location.host);
            let start = 0;
            socket.onopen = () => {
              start = performance.now();
              socket.send("");
            };
            socket.onmessage = () => {
              socket.close();
              resolve(performance.now() - start);
            };
            socket.onerror = () => reject(new Error("Echo failed"));
          })
        );
      const nativeMs = await echo();
      const delay = rtt && nativeMs < rtt * 0.8 ? rtt : 0;
      await page.evaluate(transport, delay);
      const measuredMs = await echo();
      if (measuredMs < rtt * 0.95) {
        throw new Error("WebSocket RTT below configured latency");
      }
      return { rtt, delay, nativeMs, measuredMs };
    } finally {
      await page.close();
    }
  } finally {
    await server.shutdown();
  }
}

/** Network conditions observed by the browser on this machine. */
export type Network = Awaited<ReturnType<typeof calibrate>>;

/** Arms the observer before the gesture. Only the matching DOM can release it. */
function arm({ selector, expected, event, mark, firstHit }: {
  selector: string;
  expected?: string;
  event?: string;
  mark?: string;
  firstHit?: number;
}) {
  const now = () => performance.timeOrigin + performance.now();
  if (!document.rowBench) {
    document.rowBench = { received: [], paint: Promise.resolve(0), start: 0 };
  }
  const state = document.rowBench;
  state.start = event ? NaN : performance.timeOrigin;
  if (event) {
    document.addEventListener(event, () => {
      state.start = now();
    }, { capture: true, once: true });
  }
  state.paint = new Promise((resolve) => {
    const check = () => {
      const editor = document.querySelector("cf-code-editor")?.shadowRoot;
      const matches = selector === "textarea"
        ? editor?.querySelector("textarea")?.value === expected
        : Array.from(document.querySelectorAll(selector)).some((node) =>
          !expected || node.textContent?.includes(expected)
        );
      if (!matches) return;
      if (
        firstHit &&
        Number(document.querySelector("article > span")?.textContent) !==
          firstHit
      ) return;
      if (
        mark &&
        ![...editor?.querySelectorAll("mark") ?? []].some((node) =>
          node.textContent === mark
        )
      ) return;
      observer.disconnect();
      document.removeEventListener("input", check, true);
      requestAnimationFrame(() => resolve(now()));
    };
    const observer = new MutationObserver(check);
    const options = {
      childList: true,
      subtree: true,
      attributes: true,
      characterData: true,
    };
    observer.observe(document, options);
    const editor = document.querySelector("cf-code-editor")?.shadowRoot;
    if (editor) observer.observe(editor, options);
    document.addEventListener("input", check, true);
    check();
  });
}

/** Opens a new Chrome context with a private signer and a fresh resource cache. */
async function viewer(
  browser: Browser,
  demo: Demo,
  url: string,
  viewer: number,
  net: Network,
  fail: (error: unknown) => void,
) {
  const page = await browser.newPage();
  page.on("pageerror", fail);
  page.on("console", (msg) => {
    if (msg.type() === "error" || msg.text() === "Action refused") {
      fail(new Error(msg.text()));
    }
  });
  await network(page, net.rtt);
  await page.addInitScript(transport, net.delay);
  await page.addInitScript(({ url, value }) => {
    if (location.origin === url) sessionStorage.setItem("row-fixture", value);
  }, { url, value: await demo.credentials(viewer) });
  const ready: Record<string, Parameters<typeof arm>[0]> = {
    home: { selector: 'cf-tab[value="favorites"] button' },
    chat: { selector: "footer button:enabled", expected: "Send" },
    poll: { selector: "section button", expected: "Join poll" },
    note: { selector: "cf-code-editor[data-version]" },
    topics: { selector: "article:nth-of-type(50) button" },
  };
  await page.addInitScript(arm, ready[demo.name]);
  let sent = 0, incoming = 0;
  let handler: number;
  let receipt: ReturnType<typeof Promise.withResolvers<number>> | undefined;
  page.on("websocket", (socket) => {
    let index = 0, id: string | undefined;
    socket.on("socketerror", fail);
    socket.on("framesent", ({ payload }) => {
      if (typeof payload === "string") {
        return fail(new Error("Expected binary request"));
      }
      sent += payload.length;
      if (!receipt || id) return;
      const msg = decodeClientMessage(new Uint8Array(payload));
      if (msg.kind === "event" && msg.handler === handler) {
        id = msg.clientEventId;
      }
    });
    socket.on("framereceived", ({ payload }) => {
      if (typeof payload === "string") {
        return fail(new Error("Expected binary response"));
      }
      incoming += payload.length;
      const seq = index++;
      const msg = decodeServerMessage(new Uint8Array(payload));
      if (msg.kind === "refusal") fail(new Error(msg.reason));
      if (msg.kind !== "frame") return;
      for (const item of msg.outcomes) {
        if (item.kind !== "committed") fail(new Error(Deno.inspect(item)));
        if (id && id === item.clientEventId) {
          receipt?.resolve(seq);
          receipt = undefined;
          id = undefined;
        }
      }
    });
  });
  return {
    page,
    bytes: () => ({ sentBytes: sent, payloadBytes: sent + incoming }),
    async open(reload = false) {
      sent = incoming = 0;
      const response = reload
        ? await page.reload()
        : await page.goto(url + "/?viewer=" + viewer);
      if (!response?.ok()) throw new Error("Navigation failed");
      const ms = await page.evaluate(async () =>
        await document.rowBench.paint - performance.timeOrigin
      );
      const { resources, total } = await transfers(page);
      const size = (suffix: string) =>
        resources.filter((r) => r.name.endsWith(suffix)).reduce(
          (sum, r) => sum + r.transferSize,
          0,
        );
      const http = {
        wasmBytes: size(".wasm"),
        jsBytes: size(".js"),
        totalInitialBytes: total + sent + incoming,
      };
      if (
        demo.name === "topics" &&
        !(await page.locator("header").textContent())?.includes(
          demo.topicCount + " topics",
        )
      ) throw new Error("Unexpected board size");
      return { ms, sentBytes: sent, payloadBytes: sent + incoming, http };
    },
    async ack(key: string) {
      const expected: Record<string, number> = {
        send: demo.handlers["rows.tsx#submit"],
        vote: demo.handlers["entry#cast"],
        add: demo.handlers["entry#addOption"],
        edit: textHandler,
        comment: demo.handlers["entry#addComment"],
      };
      handler = expected[key];
      if (!Number.isInteger(handler)) {
        throw new Error("Missing handler for " + key);
      }
      const next = receipt = Promise.withResolvers<number>();
      const seq = await next.promise;
      return await page.evaluate((i) => {
        const delivery = document.rowBench.received[i];
        if (!delivery) throw new Error("Missing author receipt timestamp");
        return delivery;
      }, seq);
    },
  };
}

/** Records local and peer render opportunities separately from the correlated acknowledgment. */
export async function browserSample(
  browser: Browser,
  demo: Demo,
  url: string,
  net: Network,
  index: number,
) {
  const failed = Promise.withResolvers<never>();
  const deadline = AbortSignal.timeout(120000);
  const timeout = () =>
    failed.reject(new Error(demo.name + " did not reach " + stage));
  let stage = "navigation";
  deadline.addEventListener("abort", timeout);
  const samples: Samples = {};
  const prefix = demo.name + ".";
  const pages: Page[] = [];
  const open = async (i: number) => {
    const tab = await viewer(browser, demo, url, i, net, failed.reject);
    pages.push(tab.page);
    return tab;
  };
  async function exercise() {
    const alice = await open(0);
    const page = alice.page;
    samples[prefix + "cold"] = await alice.open();
    stage = "reload";
    samples[prefix + "reload"] = await alice.open(true);
    const shared = ["chat", "poll", "note"].includes(demo.name);
    const bob = shared ? await open(1) : undefined;
    if (bob) {
      stage = "peer navigation";
      await bob.open();
      if (
        await page.locator("select").inputValue() ===
          await bob.page.locator("select").inputValue()
      ) throw new Error("Same viewer");
    }
    const measure = async (
      key: string,
      target: Parameters<typeof arm>[0],
      act: () => Promise<unknown>,
      event = "click",
    ) => {
      stage = key;
      await page.evaluate(arm, { ...target, event });
      if (bob) await bob.page.evaluate(arm, target);
      const before = alice.bytes();
      const peerBefore = bob?.bytes();
      const ack = bob ? alice.ack(key) : undefined;
      await act();
      const [local, peer, confirmed] = await Promise.all([
        page.evaluate(async () => ({
          paint: await document.rowBench.paint,
          start: document.rowBench.start,
        })),
        bob?.page.evaluate(() => document.rowBench.paint),
        ack,
      ]);
      const after = alice.bytes();
      const record = (
        suffix: string,
        time: number,
        start = before,
        end = after,
      ) => {
        samples[prefix + key + suffix] = {
          ms: time - local.start,
          payloadBytes: end.payloadBytes - start.payloadBytes,
          sentBytes: end.sentBytes - start.sentBytes,
        };
      };
      record(bob ? ".local" : "", local.paint);
      if (!Number.isFinite(local.start)) {
        throw new Error("Missing gesture timestamp for " + key);
      }
      if (bob && peerBefore && peer !== undefined && confirmed !== undefined) {
        record(".ack", confirmed);
        record(".peer", peer, peerBefore, bob.bytes());
      }
    };
    const button = (name: string) =>
      page.getByRole("button", { name, exact: true });
    const token = "Bench " + String(index).padStart(4, "0");
    stage = "gesture setup";
    switch (demo.name) {
      case "home":
        await measure("switch", {
          selector: "cf-tab-panel h2",
          expected: "Favorites",
        }, () => page.locator('cf-tab[value="favorites"] button').click());
        break;
      case "chat": {
        await page.locator("footer cf-textarea textarea").fill(token);
        await measure(
          "send",
          { selector: "article", expected: token },
          () => button("Send").click(),
        );
        break;
      }
      case "poll": {
        await button("Join poll").click();
        const input = page.locator('cf-input[aria-label="Option title"] input');
        await input.fill(token);
        await measure(
          "add",
          { selector: "article h2", expected: token },
          () => input.press("Enter"),
          "keydown",
        );
        await measure(
          "vote",
          { selector: "ol li", expected: token + ": 1 green" },
          () =>
            page.locator("article").filter({ hasText: token }).getByText(
              "green",
              { exact: true },
            ).click(),
        );
        break;
      }
      case "note": {
        const editor = page.locator("cf-code-editor textarea");
        const body = await editor.inputValue();
        await editor.focus();

        await editor.evaluate((node) => {
          if (node instanceof HTMLTextAreaElement) {
            node.setSelectionRange(node.value.length, node.value.length);
          }
        });
        await measure(
          "edit",
          { selector: "textarea", expected: body + token },
          () => page.keyboard.insertText(token),
          "beforeinput",
        );
        stage = "anchor";
        await page.evaluate(arm, {
          selector: "aside strong",
          expected: "Comment on selection",
        });
        await editor.evaluate((node, start) => {
          if (node instanceof HTMLTextAreaElement) {
            node.setSelectionRange(start, node.value.length);
          }
        }, body.length);
        await page.evaluate(() => document.rowBench.paint);
        await page.locator('cf-textarea[aria-label="Comment"] textarea').fill(
          "Review " + token,
        );
        await measure("comment", {
          selector: "article",
          expected: "Review " + token,
          mark: token,
        }, () => button("Post comment").click());
        break;
      }
      case "topics": {
        const card = page.locator("article").first();
        const title = await card.locator("strong").textContent();
        if (!title) throw new Error("Missing first topic title");
        for (const key of ["switchCold", "switchWarm"]) {
          await measure(
            key,
            { selector: "article h2", expected: title },
            () => card.getByRole("button", { name: "Open" }).click(),
          );
          await page.evaluate(arm, {
            selector: "article:nth-of-type(50) button",
          });
          await button("← Topics").click();
          await page.evaluate(() => document.rowBench.paint);
        }
        const search = page.locator('cf-input[aria-label="Search"] input');
        await measure(
          "search",
          {
            selector: "p",
            expected: "Matches by relevance",
            firstHit: demo.matches[0],
          },
          () => search.fill(demo.term),
          "beforeinput",
        );
        const ids = (await page.locator("article > span").allTextContents())
          .map(Number);
        if (ids.join() !== demo.matches.join()) {
          throw new Error(
            "Unexpected search results. Expected " + demo.matches.join() +
              " got " + ids.join(),
          );
        }
        break;
      }
    }
  }
  try {
    await Promise.race([exercise(), failed.promise]);
    return samples;
  } finally {
    deadline.removeEventListener("abort", timeout);
    await Promise.all(pages.map((page) => page.close()));
  }
}
