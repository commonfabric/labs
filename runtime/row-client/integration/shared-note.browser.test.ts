/** Drives a single native note installation from two signed Chrome sessions. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { commitGesture } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import { decodeServerMessage } from "../src/protocol/mod.ts";
import { chrome, root, unitOnly, withShell } from "./browser.ts";

const workspace = fromFileUrl(root);
const exact = { exact: true };

/** Tracks each document's connection and all outcomes across navigation. */
async function open(page: Page, url: string, errors: string[]) {
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("websocket", (socket) => {
    socket.on("socketerror", (error) => errors.push(String(error)));
    socket.on("framereceived", ({ payload }) => {
      if (typeof payload === "string") {
        errors.push("Unexpected text frame.");
        return;
      }
      const message = decodeServerMessage(new Uint8Array(payload));
      if (message.kind === "refusal") errors.push(message.reason);
      if (message.kind === "frame") {
        for (const refusal of message.refusals ?? []) errors.push(refusal.code);
        for (const outcome of message.outcomes) {
          if (outcome.kind !== "committed") errors.push(Deno.inspect(outcome));
        }
      }
    });
  });

  /** Waits for the new connection and the interactive document. */
  async function navigate(reload: boolean) {
    const [socket, response] = await Promise.all([
      page.waitForEvent("websocket"),
      reload ? page.reload() : page.goto(url),
    ]);
    expect(response?.status()).toBe(200);
    await page.locator("body[data-ready=true]").waitFor();
    const identity = await page.getByLabel("Development identity").inputValue();
    return { socket, identity };
  }

  let connection = await navigate(false);
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  const input = (label: string) =>
    page.locator(`cf-input[aria-label="${label}"] input`);
  const textarea = (label: string) =>
    page.locator(`cf-textarea[aria-label="${label}"] textarea`);
  return {
    page,
    identity: connection.identity,
    title: input("Note title"),
    content: textarea("Note content"),
    input,
    textarea,
    button,
    click: (name: string) =>
      commitGesture(connection.socket, () => button(name).click()),
    async reload() {
      const next = await navigate(true);
      expect(next.identity).toBe(connection.identity);
      connection = next;
    },
  };
}

/** One viewer's signed tab and note controls. */
type Viewer = Awaited<ReturnType<typeof open>>;

