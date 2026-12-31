/** Observes actual page gestures, receipt delivery and the first frame with the expected DOM. */

import type { Browser, Page } from "playwright-core";

import { minOf } from "@commonfabric/collections/math";
import { didFromDigest } from "@commonfabric/identity/peer";

import { bindFixture } from "../integration/browser.ts";
import { encodeAddressComponent } from "../src/address/mod.ts";
import { decodeSigned } from "../src/trusted/interaction.ts";
import { decodeServerMessage, textHandler } from "../src/protocol/mod.ts";
import { transfers } from "./browser-transfers.ts";
import { discussion, mentionTarget, switches } from "./bench-discussion.ts";
import type { Demo } from "./bench-fixtures.ts";
import { quiet } from "./bench-quiet.ts";
import { burst, tally } from "./bench-stress.ts";
import type { Samples } from "./bench-stats.ts";
import { saveSample } from "./bench-topics-save.ts";

declare global {
  interface Document {
    /** Browser-clock measurements for this navigation. */
    rowBench: {
      received: Promise<number>[];
      paint: Promise<number>;
      start: number;
      cancel?: () => void;
    };
  }
}

/**
 * Applies one-way delays and the download rate to actual socket messages. The
 * messages share one link, so each waits for the bytes ahead of it. A zero
 * leaves that condition out.
 */
export function transport({ rtt, mbps }: { rtt: number; mbps: number }) {
  document.rowBench ??= { received: [], paint: Promise.resolve(0), start: 0 };
  const { received } = document.rowBench;
  const now = () => performance.timeOrigin + performance.now();
  const schedule = (task: () => void, transfer = 0) => {
    if (!rtt && !transfer) return task();
    const scheduler = Reflect.get(globalThis, "scheduler");
    scheduler.postTask(task, { delay: Math.ceil(rtt / 2 + transfer) });
  };
  let idleAt = 0;
  /** Returns the time until the link has carried this message. */
  const carry = (data: ArrayBuffer | Blob | string) => {
    if (!mbps) return 0;
    const bytes = typeof data === "string"
      ? new TextEncoder().encode(data).length
      : data instanceof Blob
      ? data.size
      : data.byteLength;
    const start = performance.now();
    idleAt = Math.max(idleAt, start) + bytes * 8 / (mbps * 1000);
    return idleAt - start;
  };
  globalThis.WebSocket = class extends WebSocket {
    /** Deliveries in order of arrival, since timers round their delays. */
    readonly #waiting: (() => void)[] = [];

    constructor(...args: ConstructorParameters<typeof WebSocket>) {
      super(...args);
      this.addEventListener("message", (event) => {
        if (!event.isTrusted) return;
        const delivered = Promise.withResolvers<number>();
        received.push(delivered.promise);
        if (!rtt && !mbps) {
          delivered.resolve(now());
          return;
        }
        event.stopImmediatePropagation();
        this.#waiting.push(() => {
          delivered.resolve(now());
          this.dispatchEvent(
            new MessageEvent("message", {
              data: event.data,
              origin: event.origin,
            }),
          );
        });
        schedule(() => this.#waiting.shift()!(), carry(event.data));
      });
    }
    override send(data: Parameters<WebSocket["send"]>[0]) {
      schedule(() => super.send(data));
    }
  };
}

/**
 * Sets HTTP latency on the actual Chrome target. With `mbps`, Chrome also limits
 * the download rate of files, which share one link. It does not limit sockets,
 * which `transport()` does.
 */
export async function network(page: Page, rtt: number, mbps = 0) {
  if (!rtt && !mbps) return;
  const session = await page.context().newCDPSession(page);
  await session.send("Network.enable");
  if (mbps) {
    await session.send("Network.emulateNetworkConditionsByRule", {
      offline: false,
      matchedNetworkConditions: [{
        urlPattern: "http://*:*/*",
        latency: rtt,
        downloadThroughput: mbps * 1e6 / 8,
        uploadThroughput: -1,
      }],
    });
    return;
  }
  await session.send("Network.emulateNetworkConditions", {
    offline: false,
    latency: rtt,
    downloadThroughput: -1,
    uploadThroughput: -1,
  });
}

/**
 * Checks unmodified and shaped WebSocket exchanges before recording a run. An
 * empty message measures latency and a large one the download rate.
 * Port 0 takes any free port. With `files`, the download rate of a file is
 * checked too.
 */
