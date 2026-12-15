/** Observes actual page gestures, receipt delivery and the first frame with the expected DOM. */

import type { Browser, Page } from "playwright-core";

import {
  decodeClientMessage,
  decodeServerMessage,
  textHandler,
} from "../src/protocol/mod.ts";
import { transfers } from "./browser-transfers.ts";
import type { Demo } from "./bench-fixtures.ts";
import { burst, tally } from "./bench-stress.ts";
import type { Samples } from "./bench-stats.ts";
import { referenceLimit } from "./bench-topics.ts";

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
function arm(
  {
    selector,
    expected,
    event,
    mark,
    firstHit,
    exact,
    count,
    topic,
    noSearch,
    edge,
    total,
  }: {
    selector: string;
    expected?: string;
    event?: string;
    mark?: string;
    firstHit?: number;
    exact?: string[];
    count?: number;
    topic?: number;
    noSearch?: boolean;
    edge?: number;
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
    const check = () => {
      const editor = document.querySelector("cf-code-editor")?.shadowRoot;
      const matches = selector === "textarea"
        ? editor?.querySelector("textarea")?.value === expected
        : Array.from(document.querySelectorAll(selector)).some((node) =>
          !expected || content(node)?.includes(expected)
        );
      if (!matches) return;
      if (
        edge !== undefined && !Array.from(document.querySelectorAll(selector))
          .some((node) => node.textContent?.trim().startsWith("#" + edge + " "))
      ) return;
      if (
        total !== undefined &&
        !document.querySelector("header")?.textContent?.includes(
          total + " topics",
        )
      ) return;
      if (
        noSearch &&
        Array.from(document.querySelectorAll("p")).some((node) =>
          node.textContent?.includes("Matches by relevance")
        )
      ) return;
      if (
        count !== undefined &&
        document.querySelectorAll("article").length !== count
      ) return;
      if (
        topic !== undefined &&
        Number(document.querySelector("article div > span")?.textContent) !==
          topic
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
      state.cancel?.();
      requestAnimationFrame(() => resolve(now()));
    };
    const observer = new MutationObserver(check);
    const options = {
      childList: true,
      subtree: true,
      attributes: true,
      characterData: true,
    };
    state.cancel = () => {
      observer.disconnect();
      document.removeEventListener("input", check, true);
      state.cancel = undefined;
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
  let refusedMention = false;
  page.on("pageerror", fail);
  page.on("console", (msg) => {
    if (
      refusedMention && msg.type() === "warning" &&
      msg.text() === "Action refused"
    ) {
      refusedMention = false;
      return;
    }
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
  let sent = 0, incoming = 0;
  let handler: number;
  let receipt:
    | ReturnType<typeof Promise.withResolvers<number | "budget">>
    | undefined;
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
        if (
          id && id === item.clientEventId && demo.name === "topics" &&
          handler === demo.handlers["board.ts#mention"] &&
          referenceLimit(demo.topicCount, item)
        ) {
          console.error(demo.key, "Chrome mention refused", item);
          refusedMention = true;
          receipt?.resolve("budget");
          receipt = undefined;
          id = undefined;
          continue;
        }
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
      const expected: Record<string, number> = {
        send: demo.handlers["rows.tsx#submit"],
        vote: demo.handlers["entry#cast"],
        add: demo
          .handlers[
            demo.name === "topics" ? "board.ts#file" : "entry#addOption"
          ],
        reference: demo.handlers["board.ts#mention"],
        edit: textHandler,
        comment: demo
          .handlers[
            demo.name === "topics" ? "board.ts#comment" : "entry#addComment"
          ],
        react: demo.handlers["entry#react"],
        setup: demo.handlers["entry#createGroup"],
      };
      handler = expected[key];
      if (!Number.isInteger(handler)) {
        throw new Error("Missing handler for " + key);
      }
      const next = receipt = Promise.withResolvers<number | "budget">();
      const seq = await next.promise;
      if (seq === "budget") return seq;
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
  refused: () => void,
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
  const open = async (i: number) => {
    const tab = await viewer(browser, demo, url, i, net, failed.reject);
    pages.push(tab.page);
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
      const peerTab = key === "thread" ||
          (demo.name === "topics" &&
            !["comment", "add", "reference"].includes(key))
        ? undefined
        : bob;
      await page.evaluate(arm, { ...target, event });
      if (peerTab) await peerTab.page.evaluate(arm, target);
      const before = alice.bytes();
      const peerBefore = peerTab?.bytes();
      const ack = peerTab ? alice.ack(key) : undefined;
      await act();
      const confirmed = await ack;
      if (confirmed === "budget") {
        refused();
        return false;
      }
      const [local, peer] = await Promise.all([
        page.evaluate(async () => ({
          paint: await document.rowBench.paint,
          start: document.rowBench.start,
        })),
        peerTab?.page.evaluate(() => document.rowBench.paint),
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
      return true;
    };
    const button = (name: string) =>
      page.getByRole("button", { name, exact: true });
    const token = "Bench " + String(index).padStart(4, "0");
    stage = "gesture setup";
    if (scenario.kind === "burst" && bob) {
      const peer = bob;
      const poll = demo.name === "poll";
      if (!poll) {
        const group = page.locator('cf-input[aria-label="New group"] input');
        await group.fill("Bench group");
        await measure(
          "setup",
          { selector: "nav button", expected: "Bench group" },
          () => group.press("Enter"),
          "keydown",
        );
      }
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
        const firstCard = Number(
          await card.locator(":scope > span").textContent(),
        );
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
        stage = "comment setup";
        const board = {
          selector: "article:nth-of-type(50) button",
          noSearch: true,
        };
        const wait = (tab: Page) => tab.evaluate(() => document.rowBench.paint);
        const go = async (
          tab: Page,
          target: Parameters<typeof arm>[0],
          act: () => Promise<unknown>,
        ) => {
          await tab.evaluate(arm, target);
          await act();
          await wait(tab);
        };
        await go(
          page,
          { ...board, firstHit: firstCard },
          () => search.fill(""),
        );
        bob = await open(1);
        await bob.open();
        const tabs = [page, bob.page];
        const both = (act: (tab: Page) => Promise<unknown>) =>
          Promise.all(tabs.map(act));
        const back = (tab: Page) =>
          go(
            tab,
            board,
            () => tab.getByRole("button", { name: "← Topics" }).click(),
          );
        const openTopic = (tab: Page, topic: number) =>
          go(
            tab,
            { selector: "article h2", topic },
            () =>
              tab.locator("article").filter({
                has: tab.locator("span").filter({
                  hasText: new RegExp("^" + topic + "$"),
                }),
              }).getByRole("button", { name: "Open" }).click(),
          );
        const visible = (await page.locator("article > span").allTextContents())
          .map(Number);
        const selected = visible.find((n) => demo.linked.has(n)) ?? visible[0];
        await both((tab) => openTopic(tab, selected));
        const comment = "Comment " + token;
        await page.locator('cf-textarea[aria-label="Comment"] textarea').fill(
          comment,
        );
        await measure("comment", {
          selector: "section > div > div > cf-markdown",
          expected: comment,
        }, () => button("Send").click());

        stage = "cross-reference setup";
        const incoming = "section > button";
        const outgoing = "section > div > button";
        const link = (tab: Page, selector: string, n: number) =>
          tab.locator(selector).filter({ hasText: new RegExp("^#" + n + " ") });
        const original = page.getByRole("button", { name: /^#\d+ / }).first();
        const navigate = scenario.kind === "core" && await original.count() > 0;
        if (navigate) {
          const to = Number((await original.innerText()).match(/^#(\d+)/)?.[1]);
          if (!to || selected === to) throw new Error("Invalid reference");
          const reverse = await original.evaluate((node) =>
            node.parentElement?.tagName === "SECTION"
          );
          await measure(reverse ? "backlink" : "crossref", {
            selector: "article h2",
            topic: to,
          }, () => original.click());
          await measure(reverse ? "crossref" : "backlink", {
            selector: "article h2",
            topic: selected,
          }, () => link(page, reverse ? outgoing : incoming, selected).click());
        }
        await both(back);

        stage = "mention setup";
        if (!demo.reference) throw new Error("Missing Topics reference");
        const { from, to, term } = demo.reference;
        await both(async (tab) => {
          await go(tab, {
            ...board,
            firstHit: 1,
            selector: 'nav button[aria-pressed="true"]',
            expected: "First filed",
          }, () => tab.getByRole("button", { name: "First filed" }).click());
          await openTopic(tab, from);
          if (await link(tab, outgoing, to).count()) {
            throw new Error("Reference already exists");
          }
        });
        await go(
          page,
          { selector: incoming, expected: "Mention #" + to + " " },
          () =>
            page.locator('cf-input[aria-label="Find topic"] input').fill(term),
        );
        const created = await measure(
          "reference",
          { selector: outgoing, edge: to, topic: from },
          () =>
            page.getByRole("button", {
              name: new RegExp("^Mention #" + to + " "),
            }).click(),
        );
        if (created) {
          stage = "checking backlinks";
          await both(async (tab) => {
            const follow = async (
              key: string,
              selector: string,
              n: number,
              target: Parameters<typeof arm>[0],
            ) => {
              const click = () => link(tab, selector, n).click();
              if (tab === page && !navigate && scenario.kind === "core") {
                await measure(key, target, click);
              } else await go(tab, target, click);
            };
            await follow("crossref", outgoing, to, {
              selector: incoming,
              edge: from,
              topic: to,
            });
            await follow("backlink", incoming, from, {
              selector: outgoing,
              edge: to,
              topic: from,
            });
          });
        } else if (scenario.kind === "core" && !navigate) {
          console.error(
            "No visible Topics edge for crossref and backlink navigation",
          );
        }
        await both(back);
        stage = "filing setup";
        const heading = "ChromeTopic" + index;
        await both((tab) =>
          go(
            tab,
            { selector: "p", expected: "Matches by relevance", count: 0 },
            () =>
              tab.locator('cf-input[aria-label="Search"] input').fill(heading),
          )
        );
        await page.locator('cf-input[aria-label="Title"] input').fill(heading);
        const total = demo.topicCount + 1;
        await measure("add", {
          selector: "article strong",
          expected: heading,
          firstHit: total,
          total,
        }, () => button("Start").click());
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