/** Compiles the shipped source and serves it with an empty database. */
async function exercise(visit: (alice: Viewer, bob: Viewer) => Promise<void>) {
  const dir = await Deno.makeTempDir();
  try {
    await build(
      join(workspace, "patterns-row/apps/shared-note/main.tsx"),
      dir,
      "127.0.0.1:0",
      undefined,
      true,
      undefined,
      "rust",
    );
    await withShell([
      "runtime/row-client/integration/source-shell.ts",
      "--cache-assets",
      join(dir, "server.json"),
    ], (host) =>
      chrome(async (page) => {
        const peer = await page.context().browser()!.newPage();
        const errors: string[] = [];
        const origin = "http://" + host + "/?viewer=";
        try {
          const [alice, bob] = await Promise.all([
            open(page, origin + "0", errors),
            open(peer, origin + "1", errors),
          ]);
          expect(alice.identity).not.toBe(bob.identity);
          await visit(alice, bob);
          await Promise.all([page.close(), peer.close()]);
          expect(errors).toEqual([]);
        } catch (error) {
          console.error(errors);
          for (const tab of [page, peer]) {
            if (!tab.isClosed()) {
              console.error(await tab.locator("main").allInnerTexts());
            }
          }
          throw error;
        }
      }, ["--disable-updater-scheduler"]), {
      ROW_FIXTURE_SERVER: join(
        workspace,
        "runtime/core/target/debug/commonfabric-row-server",
      ),
    });
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

describe("shared-note", { ignore: unitOnly }, () => {
  it("shares Markdown edits and a discussion live and across both reloads", async () => {
    await exercise(async (alice, bob) => {
      const title = "Garden plans";
      const markdown = "## Herbs\n\nBring **basil**";
      const revision = "## Herbs\n\nPlease bring **basil** and *mint*";
      const viewers = [alice, bob];
      for (const viewer of viewers) {
        expect(await viewer.title.inputValue()).toBe("Untitled note");
        expect(await viewer.content.inputValue()).toBe("");
      }
      await bob.button("Preview").click();
      await bob.button("Hide preview").waitFor();
      expect(await alice.page.locator("cf-markdown").count()).toBe(0);
      await alice.button("Preview").click();
      await alice.title.selectText();
      await alice.title.pressSequentially(title);
      await alice.title.blur();
      await alice.content.pressSequentially(markdown, { delay: 15 });
      await bob.page.locator("cf-markdown strong").filter({ hasText: "basil" })
        .waitFor();
      expect(await bob.page.locator("cf-markdown h2").innerText()).toBe(
        "Herbs",
      );
      expect(await bob.title.inputValue()).toBe(title);
      expect(await alice.content.inputValue()).toBe(markdown);
      expect(await bob.content.inputValue()).toBe(markdown);
      await bob.button("Hide preview").click();
      await bob.content.press("Control+End");
      await bob.content.press("Home");
      await bob.content.press("Delete");
      await bob.content.pressSequentially("Please b");
      await bob.content.press("End");
      await bob.content.pressSequentially(" and *mint*");
      await alice.page.locator("cf-markdown em").filter({ hasText: "mint" })
        .waitFor();
      expect(await alice.content.inputValue()).toBe(revision);
      await alice.button("Hide preview").click();
      for (const viewer of viewers) {
        expect(await viewer.content.inputValue()).toBe(revision);
      }

      const quote = "bring **basil**";
      const comment = "How many plants?";
      const reply = "Two of each.";
      await alice.input("Display name").fill("Alice");
      await bob.input("Display name").fill("Bob");
      await alice.input("Quote").pressSequentially(quote);
      await alice.textarea("Comment").pressSequentially(comment);
      await bob.textarea("Comment").fill("Private draft");
      await alice.click("Post comment");

      /** Checks attribution and the signed viewer’s right to delete. */
      async function checkComment(viewer: Viewer) {
        const thread = viewer.page.locator("article");
        await thread.getByText(comment, exact).waitFor();
        expect(await thread.locator("blockquote").innerText()).toBe(quote);
        await thread.getByText("Alice", exact).waitFor();
        expect(await viewer.button("Delete").count()).toBe(
          viewer === alice ? 1 : 0,
        );
      }

      for (const viewer of viewers) await checkComment(viewer);
      expect(await alice.textarea("Comment").inputValue()).toBe("");
      expect(await alice.input("Quote").inputValue()).toBe("");
      expect(await bob.textarea("Comment").inputValue()).toBe("Private draft");
      await bob.button("Reply").click();
      await bob.textarea("Reply").pressSequentially(reply);
      expect(await alice.textarea("Reply").count()).toBe(0);
      await bob.click("Post reply");

      /** Requires both the reply and its author in the thread. */
      async function checkReply(viewer: Viewer) {
        const thread = viewer.page.locator("article");
        await thread.getByText(reply, exact).waitFor();
        await thread.getByText("Bob", exact).waitFor();
      }

      for (const viewer of viewers) await checkReply(viewer);
      await alice.click("Resolve");
      await bob.page.getByText("Resolved", exact).waitFor();

      await Promise.all(viewers.map((viewer) => viewer.reload()));
      for (const viewer of viewers) {
        expect(await viewer.textarea("Comment").inputValue()).toBe("");
        await checkComment(viewer);
        await checkReply(viewer);
        await viewer.page.getByText("Resolved", exact).waitFor();
        expect(await viewer.input("Display name").inputValue()).toBe(
          viewer === alice ? "Alice" : "Bob",
        );
        expect(await viewer.title.inputValue()).toBe(title);
        expect(await viewer.content.inputValue()).toBe(revision);
      }
      await alice.page.setViewportSize({ width: 390, height: 844 });
      const editor = await alice.page.locator("section").boundingBox();
      const discussion = await alice.page.locator("aside").boundingBox();
      expect(discussion!.y).toBeGreaterThanOrEqual(editor!.y + editor!.height);
      expect(discussion!.x + discussion!.width).toBeLessThanOrEqual(390);
      await bob.click("Reopen");
      await alice.button("Resolve").waitFor();
      const another = "Any other herbs?";
      await bob.textarea("Comment").fill(another);
      await bob.click("Post comment");
      await alice.page.locator("article").getByText(another, exact).waitFor();
      expect(await alice.page.locator("blockquote").count()).toBe(1);
      await alice.button("Show replies").click();
      await alice.page.locator("article").filter({ hasText: comment })
        .getByText(reply, exact).waitFor();
      await alice.click("Delete");
      for (const viewer of viewers) {
        await viewer.page.locator("article").filter({ hasText: comment })
          .waitFor({ state: "detached" });
        await viewer.page.locator("article").getByText(another, exact)
          .waitFor();
        expect(await viewer.page.getByText(reply, exact).count()).toBe(0);
      }
    });
  });
});
