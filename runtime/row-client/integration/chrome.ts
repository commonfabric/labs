/** Runs the row-client browser suite with `deno run -A` from the repository root. */

import { expect } from "@std/expect";
import { type Browser, chromium, type Page } from "playwright-core";

import { build } from "../scripts/build-browser.ts";
import { decodeClientMessage, decodeServerMessage } from "../src/mod.ts";
import type { RowProbe } from "./page.ts";

import { provision } from "../demo/serve.ts";
declare global {
  interface Document {
    /** In-page controls for observing pending events across a paint. */
    rowProbe: RowProbe;
  }
}

/** Opens an isolated profile, recording the actual wire bytes before navigation. */
async function open(browser: Browser, origin: string, viewer: number) {
  const page = await browser.newPage();
  const received: Uint8Array<ArrayBuffer>[] = [];
  const sent: Uint8Array<ArrayBuffer>[] = [];
  const requests: string[] = [];
  const textFrames: string[] = [];
  const errors: string[] = [];
  page.on("pageerror", (e) => {
    console.error(e);
    errors.push(e.message);
  });
  page.on("console", (msg) => {
    if (msg.type() === "error") {
      console.error(msg.text());
      errors.push(msg.text());
    }
  });
  page.on("request", (r) => requests.push(new URL(r.url()).pathname));
  page.on("websocket", (socket) => {
    socket.on("framereceived", ({ payload }) => {
      if (typeof payload === "string") textFrames.push(payload);
      else received.push(new Uint8Array(payload));
    });
    socket.on("framesent", ({ payload }) => {
      if (typeof payload !== "string") sent.push(new Uint8Array(payload));
    });
    socket.on("socketerror", (error) => errors.push(String(error)));
  });
  await visit(page, origin, viewer);
  await page.locator("strong").waitFor();
  expect(textFrames).toEqual([]);
  expect(sent.shift()?.[5]).toBe(14);
  expect(received.shift()?.[5]).toBe(13);
  expect(received.shift()?.[5]).toBe(15);
  expect(sent.map((frame) => decodeClientMessage(frame).kind)).toEqual([
    "subscribe",
  ]);
  expect(received.map((frame) => decodeServerMessage(frame).kind)).toEqual([
    "first",
  ]);
  expect(requests.sort()).toEqual([
    "/",
    "/main.js",
    "/commonfabric_core_wasm.wasm",
    "/spaces/" + fixture.space + "/api/bootstrap",
  ].sort());
  expect(
    await page.evaluate(() =>
      ["cf-input", "cf-button"].every((tag) => {
        const node = document.querySelector(tag);
        return node?.matches(":defined") && node.shadowRoot !== null;
      })
    ),
  ).toBe(true);
  return { page, received, textFrames, errors };
}

/** Captures the prediction in the gesture task and again at its first frame. */
async function increment(page: Page, expected: string) {
  const values = await page.locator("cf-button").first().evaluate(
    async (button) => {
      const read = () => document.querySelector("strong")!.textContent;
      const before = document.rowProbe.submissions;
      if (!(button instanceof HTMLElement)) {
        throw new Error("Expected a button");
      }
      button.click();
      const immediate = read();
      await new Promise(requestAnimationFrame);
      return [immediate, read(), document.rowProbe.submissions - before];
    },
  );
  expect(values).toEqual([expected, expected, 1]);
}

/** Drives two gestures before the server can see either. */
async function pending(page: Page, refuse: boolean) {
  await page.evaluate(() => document.rowProbe.hold());
  await increment(page, "1");
  await increment(page, "2");
  const events = await page.evaluate(() => document.rowProbe.pending());
  expect(events).toHaveLength(2);
  expect(events[1].dependencies).toEqual([events[0].clientEventId]);
  for (const evidence of [refuse, false]) {
    const states = await page.evaluate(
      (flag) => document.rowProbe.release(flag),
      evidence,
    );
    expect([...new Set(states)]).toEqual([refuse ? "0" : "2"]);
    expect(await page.locator("strong").textContent()).toBe(refuse ? "0" : "2");
  }
  return events.map((event) => event.clientEventId);
}

