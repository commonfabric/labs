/**
 * Runs the survey on the loopback row server. Use `--serve` to keep the
 * fixture running or `--verify` for two independent Chrome tabs.
 */

import { parseArgs } from "@std/cli/parse-args";
import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { chromium, type Page, type WebSocket } from "playwright-core";

import { developmentOrigins } from "../demo/origins.ts";
import { decodeServerMessage } from "../src/protocol/mod.ts";
import { commitGesture, transfers } from "./browser-transfers.ts";
import { build } from "./build-browser.ts";
import { receivedMessage } from "../integration/received.ts";

export { commitGesture };

const root = fromFileUrl(new URL("../../../", import.meta.url));

/** Fixture values named by the source fields in the compiler lock. */
export interface SeedRow {
  /** A state scope or a collection path relative to the root pattern. */
  relation: string;
  /** A fixture-local handle for subsequent references. */
  id?: string;
  /** Whether membership and values carry the owner's user label. */
  private?: boolean;
  /** Index of the development signer for a principal context field. */
  subject?: number;
  /** Payload using the compiled record and union layouts. */
  fields: Record<string, unknown>;
}

/** Marks singleton rows for the extended fixture loader. */
function bootstrap(rows: SeedRow[]) {
  return {
    rows: rows.map((row) =>
      row.id || row.private ||
        Object.values(row.fields).some((v) =>
          typeof v === "object" && v && "enum" in v
        )
        ? { ...row, singleton: row.relation.startsWith("/") }
        : row
    ),
  };
}

/** Observations of two distinct authenticated browser sessions. */
export interface Sessions {
  /** Tabs in development signer order. */
  pages: Page[];
  /** Received socket frames, restored, in arrival order for each tab. */
  frames: Uint8Array[][];

  /** Live connections for correlating gestures with receipts. */
  connections: WebSocket[];

  /** Reloads both viewers with fresh sessions and checks HTTP asset reuse. */
  reload(): Promise<void>;
}

async function absentFromPage(page: Page, secret: string) {
  expect(await page.locator("body").innerHTML()).not.toContain(secret);
  for (
    const value of await page.locator("input, textarea").evaluateAll((nodes) =>
      nodes.map((n) => Reflect.get(n, "value"))
    )
  ) {
    expect(value).not.toContain(secret);
  }
}

/** Checks a private string against the DOM, form values and binary deliveries. */
export async function absent(
  { pages, frames }: Sessions,
  index: number,
  secret: string,
) {
  await absentFromPage(pages[index], secret);
  const encodings = [
    new TextEncoder().encode(secret),
    new Uint8Array(Uint16Array.from(secret, (c) => c.charCodeAt(0)).buffer),
  ];
  for (const bytes of frames[index]) {
    for (const pattern of encodings) {
      for (
        let i = bytes.indexOf(pattern[0]);
        i >= 0;
        i = bytes.indexOf(pattern[0], i + 1)
      ) {
        if (pattern.every((byte, j) => byte === bytes[i + j])) {
          throw new Error("Private data in viewer " + index + " delivery.");
        }
      }
    }
  }
}