export async function calibrate(
  browser: Browser,
  port: number,
  rtt: number,
  mbps = 0,
  files = false,
) {
  const size = 1_000_000, expectedMs = mbps && size * 8 / (mbps * 1000);
  const checkRate = (what: string, ms: number) => {
    if (ms < expectedMs * 0.95 || ms > expectedMs * 1.25) {
      throw new Error(
        `${what} took ${ms} ms for a transfer of ${expectedMs} ms`,
      );
    }
  };
  const server = Deno.serve(
    { hostname: "127.0.0.1", port, onListen() {} },
    (request) => {
      if (request.headers.get("upgrade") !== "websocket") {
        return new URL(request.url).pathname === "/file"
          ? new Response(new Uint8Array(size), {
            headers: { "cache-control": "no-store" },
          })
          : new Response("ready");
      }
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onmessage = (e) => socket.send(e.data);
      return response;
    },
  );
  try {
    const page = await browser.newPage();
    try {
      await network(page, rtt, files ? mbps : 0);
      await page.goto("http://127.0.0.1:" + server.addr.port);
      const echo = (bytes = 0) =>
        page.evaluate((bytes) =>
          new Promise<number>((resolve, reject) => {
            const socket = new WebSocket("ws://" + location.host);
            let start = 0;
            socket.onopen = () => {
              start = performance.now();
              socket.send(new Uint8Array(bytes));
            };
            socket.onmessage = () => {
              socket.close();
              resolve(performance.now() - start);
            };
            socket.onerror = () => reject(new Error("Echo failed"));
          }), bytes);
      // One slow exchange must not pass for latency that Chrome adds.
      const fastest = async (bytes = 0) => {
        const times = [];
        for (let i = 0; i < 5; i++) times.push(await echo(bytes));
        return minOf(times);
      };
      const nativeMs = await fastest();
      const delay = rtt && nativeMs < rtt * 0.8 ? rtt : 0;
      await page.evaluate(transport, { rtt: delay, mbps });
      const measuredMs = await fastest();
      if (measuredMs < rtt * 0.95) {
        throw new Error("WebSocket RTT below configured latency");
      }
      const transferMs = mbps && await fastest(size) - measuredMs;
      checkRate("WebSocket", transferMs);
      if (files) {
        const fileMs = await page.evaluate(async () => {
          const start = performance.now();
          await (await fetch("/file")).arrayBuffer();
          return performance.now() - start;
        });
        checkRate("File", fileMs - rtt);
      }
      return { rtt, mbps, delay, nativeMs, measuredMs, transferMs };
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
export function arm(
  {
    selector,
    expected,
    label,
    event,
    mark,
    listing,
    article,
    exact,
    every,
    count,
    total,
  }: {
    selector: string;
    expected?: string;
    label?: string;
    event?: string;
    mark?: string;
    listing?: number[];
    article?: ReturnType<typeof discussion>;
    exact?: string[];
    /** Texts that must all be shown, each by any matching element. */
    every?: string[];
    count?: number;
    total?: number;
  },
) {
  const now = () => performance.timeOrigin + performance.now();
  if (!document.rowBench) {
    document.rowBench = { received: [], paint: Promise.resolve(0), start: 0 };
  }
  const state = document.rowBench;
  state.cancel?.();
  state.start = event ? NaN : performance.timeOrigin;
  if (event) {
    document.addEventListener(event, () => {
      state.start = now();
    }, { capture: true, once: true });
  }
  state.paint = new Promise((resolve) => {
    const content = (node: Element) => {
      if (node.localName === "cf-markdown" && node.shadowRoot) {
        observer.observe(node.shadowRoot, options);
        return node.shadowRoot.querySelector("[part=content]")?.textContent ??
          "";
      }
      const parts = [node.textContent ?? ""];
      for (const md of node.querySelectorAll("cf-markdown")) {
        if (md.shadowRoot) {
          observer.observe(md.shadowRoot, options);
          parts.push(
            md.shadowRoot.querySelector("[part=content]")?.textContent ?? "",
          );
        }
      }
      return parts.join("\n");
    };
    const visibleDiscussion = () => {
      if (!article) return true;
      const heading = document.querySelector("article h2");
      const body = document.querySelector("article div > p");
      const replies = document.querySelectorAll("article ol li p");
      if (
        heading?.textContent !== article.heading ||
        body?.textContent !== article.body ||
        replies.length !== article.count ||
        replies[replies.length - 1]?.textContent?.trim() !== article.last
      ) return false;

      // A matching article may still be clipped inside its scroll container.
      const text = article.body.trim() ? body : heading;
      const range = document.createRange();
      range.selectNodeContents(text);
      return Array.from(range.getClientRects()).some((rect) =>
        rect.width > 0 && rect.height > 0 &&
        text.contains(document.elementFromPoint(
          rect.left + rect.width / 2,
          rect.top + rect.height / 2,
        ))
      );
    };
    // Words can have the same top results as Activity. Its list must replace
    // the activity buttons before a search counts.
    const previous = event && listing ? document.querySelector(selector) : null;
    let scheduled = false;
    const check = () => {
      if (
        scheduled || previous?.isConnected ||
        (event && !Number.isFinite(state.start))
      ) return;
      const editor = document.querySelector("cf-code-editor")?.shadowRoot;
      const matches = selector === "textarea"
        ? editor?.querySelector("textarea")?.value === expected
        : Array.from(document.querySelectorAll(selector)).some((node) =>
          label !== undefined
            ? node.textContent === label
            : !expected || content(node)?.includes(expected)
        );
      if (!matches) return;
      if (
        total !== undefined &&
        document.querySelector("header strong")?.textContent !==
          total + " filed"
      ) return;
      if (listing) {
        const ids = Array.from(
          document.querySelectorAll("aside li button"),
          (node) => Number(node.textContent?.trim().match(/^#(\d+) /)?.[1]),
        );
        if (ids.join() !== listing.join()) return;
      }
      if (
        count !== undefined &&
        document.querySelectorAll("article").length !== count
      ) return;
      if (exact) {
        const values = Array.from(
          document.querySelectorAll(selector),
          (node) => content(node)?.trim(),
        );
        if (
          values.length !== exact.length ||
          exact.some((value) => !values.includes(value))
        ) return;
      }
      if (every) {
        const values = Array.from(
          document.querySelectorAll(selector),
          (node) => content(node) ?? "",
        );
        if (!every.every((text) => values.some((v) => v.includes(text)))) {
          return;
        }
      }
      if (
        mark &&
        ![...editor?.querySelectorAll("mark") ?? []].some((node) =>
          node.textContent === mark
        )
      ) return;
      scheduled = true;
      requestAnimationFrame(() => {
        scheduled = false;
        if (state.cancel !== cancel || !visibleDiscussion()) return;
        cancel();
        resolve(now());
      });
    };
    const observer = new MutationObserver(check);
    const options = {
      childList: true,
      subtree: true,
      attributes: true,
      characterData: true,
    };
    const cancel = () => {
      observer.disconnect();
      document.removeEventListener("input", check, true);
      state.cancel = undefined;
    };
    state.cancel = cancel;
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
  await page.addInitScript(transport, { rtt: net.delay, mbps: net.mbps });
  await bindFixture(page, url, await demo.credentials(viewer));
  const ready: Record<string, Parameters<typeof arm>[0]> = {
    home: { selector: 'cf-tab[value="favorites"] button' },
    chat: { selector: "footer button:enabled", expected: "Send" },
    poll: { selector: "section button", expected: "Join poll" },
    note: { selector: "cf-code-editor[data-version]" },
    topics: {
      selector: "aside li:nth-of-type(50) button",
      total: demo.topicCount,
    },
  };
  const scenario = demo.scenario;
  if (
    scenario.kind === "readScale" ||
    (demo.name === "poll" && scenario.kind === "burst")
  ) {
    ready.poll = {
      selector: "ol li",
      exact: scenario.kind === "readScale"
        ? tally(14, scenario.votes)
        : tally(scenario.rounds, 0),
    };
  }
  if (demo.name === "chat" && scenario.kind === "scale") {
    ready.chat = { ...ready.chat, count: Math.min(50, scenario.size) };
  }
  await page.addInitScript(arm, ready[demo.name]);
  let sent = 0, incoming = 0, last = 0;
  let handler: number | undefined;
  let receipt:
    | ReturnType<typeof Promise.withResolvers<number>>
    | undefined;
  page.on("websocket", (socket) => {
    let index = 0, id: string | undefined;
    socket.on("socketerror", fail);
    socket.on("framesent", ({ payload }) => {
      if (typeof payload === "string") {
        return fail(new Error("Expected binary request"));
      }
      sent += payload.length;
      last = performance.now();
      if (!receipt || id || payload[5] !== 41) return;
      const msg = decodeSigned(new Uint8Array(payload));
      if (msg.kind === "event" && msg.target.handler === handler) {
        id = msg.clientEventId.toHex();
      }
    });
    socket.on("framereceived", ({ payload }) => {
      if (typeof payload === "string") {
        return fail(new Error("Expected binary response"));
      }
      incoming += payload.length;
      last = performance.now();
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
    quiet: () => quiet(() => last),
    async open(reload = false) {
      sent = incoming = 0;
      const response = reload
        ? await page.reload()
        : await page.goto(url + "/?viewer=" + viewer);
      if (!response?.ok()) throw new Error("Navigation failed");
      const ms = await page.evaluate(async () =>
        await document.rowBench.paint - performance.timeOrigin
      );
      await quiet(() => last);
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
      if (demo.name === "poll" && scenario.kind === "burst") {
        const roster = await page.locator("ul li").allTextContents();
        if (roster.length !== scenario.users) {
          throw new Error("Unexpected voter count");
        }
        for (let index = 0; index < demo.signers.keys.length; index++) {
          const name = "Voter " + (index + 1);
          if (!roster.includes(name)) {
            throw new Error("Missing " + name);
          }
        }
      }
      if (demo.name === "chat" && scenario.kind === "scale") {
        if (
          scenario.size === 10000 &&
          (await page.locator("nav small").first().textContent())?.trim() !==
            "10000 messages"
        ) {
          throw new Error("Missing room history");
        }
        const window = await page.locator("article cf-markdown p")
          .allTextContents();
        const count = Math.min(50, scenario.size);
        if (
          window.length !== count ||
          window.some((body, i) =>
            body.trim() !== "Message " + (scenario.size - count + i + 1)
          )
        ) {
          throw new Error(
            "Unexpected room window at " + demo.key + " " + window.slice(-3),
          );
        }
      }
      return { ms, sentBytes: sent, payloadBytes: sent + incoming, http };
    },
    async ack(key: string) {
      const expected: Record<string, number | undefined> = {
        send: demo.chat?.send.verb,
        vote: demo.handlers["entry#cast"],
        add: demo
          .handlers[
            demo.name === "topics" ? "board.ts#file" : "entry#addOption"
          ],
        reference: demo.handlers["board.ts#citeTopic"],
        edit: textHandler,
        comment: demo
          .handlers[
            demo.name === "topics" ? "board.ts#comment" : "entry#addComment"
          ],
        react: demo.handlers["fabrichat/rows.tsx#react"],
      };
      expected.commentNext = expected.comment;
      expected.commentThird = expected.comment;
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
    failed.reject(new Error(demo.key + " did not reach " + stage));
  let stage = "navigation";
  deadline.addEventListener("abort", timeout);
  const samples: Samples = {};
  const prefix = demo.key + ".";
  const pages: Page[] = [];
  const tabs: Awaited<ReturnType<typeof viewer>>[] = [];
  const open = async (i: number) => {
    const tab = await viewer(browser, demo, url, i, net, failed.reject);
    pages.push(tab.page);
    tabs.push(tab);
    return tab;
  };
  async function exercise() {
    const scenario = demo.scenario;
    const author = scenario.kind === "readScale"
      ? demo.signers.keys.length - 1
      : 0;
    const alice = await open(author);
    const page = alice.page;
    samples[prefix + "cold"] = await alice.open();
    stage = "reload";
    samples[prefix + "reload"] = await alice.open(true);
    const shared = ["chat", "poll", "note"].includes(demo.name);
    let bob = shared ? await open(author ? 0 : 1) : undefined;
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
      const peerTab = key !== "thread" && (demo.name !== "topics" || [
          "comment",
          "commentNext",
          "commentThird",
          "add",
          "reference",
        ].includes(key))
        ? bob
        : undefined;
      await page.evaluate(arm, { ...target, event });
      if (peerTab) await peerTab.page.evaluate(arm, target);
      const before = alice.bytes();
      const peerBefore = peerTab?.bytes();
      const ack = peerTab ? alice.ack(key) : undefined;
      await act();
      const confirmed = await ack;
      const [local, peer] = await Promise.all([
        page.evaluate(async () => ({
          paint: await document.rowBench.paint,
          start: document.rowBench.start,
        })),
        peerTab?.page.evaluate(() => document.rowBench.paint),
      ]);
      await Promise.all([alice.quiet(), peerTab?.quiet()]);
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
      record(peerTab ? ".local" : "", local.paint);
      if (!Number.isFinite(local.start)) {
        throw new Error("Missing gesture timestamp for " + key);
      }
      if (
        peerTab && peerBefore && peer !== undefined && confirmed !== undefined
      ) {
        record(".ack", confirmed);
        record(".peer", peer, peerBefore, peerTab.bytes());
      }
    };
    const button = (name: string) =>
      page.getByRole("button", { name, exact: true });
    const token = "Bench " + String(index).padStart(4, "0");
    stage = "gesture setup";
    if (scenario.kind === "burst" && bob) {
      const peer = bob;
      const poll = demo.name === "poll";
      stage = "observer convergence";
      const observed = await burst(demo, url, async (expected) => {
        const watch = async (selector: string, exact: string[]) => {
          await peer.page.evaluate(arm, { selector, exact });
        };
        const joined = Array.from(
          { length: scenario.users },
          (_, i) => "Joined " + i,
        );
        if (!poll) {
          await watch("article cf-markdown", joined);
          await peer.page.evaluate(() => document.rowBench.paint);
        }
        const before = peer.bytes();
        await watch(
          poll ? "ol li" : "article cf-markdown",
          poll ? expected : [...joined, ...expected],
        );
        return async () => {
          const ms = await peer.page.evaluate(() => document.rowBench.paint);
          const after = peer.bytes();
          return {
            ms,
            sentBytes: after.sentBytes - before.sentBytes,
            payloadBytes: after.payloadBytes - before.payloadBytes,
          };
        };
      });
      samples[prefix + "peer"] = observed[prefix + "peer"];
      return;
    }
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
        if (scenario.kind === "core") {
          await measure("react", {
            selector: "section button",
            expected: "👍 1",
          }, () => button("👍 0").first().click());
          await measure("thread", {
            selector: "aside article",
            expected: "Sunday at noon.",
          }, () => button("1 reply").click());
        }
        break;
      }
      case "poll": {
        if (scenario.kind === "readScale") {
          await measure(
            "vote",
            { selector: "ol li", exact: tally(14, scenario.votes, true) },
            () =>
              page.locator("article").first().getByText("green", {
                exact: true,
              }).click(),
          );
          break;
        }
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
        const sidebar = "aside li button";
        const link = (tab: Page, selector: string, number: number) =>
          tab.locator(selector).filter({
            hasText: new RegExp("^#" + number + " "),
          });
        const [first, second] = switches(
          demo.topics,
          (await page.locator(sidebar).allTextContents()).map((label) =>
            Number(label.trim().match(/^#(\d+) /)?.[1])
          ),
        );
        const read = (topic: typeof first) => ({
          selector: "article h2",
          expected: "#" + topic.numericId + " ",
          article: discussion(topic),
        });
        for (
          const [key, topic] of [
            ["switchCold", first],
            ["switchNext", second],
            ["switchWarm", first],
          ] as const
        ) {
          await measure(
            key,
            read(topic),
            () => link(page, sidebar, topic.numericId).click(),
          );
        }

        const go = async (
          tab: Page,
          target: Parameters<typeof arm>[0],
          act: () => Promise<unknown>,
        ) => {
          await tab.evaluate(arm, target);
          await act();
          await tab.evaluate(() => document.rowBench.paint);
          // Leaves nothing of this step for the count of the next one.
          await Promise.all(tabs.map((tab) => tab.quiet()));
        };
        const mode = (tab: Page, name: string) =>
          go(
            tab,
            { selector: 'header button[aria-pressed="true"]', expected: name },
            () => tab.getByRole("button", { name, exact: true }).click(),
          );
        const input = (tab: Page, name: string) =>
          tab.locator('cf-input[aria-label="' + name + '"] input');
        stage = "search setup";
        await mode(page, "Words");
        await measure(
          "search",
          { selector: sidebar, listing: demo.matches },
          () => input(page, "Search").fill(demo.term),
          "beforeinput",
        );
        await mode(page, "Activity");

        // The first opening includes the server's first read of the board. By
        // now the server holds it, as a long-running server does.
        stage = "second viewer navigation";
        bob = await open(1);
        samples[prefix + "openWarm"] = await bob.open();
        stage = "comment setup";
        const peer = bob.page;
        const from = first.numericId;
        await go(peer, read(first), () => link(peer, sidebar, from).click());
        const comment = "Next comment " + token;
        // The first save after a server starts also prepares the board for
        // writing. The next one is what a save costs on a running server.
        for (
          const [key, text] of [
            ["comment", "Comment " + token],
            ["commentNext", comment],
          ]
        ) {
          stage = key + " setup";
          await input(page, "Comment").fill(text);
          await measure(key, {
            selector: "article ol li:last-child p",
            expected: text,
          }, () => button("Post Comment").click());
        }

        // Each person's page has its own copy of the board on the server. The
        // first save after the third person arrives is left out, too.
        stage = "third viewer navigation";
        const third = await open(2);
        await third.open();
        await go(
          third.page,
          { selector: "article ol li:last-child p", expected: comment },
          () => link(third.page, sidebar, from).click(),
        );
        const last = "Last comment " + token;
        for (const text of ["Third comment " + token, last]) {
          stage = "commentThird setup";
          await input(page, "Comment").fill(text);
          await measure("commentThird", {
            selector: "article ol li:last-child p",
            expected: text,
          }, () => button("Post Comment").click());
        }
        await third.page.close();
        pages.splice(pages.indexOf(third.page), 1);

        stage = "mention setup";
        const { target, term, matches } = mentionTarget(demo.topics, first);
        const to = target.numericId;
        const picker = page.locator("article").getByText("Mention a topic", {
          exact: true,
        });
        await picker.click();
        await measure(
          "reference",
          { selector: "article > button", label: "Unmention #" + to },
          () =>
            page.getByRole("button", {
              name: new RegExp("^Mention #" + to + " "),
            }).click(),
        );
        await picker.click();
        stage = "checking backlinks";
        const incoming = "article ul li button";
        await Promise.all([page, peer].map(async (tab) => {
          await mode(tab, "Words");
          await go(
            tab,
            { selector: sidebar, listing: matches },
            () => input(tab, "Search").fill(term),
          );
          await go(
            tab,
            { selector: incoming, expected: "#" + from + " " },
            () => link(tab, sidebar, to).click(),
          );
        }));
        await measure(
          "backlink",
          { selector: "article ol li:last-child p", expected: last },
          () => link(page, incoming, from).click(),
        );
        await Promise.all([page, peer].map((tab) => mode(tab, "Activity")));
        stage = "filing setup";
        const heading = "ChromeTopic" + index;
        await page.getByText("New Topic", { exact: true }).click();
        await input(page, "Title").fill(heading);
        await input(page, "Body").fill("Body " + token);
        const total = demo.topicCount + 1;
        await measure("add", {
          selector: sidebar,
          expected: "#" + total + " " + heading,
          total,
        }, () => button("File Topic").click());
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

/** The server unloads a board that nobody has used for 30 seconds. */
const UNUSED_MS = 33_000;

/**
 * Opens the Topics board in the web shell, as a person who has signed in on this
 * device. The first opening also fetches the pattern's code and starts the
 * server's work on the space. The second one finds both ready. The third one
 * comes after nobody has used the board for `UNUSED_MS`. Before that wait, the
 * person saves two comments, and then a program without a page saves some. The
 * first save after a server starts also prepares the board for writing, so only
 * the person's second one is timed. The person then opens the largest topic in
 * the list.
 */
export async function shellSample(
  browser: Browser,
  demo: Demo,
  url: string,
  net: Network,
): Promise<Samples> {
  const failed = Promise.withResolvers<never>();
  const page = await browser.newPage();
  page.on("pageerror", failed.reject);
  page.on("console", (msg) => {
    if (msg.type() === "error") console.error("Web shell:", msg.text());
  });
  let sent = 0, incoming = 0, last = 0;
  let stage = "the page after sign-in";
  page.on("websocket", (socket) => {
    socket.on("framesent", ({ payload }) => {
      sent += payload.length;
      last = performance.now();
    });
    socket.on("framereceived", ({ payload }) => {
      incoming += payload.length;
      last = performance.now();
    });
  });
  const visit = async () => {
    await network(page, net.rtt);
    await page.addInitScript(transport, { rtt: net.delay, mbps: net.mbps });
    await page.goto(url);
    const file = page.getByLabel("Identity key file");
    await file.setInputFiles(demo.keyFile);
    await file.waitFor({ state: "detached" });
    // The page stores the device's identity before it draws the navigation.
    await page.locator(".row-shell > nav").waitFor();
    stage = "the board";
    await page.addInitScript(arm, {
      selector: "aside li:nth-of-type(50) button",
      total: demo.topicCount,
    });
    const { hostname, port } = new URL(url);
    const board = encodeAddressComponent({
      authority: { host: hostname, port: Number(port) },
      space: didFromDigest(Uint8Array.fromHex(demo.space)),
      entity: { kind: "root" },
      tokens: [],
    });
    const open = async () => {
      await page.goto("about:blank");
      sent = incoming = 0;
      await page.goto(url + "/" + board);
      const ms = await page.evaluate(async () =>
        await document.rowBench.paint - performance.timeOrigin
      );
      await quiet(() => last);
      return { ms, sentBytes: sent, payloadBytes: sent + incoming };
    };
    const samples: Samples = {
      [demo.key + ".shellFirst"]: await open(),
      [demo.key + ".shellOpen"]: await open(),
    };
    stage = "a topic";
    const list = page.locator("aside li button");
    const numbers = (await list.allTextContents()).map((label) =>
      Number(label.trim().match(/^#(\d+) /)?.[1])
    );
    const [largest] = switches(demo.topics, numbers);
    const link = (number: number) =>
      list.filter({ hasText: new RegExp("^#" + number + " ") });
    const other = numbers.find((number) => number !== largest.numericId)!;
    await page.evaluate(arm, {
      selector: "article h2",
      expected: "#" + other + " ",
    });
    await link(other).click();
    await page.evaluate(() => document.rowBench.paint);
    await quiet(() => last);
    const act = async (
      target: Parameters<typeof arm>[0],
      step: () => Promise<void>,
    ) => {
      await page.evaluate(arm, { ...target, event: "click" });
      const before = { sent, incoming };
      await step();
      const ms = await page.evaluate(async () =>
        await document.rowBench.paint - document.rowBench.start
      );
      await quiet(() => last);
      const sentBytes = sent - before.sent;
      return {
        ms,
        sentBytes,
        payloadBytes: sentBytes + incoming - before.incoming,
      };
    };
    for (const text of ["First web comment", "Next web comment"]) {
      stage = text;
      await page.locator('cf-input[aria-label="Comment"] input').fill(text);
      samples[demo.key + ".shellSave"] = await act(
        { selector: "article ol li:last-child p", expected: text },
        () =>
          page.getByRole("button", { name: "Post Comment", exact: true })
            .click(),
      );
    }
    stage = "the largest topic";
    samples[demo.key + ".shellSwitch"] = await act(
      {
        selector: "article h2",
        expected: "#" + largest.numericId + " ",
        article: discussion(largest),
      },
      () => link(largest.numericId).click(),
    );
    await page.goto("about:blank");
    stage = "saves without a page";
    Object.assign(samples, await saveSample(demo, url));
    stage = "the board after a quiet time";
    await new Promise((resolve) => setTimeout(resolve, UNUSED_MS));
    samples[demo.key + ".shellQuiet"] = await open();
    return samples;
  };
  const deadline = setTimeout(
    () =>
      failed.reject(
        new Error(`${demo.key}: the web shell did not reach ${stage}`),
      ),
    120_000 + UNUSED_MS,
  );
  try {
    return await Promise.race([visit(), failed.promise]);
  } catch (error) {
    // The error of a wait does not say what the page showed instead.
    const body = page.locator("body");
    console.error(await body.ariaSnapshot({ timeout: 1000 }).catch(String));
    throw error;
  } finally {
    clearTimeout(deadline);
    await page.close();
  }
}