/** Sends Enter through the real shadow input while a core reset is queued. */
async function composition(page: Page) {
  const editor = page.locator("cf-input input");
  const before = await page.evaluate(() => document.rowProbe.submissions);
  await editor.fill("initial");
  await page.locator(".draft").getByText("initial", { exact: true }).waitFor();
  expect(await page.evaluate(() => document.rowProbe.submissions)).toBe(
    before + 1,
  );
  const values = await editor.evaluate(async (input) => {
    if (!(input instanceof HTMLInputElement)) throw new Error("Missing editor");
    const host = document.querySelector("cf-input")!;
    // The component can hold the reset value while the editor is ahead.
    Reflect.set(host, "value", "");
    await Reflect.get(host, "updateComplete");
    const options = { bubbles: true, composed: true };
    input.dispatchEvent(new CompositionEvent("compositionstart", options));
    input.value = "日本";
    input.dispatchEvent(
      new InputEvent("input", { ...options, isComposing: true }),
    );
    input.dispatchEvent(
      new KeyboardEvent("keydown", {
        ...options,
        key: "Enter",
        isComposing: true,
      }),
    );
    const submits = document.rowProbe.submissions;
    const reset = Array.from(document.querySelectorAll("cf-button")).find(
      (node) => node.textContent === "Reset",
    );
    if (!(reset instanceof HTMLElement)) throw new Error("Missing reset");
    reset.click();
    const composing = input.value;
    input.dispatchEvent(new CompositionEvent("compositionend", options));
    return [
      submits,
      composing,
      input.value,
      document.querySelector(".draft")!.textContent,
    ];
  });
  expect(values).toEqual([before + 1, "日本", "", ""]);
  const completed = await editor.evaluate((input) => {
    if (!(input instanceof HTMLInputElement)) throw new Error("Missing editor");
    const options = { bubbles: true, composed: true };
    const count = document.rowProbe.submissions;
    input.dispatchEvent(new CompositionEvent("compositionstart", options));
    input.value = "京都";
    input.dispatchEvent(
      new InputEvent("input", { ...options, isComposing: true }),
    );
    input.dispatchEvent(new CompositionEvent("compositionend", options));
    return [
      document.rowProbe.submissions - count,
      document.querySelector(".draft")!.textContent,
    ];
  });
  expect(completed).toEqual([1, "京都"]);
}

/** Searches text in the wire's byte and UTF-16 encodings. */
function contains(frame: Uint8Array, value: string) {
  return ["utf-8", "utf-16le", "utf-16be"].some((encoding) =>
    [0, 1].some((offset) =>
      new TextDecoder(encoding).decode(frame.subarray(offset)).includes(value)
    )
  );
}

/** Exercises private durable state and session-local state across live and cold subscriptions. */
async function isolation(
  browser: Browser,
  origin: string,
  a: Awaited<ReturnType<typeof open>>,
  b: Awaited<ReturnType<typeof open>>,
) {
  const note = crypto.randomUUID();
  const draft = crypto.randomUUID();
  const input = a.page.locator("cf-input input");
  await input.fill(note);
  await a.page.locator(".draft").getByText(note, { exact: true }).waitFor();
  await input.press("Enter");
  await a.page.locator("p").getByText(note, { exact: true }).waitFor();
  await input.fill(draft);
  await a.page.locator(".draft").getByText(draft, { exact: true }).waitFor();
  // A subsequent shared update closes the observation interval on the live peer.
  await a.page.getByText("Increment", { exact: true }).click();
  await b.page.locator("strong").getByText("3", { exact: true }).waitFor();
  const same = await open(browser, origin, 0);
  const other = await open(browser, origin, 1);
  expect(await same.page.locator("p").textContent()).toBe(note);
  expect(same.received.some((frame) => contains(frame, note))).toBe(true);
  for (const session of [same, b, other]) {
    expect(session.textFrames.join("")).not.toContain(draft);
    expect(await session.page.locator(".draft").textContent()).toBe("");
    expect(await session.page.locator("cf-input input").inputValue()).toBe("");
    expect(session.received.some((frame) => contains(frame, draft))).toBe(
      false,
    );
  }
  for (const session of [b, other]) {
    expect(session.textFrames.join("")).not.toContain(note);
    expect(await session.page.locator("p").textContent()).toBe("");
    expect(session.received.some((frame) => contains(frame, note))).toBe(false);
  }
  expect([...same.errors, ...other.errors]).toEqual([]);
}