/** Requires a first delivery to each tab and propagates browser faults immediately. */
async function verify(
  origin: string,
  cacheAssets: boolean,
  exercise: (sessions: Sessions) => Promise<void>,
) {
  const browser = await chromium.launch({
    channel: "chrome",
    headless: true,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  const frames: Uint8Array[][] = [[], []];
  /** The size of each frame. A frame from a socket counts as received. */
  const sizes: number[][] = [[], []];
  const sockets = [0, 0];
  const connections: WebSocket[] = [];
  try {
    const pages = await Promise.all([browser.newPage(), browser.newPage()]);
    const failed = Promise.withResolvers<never>();
    const retiring = new Set<WebSocket>();
    const ready = async (page: Page, i: number, offset: number) => {
      await page.locator('body[data-ready="true"]').waitFor();
      const first = await page.locator("#first").textContent();
      const bytes = Uint8Array.fromBase64(JSON.parse(first!).state.first);
      expect(decodeServerMessage(bytes).kind).toBe("first");
      frames[i].splice(offset, 0, bytes);
      sizes[i].splice(offset, 0, bytes.length);
      return page.getByLabel("Development identity").inputValue();
    };
    const open = pages.map(async (page, i) => {
      page.setDefaultTimeout(12000);
      page.on("pageerror", failed.reject);
      page.on("console", (m) => {
        if (m.type() === "error") failed.reject(new Error(m.text()));
      });
      page.on("websocket", (socket) => {
        sockets[i]++;
        connections[i] = socket;
        socket.on("socketerror", (e) => failed.reject(new Error(String(e))));
        socket.on("close", () => {
          if (!retiring.delete(socket)) {
            failed.reject(new Error("Disconnected viewer " + i));
          }
        });
        socket.on("framereceived", ({ payload }) => {
          if (typeof payload !== "string") {
            const bytes = receivedMessage(payload);
            frames[i].push(bytes);
            sizes[i].push(payload.length);
            const msg = decodeServerMessage(bytes);
            if (msg.kind === "frame") {
              for (const outcome of msg.outcomes) {
                if (outcome.kind !== "committed") {
                  failed.reject(new Error(JSON.stringify(outcome)));
                }
              }
            }
          } else {
            const bytes = new TextEncoder().encode(payload);
            frames[i].push(bytes);
            sizes[i].push(bytes.length);
          }
        });
      });
      await page.goto(origin + "/?viewer=" + i);
      return ready(page, i, 0);
    });
    const viewers = await Promise.race([Promise.all(open), failed.promise]);
    console.log({ viewers });
    expect(new Set(viewers).size).toBe(2);
    expect(sockets).toEqual([1, 1]);
    const reload = async () => {
      await Promise.all(pages.map(async (page, i) => {
        const offset = frames[i].length;
        const count = sockets[i];
        retiring.add(connections[i]);
        await page.reload();
        expect(await ready(page, i, offset)).toBe(viewers[i]);
        expect(sockets[i]).toBe(count + 1);
        const { resources, total } = await transfers(page);
        const assets = resources.map(({ transferSize }) => transferSize);
        if (cacheAssets) {
          expect(resources.map(({ name }) => name.split(".").pop()).sort())
            .toEqual(["js", "js", "wasm"]);
          expect(assets).toEqual([0, 0, 0]);
        } else expect(assets).toEqual([]);
        console.log({ viewer: i, reloadBytes: total, assetBytes: assets });
      }));
    };
    await Promise.race([
      exercise({ pages, frames, connections, reload }),
      failed.promise,
    ]);
    console.log("Chrome verification passed.");
  } finally {
    console.log({
      sockets,
      frames: sizes,
    });
    await browser.close();
  }
}

/** Runs either a persistent loopback demonstration or a disposable browser check. */
export async function launch(
  survey: string,
  defaultPort: number,
  rows: SeedRow[],
  exercise: (sessions: Sessions) => Promise<void>,
  pattern?: string,
) {
  const args = parseArgs(Deno.args, {
    boolean: ["serve", "verify", "extended", "cache-assets", "quote-first"],
    string: ["port", "dev-origin", "out"],
    collect: ["dev-origin"],
    unknown() {
      throw new Error("Unknown demo argument.");
    },
  });
  if (
    args["quote-first"] && (!import.meta.main || args.serve || args.extended)
  ) {
    throw new Error(
      "Use --quote-first for FabriChat verification only",
    );
  }
  const origins = developmentOrigins(args["dev-origin"]);
  const port = args.port ?? String(args.serve ? defaultPort : 0);
  if (
    args.serve && args.verify || args._.length || !/^\d+$/.test(port) ||
    Number(port) > 65535
  ) {
    throw new Error(
      "Choose `--verify` or `--serve [--port PORT] [--dev-origin ORIGIN]...`. Both accept `--cache-assets`.",
    );
  }
  if (args.out !== undefined && (!args.out || args.serve || args.verify)) {
    throw new Error("Use `--out DIR` alone to prepare a space fixture.");
  }
  const dir = args.out ?? await Deno.makeTempDir();
  if (args.out) await Deno.mkdir(dir, { recursive: false });
  try {
    const [server, ...params] = await build(
      join(root, "base/pattern-language/survey", survey, "main.tsx"),
      dir,
      "127.0.0.1:" + Number(port),
      bootstrap(rows),
      args["cache-assets"],
      pattern,
    );
    if (args.out) return;
    const child = new Deno.Command(server, {
      args: [
        ...Array.from(origins.keys()).flatMap((
          origin,
        ) => ["--dev-origin", origin]),
        ...params,
      ],

      stderr: "piped",
    }).spawn();
    const ready = Promise.withResolvers<string>();
    let log = "";
    const drain = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
      new WritableStream({
        write(chunk) {
          console.error(chunk.trimEnd());
          if (!log.includes("\n") || !log.includes("listening on")) {
            log += chunk;
          }
          const address = log.match(/listening on (127\.0\.0\.1:\d+)\n/);
          if (address) ready.resolve("http://" + address[1]);
        },
        close() {
          ready.reject(new Error(log || "No listener."));
        },
      }),
    );
    let exited = false;
    const status = child.status.then((result) => {
      exited = true;
      return result;
    });
    const stop = () => {
      if (exited) return;
      try {
        child.kill("SIGTERM");
      } catch (error) {
        if (!(error instanceof Deno.errors.NotFound)) throw error;
      }
    };
    Deno.addSignalListener("SIGINT", stop);
    Deno.addSignalListener("SIGTERM", stop);
    try {
      const origin = await ready.promise;
      for (const url of [origin, ...origins.keys()]) {
        console.log(url + "/?viewer=0", url + "/?viewer=1");
      }
      if (args.serve) {
        const result = await status;
        if (
          !result.success && result.signal !== "SIGTERM" &&
          result.signal !== "SIGINT"
        ) {
          throw new Error("Row server exited.");
        }
      } else await verify(origin, args["cache-assets"], exercise);
    } finally {
      Deno.removeSignalListener("SIGINT", stop);
      Deno.removeSignalListener("SIGTERM", stop);
      stop();
      await Promise.all([status, drain]);
    }
  } finally {
    if (!args.out) await Deno.remove(dir, { recursive: true });
  }
}

const title = "Garden club";
const quote = "The first seedlings are ready.";
const reply = "Meet by the greenhouse.";
const thread = "Saturday planting";

/** Places the quoted message outside the first conversation window. */
function room(): SeedRow[] {
  const message = (
    id: string,
    text: string,
    sentAt: number,
    reply?: object,
  ) => ({
    relation: "messages",
    id,
    fields: {
      sentAt,
      body: { tag: 0, payload: { 1: "text", 2: text } },
      reactions: [],
      reply,
    },
  });
  // Backscroll adds one message. Attach the planting log so compression
  // covers a document even when the server sends only the new occurrence.
  const log = ["Tomato", "Basil", "Pepper", "Lettuce", "Cucumber", "Squash"]
    .flatMap((crop, index) =>
      Array.from(
        { length: 32 },
        (_, tray) =>
          `${crop} tray ${tray + 1}, bed ${index + 1}: ${
            16 - tray % 4
          } seedlings ready for transplant. Water before moving outdoors.`,
      )
    ).join("\n");
  return [
    { relation: "/PerSpace", fields: { title, kind: { enum: 1 } } },
    message("quote", quote, 1),
    {
      relation: "attachments",
      id: "log",
      fields: { message: { ref: "quote" }, text: log },
    },
    ...Array.from(
      { length: 29 },
      (_, i) => message("m" + i, "Garden notes " + (i + 1), i + 2),
    ),
    message("root", "When do we plant?", 31, {
      tag: 0,
      payload: { 0: { ref: "quote" }, 1: "main" },
    }),
    message("reply", reply, 32, {
      tag: 1,
      payload: { 1: { ref: "root" }, 2: "thread" },
    }),
    {
      relation: "titles",
      id: "title",
      fields: { root: { ref: "root" }, text: thread },
    },
  ];
}

/** Checks the conversation window, expansion and independent draft state. */
async function exercise(sessions: Sessions) {
  const [alice, bob] = sessions.pages;
  for (const page of sessions.pages) {
    await page.getByRole("heading", { name: title }).waitFor();
    expect(await page.getByText("Open thread", { exact: true }).count()).toBe(
      30,
    );
    expect(await page.getByText(reply).count()).toBe(0);
  }
  const button = (page: Page, name: string) =>
    page.getByRole("button", { name, exact: true });
  const articles = await Promise.all(
    sessions.pages.map((page) => page.locator("article").count()),
  );
  expect(articles).toEqual([30, 30]);
  const toggleQuote = async (count: number) => {
    const before = sessions.frames[1].length;
    await commitGesture(
      sessions.connections[0],
      () => button(alice, "Show quote").click(),
    );
    await alice.locator("blockquote").getByText(quote, { exact: true })
      .waitFor();
    expect(await alice.locator("article").count()).toBe(count);
    expect(await button(alice, "Open thread").count()).toBe(count);
    expect(await bob.locator("blockquote").count()).toBe(0);
    await commitGesture(
      sessions.connections[0],
      () => button(alice, "Hide quote").click(),
    );
    await alice.locator("blockquote").waitFor({ state: "detached" });
    // Both viewers can read the target. Only Alice's display changes.
    expect(sessions.frames[1].length).toBe(before);
    await absentFromPage(bob, quote);
    expect(await button(bob, "Show quote").count()).toBe(1);
    expect(await bob.locator("article").count()).toBe(30);
  };
  if (Deno.args.includes("--quote-first")) {
    expect(await alice.getByText(quote, { exact: true }).count()).toBe(0);
    await toggleQuote(30);
    expect(await alice.getByText(quote, { exact: true }).count()).toBe(0);
    if (Deno.args.includes("--cache-assets")) {
      await sessions.reload();
      await toggleQuote(30);
    }
    console.log("Quote opened and closed inside the initial window.");
  }
  await button(alice, "Show earlier messages").click();
  await button(alice, "Open thread").nth(30).waitFor();
  const windows = await Promise.all(
    sessions.pages.map((page) => button(page, "Open thread").count()),
  );
  console.log({ initialWindows: [30, 30], windows, initialArticles: articles });
  expect(windows).toEqual([31, 30]);
  await toggleQuote(31);
  await button(alice, "Open thread").last().click();
  await alice.locator("aside").getByText(thread).waitFor();
  await alice.locator("aside").getByText(reply).waitFor();
  expect(await bob.locator("aside").count()).toBe(0);
  await alice.locator("aside cf-textarea").waitFor({ state: "attached" });
  await button(alice, "Close thread").click();
  await alice.locator("aside").waitFor({ state: "detached" });
  expect(await bob.locator("article").count()).toBe(30);
  await absent(sessions, 1, reply);
  console.log(
    "Quote toggle, thread messages, composer mount and close passed.",
  );
  // Exercise the separate private component-property release when requested.
  if (!Deno.args.includes("--extended")) return;
  const draft = (page: Page) =>
    page.locator('cf-textarea[aria-label="Conversation draft"] textarea');
  for (const page of sessions.pages) await button(page, "Show draft").click();
  const secret = "Draft " + crypto.randomUUID();
  await commitGesture(sessions.connections[0], () => draft(alice).fill(secret));
  await button(alice, "Hide draft").click();
  await draft(alice).waitFor({ state: "detached" });
  await button(alice, "Show draft").click();
  expect(await draft(alice).inputValue()).toBe(secret);
  expect(await draft(bob).inputValue()).toBe("");
  await absent(sessions, 1, secret);
  console.log(
    "Conversation draft committed and redisplayed only for its owner.",
  );

  const threadDraft = alice.locator("aside cf-textarea textarea");
  const privateReply = "Reply " + crypto.randomUUID();
  await button(alice, "Open thread").last().click();
  await threadDraft.waitFor();
  await commitGesture(
    sessions.connections[0],
    () => threadDraft.fill(privateReply),
  );
  await button(alice, "Close thread").click();
  await threadDraft.waitFor({ state: "detached" });
  await button(alice, "Open thread").last().click();
  expect(await threadDraft.inputValue()).toBe(privateReply);
  await absent(sessions, 1, privateReply);
  await absent(sessions, 1, secret);
  console.log("Thread draft committed and redisplayed after child remount.");
  await alice.locator("article").filter({ hasText: quote }).first().waitFor();
  expect(await bob.locator("article").count()).toBe(30);
}
if (import.meta.main) await launch("fabrichat", 8092, room(), exercise);
