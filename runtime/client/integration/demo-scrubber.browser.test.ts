/** Exercises the unified development server from two independent Chrome profiles. */

import { expect } from "@std/expect";

import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { commitGesture } from "../scripts/browser-transfers.ts";
import {
  decodeClientMessage,
  decodeServerMessage,
} from "../src/protocol/mod.ts";
import { chrome, unitOnly, withShell } from "./browser.ts";
import { receivedMessage } from "./received.ts";

/** Observes traffic across reloads, including the scope of every UI action. */
function observe(page: Page, errors: string[]) {
  const subscriptions: (bigint | undefined)[] = [];
  const positions: bigint[] = [];
  const events: (bigint | undefined)[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("websocket", (socket) => {
    socket.on("socketerror", (error) => errors.push(String(error)));
    socket.on("framesent", ({ payload }) => {
      if (typeof payload === "string") return;
      const message = decodeClientMessage(new Uint8Array(payload));
      if (message.kind === "subscribe") subscriptions.push(message.branch);
      if (message.kind === "event") events.push(message.branch);
    });
    socket.on("framereceived", ({ payload }) => {
      if (typeof payload === "string") {
        const reply = JSON.parse(payload);
        if (reply.error) errors.push(reply.error);
        return;
      }
      const message = decodeServerMessage(receivedMessage(payload));
      if (message.kind === "first") positions.push(message.positions.space);
      if (message.kind === "refusal") errors.push(message.reason);
      if (message.kind === "frame") {
        for (const denial of message.refusals ?? []) errors.push(denial.code);
        for (const outcome of message.outcomes) {
          if (outcome.kind !== "committed") errors.push(Deno.inspect(outcome));
        }
      }
    });
  });
  return { subscriptions, events, positions };
}

const button = (page: Page, name: string) =>
  page.getByRole("button", { name, exact: true });
const identity = (page: Page) => page.getByLabel("Development identity");
const slider = (page: Page) =>
  page.getByRole("slider", { name: "History position" });
const ready = (page: Page) =>
  page.locator('fieldset[aria-label="Space history"][aria-busy=false]')
    .waitFor();
const text = (page: Page, value: string) =>
  page.getByText(value, { exact: true });
const area = (page: Page, name: string) =>
  page.locator(`[aria-label="${name}"] textarea`);

/** Waits for an interactive view with the expected owner's controls. */
async function open(page: Page, url?: string) {
  const [socket, response] = await Promise.all([
    page.waitForEvent("websocket"),
    url ? page.goto(url) : page.reload(),
  ]);
  expect(response?.status()).toBe(200);
  await page.locator("body[data-ready=true]").waitFor();
  if (!page.url().endsWith("viewer=1")) await ready(page);
  else expect(await slider(page).count()).toBe(0);
  return socket;
}

/** Checks branch isolation from both the rendered views and wire messages. */
async function exercise(owner: Page, origin: string) {
  const peer = await owner.context().browser()!.newPage();
  const errors: string[] = [];
  const wire = observe(owner, errors);
  observe(peer, errors);
  const pages = [owner, peer];
  const resume = owner.getByLabel("Resume branch");
  const click = (name: string) => button(owner, name).click();

  /** Captures a fresh baseline at the preceding retained position. */
  async function rewind() {
    await click("Refresh history");
    await ready(owner);
    const count = wire.subscriptions.length;
    await slider(owner).press("ArrowLeft");
    await ready(owner);
    await owner.getByText(/^Preview #/).waitFor();
    expect(wire.subscriptions.length).toBe(count + 1);
    const branch = wire.subscriptions.at(-1);
    expect(typeof branch).toBe("bigint");
    // A native branch starts its own clock at the empty overlay.
    expect(wire.positions.at(-1)).toBe(0n);
    return branch;
  }

  try {
    await owner.goto(origin);
    for (const slug of ["note", "lunch"]) {
      expect(
        await owner.getByRole("link", { name: slug, exact: true }).getAttribute(
          "href",
        ),
      ).toBe("/demo/" + slug + "?viewer=0");
    }
    const note = origin + "/demo/note?viewer=";
    await open(owner, note + "0");
    const second = await open(peer, note + "1");
    expect(await identity(owner).inputValue()).not.toBe(
      await identity(peer).inputValue(),
    );
    for (const page of pages) {
      expect(await area(page, "Note content").inputValue()).toContain(
        "## Welcome",
      );
      await page.locator("article").getByText(/spare pot/).waitFor();
    }
    const edit = "## Our plan\n\nPlant **thyme** by the gate.";
    await button(peer, "Preview").click();
    await area(owner, "Note content").fill(edit);
    await area(owner, "Note content").blur();
    await peer.locator("cf-markdown strong").getByText("thyme").waitFor();
    const comment = "I can bring seeds.";
    await area(peer, "Comment").fill(comment);
    await commitGesture(second, () => button(peer, "Post comment").click());
    await text(owner, comment).waitFor();
    const [first] = await Promise.all(pages.map((page) => open(page)));
    for (const page of pages) {
      expect(await area(page, "Note content").inputValue()).toBe(edit);
      await text(page, comment).waitFor();
    }

    // Reloads and branch closure can add history positions after a post.
    const beforePost = async (body: string) => {
      let branch = await rewind();
      while (await text(owner, body).count()) {
        expect(Number(await slider(owner).inputValue())).toBeGreaterThan(0);
        branch = await rewind();
      }
      return branch;
    };
    await beforePost(comment);
    await text(peer, comment).waitFor();
    await rewind();
    await commitGesture(first, () => click("Preview"));
    await button(owner, "Hide preview").waitFor();
    await button(peer, "Preview").waitFor();
    await commitGesture(first, () => click("Hide preview"));
    await button(owner, "Preview").waitFor();
    await ready(owner);
    await slider(owner).press("End");
    await ready(owner);
    await text(owner, comment).waitFor();
    await button(owner, "Preview").waitFor();
    expect(await resume.locator("option").count()).toBe(1);

    const branch = await beforePost(comment);
    const drafts = ["Try the raised bed.", "Leave space for chives."];
    for (const draft of drafts) {
      await area(owner, "Comment").fill(draft);
      await commitGesture(first, () => click("Post comment"));
      await text(owner, draft).waitFor();
      expect(wire.events.at(-1)).toBe(branch);
      expect(await text(peer, draft).count()).toBe(0);
    }
    await owner.getByText(/2 local changes/).waitFor();
    await click("Merge onto main");
    await ready(owner);
    expect(
      await owner.getByLabel("Merge outcomes").locator("li").allTextContents(),
    ).toEqual(["Event #1 · committed", "Event #2 · committed"]);
    for (const page of pages) {
      for (const body of [comment, ...drafts]) await text(page, body).waitFor();
    }
    await beforePost(drafts[1]);
    await text(owner, drafts[0]).waitFor();
    const recover = "Recover space to this point";
    for (const approve of [false, true]) {
      await click(recover);
      const dialog = owner.getByRole("dialog");
      await dialog.waitFor();
      expect(await dialog.innerText()).toContain("restores main for everyone");
      await dialog.getByRole("button", {
        name: approve ? "Recover main" : "Cancel",
      }).click();
      await ready(owner);
      if (!approve) await text(peer, drafts[1]).waitFor();
    }
    for (const page of pages) {
      await text(page, drafts[1]).waitFor({ state: "detached" });
      await text(page, drafts[0]).waitFor();
    }

    const lunch = origin + "/demo/lunch?viewer=";
    const poll = await open(owner, lunch + "0");
    await open(peer, lunch + "1");
    await commitGesture(poll, () => click("Join poll"));
    const input = owner.locator('cf-input[aria-label="Option title"] input');
    await input.fill("Noodles");
    await commitGesture(poll, () => input.press("Enter"));
    await commitGesture(poll, () => click("green"));
    const green = "Noodles: 1 green, 0 yellow, 0 red";
    const red = "Noodles: 0 green, 0 yellow, 1 red";
    await text(peer, green).waitFor();
    const vote = await rewind();
    await text(owner, "Noodles: 0 green, 0 yellow, 0 red").waitFor();
    await commitGesture(poll, () => click("red"));
    await text(owner, red).waitFor();
    await text(peer, green).waitFor();
    expect(wire.events.at(-1)).toBe(vote);
    await click("Return to live");
    await text(owner, green).waitFor();
    const restored = await open(owner);
    await resume.selectOption(String(vote));
    await text(owner, red).waitFor();
    expect(wire.subscriptions.at(-1)).toBe(vote);
    expect(wire.positions.at(-1)).toBe(1n);
    await commitGesture(restored, () => click("red"));
    await text(owner, "Noodles: 0 green, 0 yellow, 0 red").waitFor();
    await text(peer, green).waitFor();
    await click("Discard");
    await ready(owner);
    for (const page of pages) await text(page, green).waitFor();
    expect(await resume.locator("option").count()).toBe(1);
    // Replay an authorized vote against the current ballot on main.
    await rewind();
    await commitGesture(restored, () => click("red"));
    await text(owner, red).waitFor();
    await text(peer, green).waitFor();
    await click("Merge onto main");
    await ready(owner);
    for (const page of pages) await text(page, red).waitFor();
    await identity(owner).selectOption({ index: 1 });
    await owner.waitForURL(lunch + "1");
    await owner.locator("body[data-ready=true]").waitFor();
    expect(await slider(owner).count()).toBe(0);
    expect(await identity(owner).inputValue()).toBe(
      await identity(peer).inputValue(),
    );
    await Promise.all(pages.map((page) => page.close()));
    expect(errors).toEqual([]);
  } catch (error) {
    console.error(errors, wire);
    for (const page of pages) {
      if (!page.isClosed()) {
        console.error(await page.locator("fieldset,main").allInnerTexts());
      }
    }
    throw error;
  }
}

describe("space-demo", { ignore: unitOnly }, () => {
  it("shares a signed note and isolates owner history on two compiled routes", () =>
    withShell([
      "runtime/client/scripts/space-demo.ts",
      "--space",
      "demo",
      "--port",
      "0",
      "--cache-assets",
      "--fixture",
      "lunch",
      "--fixture",
      "note",
    ], (host) => chrome((page) => exercise(page, "http://" + host))));
});