/** Runs against a native server with real authentication and a fresh database. */
async function exercise(browser: Browser, origin: string) {
  const a = await open(browser, origin, 0);
  const b = await open(browser, origin, 1);
  const alice = a.page;
  const bob = b.page;
  expect(await alice.evaluate(() => document.rowProbe.viewer)).not.toEqual(
    await bob.evaluate(() => document.rowProbe.viewer),
  );
  console.log("Cold open and component registration passed");
  const rejected = await pending(alice, true);
  const accepted = await pending(alice, false);
  const outcomes = a.received.flatMap((frame) => {
    const message = decodeServerMessage(frame);
    return message.kind === "frame"
      ? message.outcomes.map((o) => [o.clientEventId, o.kind])
      : [];
  });
  expect(outcomes).toEqual([
    ...rejected.map((id) => [id, "refused"]),
    ...accepted.map((id) => [id, "committed"]),
  ]);
  await bob.locator("strong").getByText("2", { exact: true }).waitFor();
  console.log(
    "Predictions, refusal, rollback and ordered acknowledgments passed",
  );
  await alice.getByText("Populate", { exact: true }).click();
  await bob.getByText("Second", { exact: true }).waitFor();
  const focused = await bob.getByText("Second", { exact: true })
    .elementHandle();
  await focused!.evaluate((element) => element.focus());
  expect(
    await focused!.evaluate((element) => document.activeElement === element),
  ).toBe(true);
  await alice.getByText("Reorder", { exact: true }).click();
  await bob.locator("li:first-child").getByText("Second", { exact: true })
    .waitFor();
  expect(
    await focused!.evaluate((element) =>
      document.querySelector("li cf-button") === element &&
      document.activeElement === element
    ),
  ).toBe(true);
  console.log("Server reorder passed");
  await composition(alice);
  console.log("IME, reset and single delivery passed");
  await isolation(browser, origin, a, b);
  console.log("Private wire data and session isolation passed");
  expect([...a.errors, ...b.errors]).toEqual([]);
}

/** Waits for membership to mount before either viewer can cast a vote. */
async function lunchPoll(browser: Browser, origin: string) {
  const pages = await Promise.all([0, 1].map(async (viewer) => {
    const page = await browser.newPage();
    await visit(page, origin, viewer);
    await page.getByText("Join poll", { exact: true }).waitFor();
    return page;
  }));
  for (const [i, page] of pages.entries()) {
    await page.getByText("Join poll", { exact: true }).click();
    await page.getByText("Claim host", { exact: true }).waitFor();
    if (i === 0) {
      const input = page.locator("cf-input input");
      await input.fill("Noodles");
      await input.press("Enter");
    }
    await page.getByText(i === 0 ? "green" : "yellow", { exact: true }).click();
    const tally = i === 0
      ? "Noodles: 1 green, 0 yellow, 0 red"
      : "Noodles: 1 green, 1 yellow, 0 red";
    for (const peer of pages) {
      await peer.getByText(tally, { exact: true }).waitFor();
    }
  }
  console.log("Lunch Poll joined-state handoff passed");
}

let fixture: { space: string; identity: string; dir: string };
async function visit(page: Page, origin: string, viewer: number) {
  const seed =
    (await Deno.readFile(fixture.dir + "/viewer-" + viewer + ".seed")).toHex();
  await page.addInitScript(({ origin, value }) => {
    if (location.origin === origin) {
      sessionStorage.setItem("row-fixture", value);
    }
  }, {
    origin,
    value: JSON.stringify({
      seed,
      identity: fixture.identity,
      space: fixture.space,
    }),
  });
  await page.goto(origin + "/?viewer=" + viewer);
}

/** Serves one compiled plan on an ephemeral loopback port. */
async function run(entry: string, test: typeof exercise, bootstrap?: string) {
  const dir = await Deno.makeTempDir();
  try {
    await build(
      entry,
      dir,
      "127.0.0.1:0",
      bootstrap,
    );
    const bundle = await new Deno.Command(Deno.execPath(), {
      args: [
        "bundle",
        "--platform",
        "browser",
        "runtime/row-client/integration/page.ts",
        "-o",
        dir + "/public/main.js",
      ],
    }).spawn().status;
    if (!bundle.success) throw new Error("Browser bundle failed");
    // This probe holds raw socket events and checks synchronous predictions.
    const cmd = new URL(
      "../../core/target/debug/commonfabric-row-server",
      import.meta.url,
    );
    await using resources = new AsyncDisposableStack();
    const { child, ids, signers } = await provision(
      resources,
      [{ dir }],
      dir,
      cmd,
    );
    fixture = { space: ids[0], identity: signers.identity, dir };
    const origin = child.native;
    const browser = await chromium.launch({
      channel: "chrome",
      headless: true,
      args: ["--use-mock-keychain", "--password-store=basic"],
    });
    try {
      await test(browser, origin);
    } finally {
      await browser.close();
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

await run("runtime/row-client/integration/fixture.tsx", exercise);
await run(
  "base/pattern-language/survey/lunch-poll/main.tsx",
  lunchPoll,
  "runtime/row-client/demo/lunch-poll.json",
);
