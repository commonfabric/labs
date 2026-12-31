/** Drives a single native note installation from two signed Chrome sessions. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { provision } from "../demo/serve.ts";
import type { SessionSigners } from "../demo/session.ts";
import { commitGesture } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import { testBinDir } from "../scripts/native-fixture.ts";
import {
  authenticateSocket,
  sessionSocket,
  signSocketInvocation,
} from "../src/host/transport.ts";
import { didFromDigest, parseDid } from "../src/identity/mod.ts";
import { decodeSigned } from "../src/trusted/interaction.ts";
import {
  decodeClientMessage,
  decodeResolution,
  decodeServerMessage,
  decodeTextEdit,
  type EditorRequest,
  encodeMessage,
  encodeResolution,
  spaceArguments,
  spaceVerbs,
  type TextEdit,
  textHandler,
} from "../src/protocol/mod.ts";
import { checkAuthor, chrome, root, unitOnly, withShell } from "./browser.ts";

import { receive } from "./directory.ts";

const workspace = fromFileUrl(root);
const server = () =>
  join(
    testBinDir(),
    "commonfabric-row-server",
  );
const exact = { exact: true };

/** Tracks each document's connection and all outcomes across navigation. */
async function open(page: Page, url: string, errors: string[]) {
  await page.addInitScript(controlWire);
  const edits: TextEdit[] = [];
  /** The handler of each event that reached the socket. */
  const handlers: (number | string)[] = [];
  let publication: EditorRequest | undefined;
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("websocket", (socket) => {
    socket.on("socketerror", (error) => errors.push(String(error)));
    socket.on("framesent", ({ payload }) => {
      if (typeof payload === "string") return;
      if (payload[5] === 41) {
        const event = decodeSigned(new Uint8Array(payload));
        if (event.kind === "event") handlers.push(event.target.handler);
        if (event.kind === "event" && event.target.handler === textHandler) {
          edits.push(decodeTextEdit(event.arguments));
        }
        return;
      }
      const message = decodeClientMessage(new Uint8Array(payload));
      if (message.kind === "event") handlers.push(message.handler);
      if (message.kind === "event" && message.handler === textHandler) {
        edits.push(decodeTextEdit(message.arguments));
      }
      if (message.kind === "editor" && message.action === "publish") {
        publication = message;
      }
    });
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
    await page.locator("cf-code-editor[data-version] textarea").waitFor();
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
    content: page.locator("cf-code-editor textarea"),
    edits,
    handlers,
    get publication() {
      return publication;
    },
    get socket() {
      return connection.socket;
    },
    hold: () =>
      page.evaluate(() => {
        document.dispatchEvent(new Event("hold-events"));
      }),
    release: () =>
      page.evaluate(() => {
        document.dispatchEvent(new Event("release-events"));
      }),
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

/** Delays outgoing events at the real socket while peer edits keep arriving. */
function controlWire() {
  globalThis.WebSocket = class extends WebSocket {
    #held: Uint8Array<ArrayBuffer>[] | undefined;

    constructor(...args: ConstructorParameters<typeof WebSocket>) {
      super(...args);
      document.addEventListener("hold-events", () => {
        this.#held = [];
      });
      document.addEventListener("release-events", () => {
        for (const bytes of this.#held ?? []) super.send(bytes);
        this.#held = undefined;
        delete document.documentElement.dataset.held;
      });
      document.addEventListener("publish", (event) => {
        if (event instanceof CustomEvent) {
          super.send(new Uint8Array(event.detail));
        }
      });
    }

    override send(data: Parameters<WebSocket["send"]>[0]) {
      // Let session-only selection refreshes through after the edit.
      if (
        this.#held?.length === 0 && data instanceof Uint8Array &&
        (data[5] === 3 || data[5] === 41)
      ) {
        this.#held.push(
          new Uint8Array(data.buffer, data.byteOffset, data.byteLength).slice(),
        );
        document.documentElement.dataset.held = String(this.#held.length);
        return;
      }
      super.send(data);
    }
  };
}

/**
 * Keeps the store of a page busy with one transaction, so that no later write
 * ends. The returned function lets the writes go on.
 */
async function occupyStore({ page }: Viewer) {
  await page.evaluate(() =>
    new Promise<void>((resolve, reject) => {
      const open = indexedDB.open("cf.row");
      open.onerror = () => reject(open.error);
      open.onsuccess = () => {
        const store = open.result.transaction("records", "readwrite")
          .objectStore("records");
        let busy = true;
        document.addEventListener("free-store", () => {
          busy = false;
          open.result.close();
        }, { once: true });
        const wait = () => {
          if (busy) store.get("busy").onsuccess = wait;
        };
        wait();
        resolve();
      };
    })
  );
  return () =>
    page.evaluate(() => {
      document.dispatchEvent(new Event("free-store"));
    });
}

/** Signs an actual directory revocation as the space owner. */
async function revoke(url: string, space: string, signers: SessionSigners) {
  const { identity, keys: [key, writer] } = signers;
  const socket = await sessionSocket(url, identity);
  const closed = Promise.withResolvers<void>();
  socket.onclose = () => closed.resolve();
  try {
    await authenticateSocket(socket, { identity, key });
    const did = didFromDigest(Uint8Array.fromHex(space));
    socket.send(encodeResolution({
      kind: "resolve",
      coordinates: true,
      requestId: 1,
      address: `cf://${new URL(url).host}/${did}/~space`,
    }));
    const resolved = decodeResolution(await receive(socket));
    if (resolved.kind !== "resolved" || resolved.result.kind !== "found") {
      throw new Error("Cannot resolve space instance");
    }
    const verbId = spaceVerbs.revoke;
    const args = spaceArguments(
      new Map([[1, { kind: "bytes", value: parseDid(writer.did)! }]]),
    );
    socket.send(
      await signSocketInvocation(socket, {
        kind: "event",
        space,
        instance: resolved.result.entity,
        handler: verbId,
        clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
        createdAtMs: Date.now(),
        arguments: args,
        sessionValues: new Uint8Array(),
        dependencies: [],
      }, "terminal"),
    );
    const reply = decodeServerMessage(await receive(socket));
    if (reply.kind !== "frame" || reply.outcomes[0]?.kind !== "committed") {
      throw new Error("Writer revocation failed");
    }
  } finally {
    socket.close();
    await closed.promise;
  }
}

/** Opens two signed Chrome sessions using one directory, including across restarts. */
async function direct(
  dir: string,
  visit: (
    alice: Viewer,
    bob: Viewer,
    remove: () => Promise<void>,
  ) => Promise<void>,
) {
  await using resources = new AsyncDisposableStack();
  const { child, ids: [space], signers } = await provision(
    resources,
    [{ dir }],
    dir,
    server(),
  );
  await chrome(async (page) => {
    const errors: string[] = [];
    const peer = await page.context().browser()!.newPage();
    const origin = child.native;
    async function connect(tab: Page, viewer: number) {
      const seed = (await Deno.readFile(join(dir, `viewer-${viewer}.seed`)))
        .toHex();
      await tab.addInitScript(({ origin, value }) => {
        if (location.origin === origin) {
          sessionStorage.setItem("row-fixture", value);
        }
      }, {
        origin,
        value: JSON.stringify({ seed, identity: signers.identity, space }),
      });
      return await open(tab, origin + "/?viewer=" + viewer, errors);
    }
    try {
      const [alice, bob] = await Promise.all([
        connect(page, 0),
        connect(peer, 1),
      ]);
      await visit(alice, bob, () => revoke(origin, space, signers));
      await Promise.all([page.close(), peer.close()]);
      expect(errors).toEqual([]);
    } catch (error) {
      console.error(errors);
      throw error;
    }
  }, ["--disable-updater-scheduler"]);
}

/** Checks the actual displayed selection in UTF-16 code units. */
async function select(viewer: Viewer, from: number, to = from) {
  await viewer.content.evaluate((node, { from, to }) => {
    if (!(node instanceof HTMLTextAreaElement)) {
      throw new TypeError("Expected a textarea");
    }
    node.focus();
    node.setSelectionRange(from, to);
  }, { from, to });
}

/** Waits for an authoritative version and compares the editor's rendered text. */
async function confirmed(viewer: Viewer, version: number, text: string) {
  await viewer.page.locator(
    `cf-code-editor[data-version="${version}"][data-pending=false]`,
  ).waitFor();
  expect(await viewer.content.inputValue()).toBe(text);
}

/** Requires the highlighted range and the thread excerpt to agree with the document. */
async function highlight(viewer: Viewer, from: number, text: string) {
  const to = from + text.length;
  const mark = viewer.page.locator(
    `cf-code-editor mark[data-from="${from}"][data-to="${to}"]`,
  );
  await mark.waitFor({ state: "attached" });
  expect(await mark.textContent()).toBe(text);
  if (text) {
    expect(await mark.isVisible()).toBe(true);
    await viewer.page.locator("article blockquote").filter({ hasText: text })
      .waitFor();
  }
}

/** Selects the signed sibling's current caret or selection. */
function caret(viewer: Viewer, peer: Viewer, from: number, to = from) {
  const principal = parseDid(peer.identity)!.toHex();
  return viewer.page.locator(
    `cf-code-editor [data-caret="${principal}"][data-from="${from}"][data-to="${to}"]`,
  );
}

/** Builds the shipped note using the native compiler and real browser Wasm. */
async function install(dir: string) {
  await build(
    join(workspace, "patterns/apps/shared-note/main.tsx"),
    dir,
    "127.0.0.1:0",
    undefined,
    true,
  );
}

/** Compiles the shipped source and serves it with an empty database. */
async function exercise(
  visit: (alice: Viewer, bob: Viewer, errors: string[]) => Promise<void>,
) {
  const dir = await Deno.makeTempDir();
  try {
    await install(dir);
    await withShell([
      "runtime/client/integration/source-shell.ts",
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
          await visit(alice, bob, errors);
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
      ROW_FIXTURE_SERVER: server(),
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
      await select(bob, markdown.indexOf("Bring"));
      await bob.content.press("Delete");
      await bob.content.pressSequentially("Please b");
      await select(bob, (await bob.content.inputValue()).length);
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
        await checkAuthor(
          thread,
          "Comment posted by",
          "Alice",
          alice,
          viewer,
        );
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
        await checkAuthor(thread, "Reply posted by", "Bob", bob, viewer);
      }

      for (const viewer of viewers) await checkReply(viewer);
      await alice.hold();
      await commitGesture(alice.socket, async () => {
        await alice.button("Resolve").click();
        await alice.page.locator("html[data-held='1']").waitFor({
          state: "attached",
        });
        const preview = alice.page.getByText("Resolved", exact);
        await preview.waitFor();
        expect(await preview.getAttribute("aria-busy")).toBe("true");
        expect(await bob.page.getByText("Resolved", exact).count()).toBe(0);
        await bob.button("Resolve").waitFor();
        await alice.release();
      });
      await alice.page.getByText("Resolved", exact).and(
        alice.page.locator("span:not([aria-busy])"),
      ).waitFor();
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
      const editor = await alice.page.locator("section:has(cf-code-editor)")
        .boundingBox();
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

      // Reload after the shell has persisted an edit but before the
      // server sees its event. The original retry ID must settle once.
      const version = Number(
        await alice.page.locator("cf-code-editor")
          .getAttribute("data-version"),
      );
      await select(alice, revision.length);
      await alice.hold();
      await alice.content.press("!");
      await alice.page.locator("html[data-held='1']").waitFor({
        state: "attached",
      });
      await alice.reload();
      for (const viewer of viewers) {
        await confirmed(viewer, version + 1, revision + "!");
      }
    });
  });

  it("sends an edit and a press only once they are stored, in their order", async () => {
    await exercise(async (alice, bob, errors) => {
      const viewers = [alice, bob];
      const { page } = alice;
      const held = page.locator("html[data-held='1']");
      const pending = page.locator("cf-code-editor[data-pending=true]");
      const both = (version: number, text: string) =>
        Promise.all(viewers.map((viewer) => confirmed(viewer, version, text)));
      await alice.content.press("a");
      await both(1, "a");
      await alice.textarea("Comment").fill("How many?");
      await alice.click("Post comment");
      await bob.button("Resolve").waitFor();

      // The next page sends what this one stored.
      let free = await occupyStore(alice);
      await alice.hold();
      await select(alice, 1);
      await alice.content.press("b");
      await pending.waitFor();
      expect(await held.count()).toBe(0);
      await free();
      await held.waitFor({ state: "attached" });
      await alice.reload();
      await both(2, "ab");

      free = await occupyStore(alice);
      await alice.hold();
      await alice.button("Resolve").click();
      await page.getByText("Resolved", exact).waitFor();
      expect(await held.count()).toBe(0);
      await free();
      await held.waitFor({ state: "attached" });
      await alice.reload();
      for (const viewer of viewers) await viewer.button("Reopen").waitFor();

      // A press does not overtake the edit before it.
      free = await occupyStore(alice);
      const sent = alice.handlers.length;
      await select(alice, 2);
      await alice.content.press("c");
      await pending.waitFor();
      await alice.button("Reopen").click();
      await page.getByText("Open", exact).waitFor();
      expect(alice.handlers.length).toBe(sent);
      await free();
      await both(3, "abc");
      await bob.button("Resolve").waitFor();
      const [first, second, ...rest] = alice.handlers.slice(sent);
      expect(first).toBe(textHandler);
      expect(second).not.toBe(textHandler);
      expect(rest).toEqual([]);

      // A page that closes before the store answers sends what waits.
      await occupyStore(alice);
      await select(alice, 3);
      await alice.content.press("d");
      await pending.waitFor();
      expect(alice.handlers.length).toBe(sent + 2);
      await alice.reload();
      await both(4, "abcd");

      // Without a store, the page reports it and still sends.
      await page.evaluate(() => {
        IDBFactory.prototype.open = () => {
          throw new Error("No store");
        };
      });
      await select(alice, 4);
      await alice.content.press("e");
      await both(5, "abcde");
      await page.evaluate(() => {});
      expect(errors.splice(0).join("\n")).toContain(
        "Could not save unconfirmed actions",
      );
    });
  });

  it("maps concurrent typing, selected passages and carets through restart and revocation", async () => {
    const dir = await Deno.makeTempDir();
    try {
      await install(dir);
      let version = 0;
      let text = "";
      await direct(dir, async (alice, bob) => {
        const viewers = [alice, bob];
        const synced = () =>
          Promise.all(viewers.map((v) => confirmed(v, version, text)));
        await synced();
        await alice.input("Display name").fill("Alice");
        await alice.input("Display name").blur();
        await bob.input("Display name").fill("Bob");
        await bob.input("Display name").blur();
        await alice.page.locator("[data-peer]").filter({ hasText: "Bob" })
          .waitFor();
        await bob.page.locator("[data-peer]").filter({ hasText: "Alice" })
          .waitFor();

        // Delay Bob by a generated number of committed edits, first at
        // the same offset, then on opposite ends of the document.
        for (const word of ["tea", "cake"]) {
          await select(bob, text.length);
          await bob.hold();
          const base = version;
          await bob.content.pressSequentially(word);
          await bob.page.locator("html[data-held='1']").waitFor({
            state: "attached",
          });
          expect(await bob.content.inputValue()).toBe(text + word);
          await select(alice, 0);
          const count = (base * 3 + 1) % 5 + 1;
          for (let i = 0; i < count; i++) {
            await alice.content.press("X");
            text = "X" + text;
            await confirmed(alice, ++version, text);
          }
          await bob.page.locator(
            `cf-code-editor[data-version="${version}"][data-pending=true]`,
          ).waitFor();
          expect(await bob.content.inputValue()).toBe(text + word);
          await bob.release();
          text += word;
          version += 2;
          await synced();
          expect(bob.edits.at(-2)?.base).toBe(BigInt(base));
          expect(bob.edits.at(-1)?.base).toBe(BigInt(version - 1));
          await caret(alice, bob, text.length).waitFor();
          if (base) await caret(bob, alice, count).waitFor();
        }

        // The browser produces interim composition text, then commits once.
        await select(bob, 0);
        const sent = bob.edits.length;
        await bob.content.evaluate((node) => {
          if (!(node instanceof HTMLTextAreaElement)) {
            throw new TypeError("Expected textarea");
          }
          const base = node.value;
          node.dispatchEvent(new CompositionEvent("compositionstart"));
          for (const syllable of ["あ", "朝"]) {
            node.value = syllable + base;
            node.setSelectionRange(1, 1);
            node.dispatchEvent(new InputEvent("input", { isComposing: true }));
          }
          node.dispatchEvent(
            new CompositionEvent("compositionend", { data: "朝" }),
          );
        });
        text = "朝" + text;
        version++;
        await synced();
        expect(bob.edits.length).toBe(sent + 1);
        expect(bob.edits.at(-1)?.changes).toEqual([{
          from: 0,
          to: 0,
          insert: "朝",
        }]);

        const start = text.indexOf("tea");
        await select(bob, 0);
        await bob.hold();
        await bob.content.press("Y");
        await bob.page.locator("html[data-held='1']").waitFor({
          state: "attached",
        });
        await select(alice, start, start + 3);
        await alice.page.getByText("Comment on selection", exact).waitFor();
        await caret(bob, alice, start + 1, start + 4).waitFor();
        await alice.textarea("Comment").fill("Brew now?");
        await bob.release();
        text = "Y" + text;
        version++;
        await synced();
        await alice.click("Post comment");
        for (const viewer of viewers) await highlight(viewer, start + 1, "tea");

        // Check both sides of the range and the visible mapping of an
        // unconfirmed insertion. A deletion shifts the anchors back again.
        await select(bob, 0);
        await bob.hold();
        await bob.content.press("Z");
        await highlight(bob, start + 2, "tea");
        await select(bob, start + 2, start + 5);
        await bob.page.getByText("Syncing selection…", exact).waitFor();
        await bob.release();
        await bob.page.getByText("Comment on selection", exact).waitFor();
        text = "Z" + text;
        version++;
        await synced();
        for (const viewer of viewers) await highlight(viewer, start + 2, "tea");
        for (
          const [at, key, passage] of [
            [0, "Delete", "tea"],
            [start + 1, "A", "Atea"],
            [start + 3, "B", "AtBea"],
            [start + 6, "C", "AtBea"],
          ] as const
        ) {
          await select(bob, at);
          await bob.content.press(key);
          text = text.slice(0, at) +
            (key === "Delete" ? text.slice(at + 1) : key + text.slice(at));
          version++;
          await synced();
          for (const viewer of viewers) {
            await highlight(viewer, start + 1, passage);
          }
        }

        // A malformed position removes Bob from the room. Neither editor
        // depends on successful presence admission to keep editing.
        await caret(alice, bob, start + 7).waitFor();
        const publication = bob.publication;
        if (publication?.action !== "publish") {
          throw new Error("Missing peer publication");
        }
        const invalid = encodeMessage({ ...publication, to: text.length + 1 });
        await bob.page.evaluate((bytes) => {
          document.dispatchEvent(new CustomEvent("publish", { detail: bytes }));
        }, Array.from(invalid));
        for (const viewer of viewers) {
          await viewer.page.locator("[data-peer]").waitFor({
            state: "detached",
          });
          await select(viewer, text.length);
          await viewer.content.press("!");
          text += "!";
          version++;
          await synced();
          expect(await viewer.page.locator("[data-caret]").count()).toBe(0);
        }
      });

      // Reopen the same SQLite directory in a new native server process.
      await direct(dir, async (alice, bob, remove) => {
        const start = text.indexOf("AtBea");
        for (const viewer of [alice, bob]) {
          await confirmed(viewer, version, text);
          await highlight(viewer, start, "AtBea");
          await viewer.page.getByText("Brew now?", exact).waitFor();
        }
        await select(alice, start, start + 5);
        await caret(bob, alice, start, start + 5).waitFor();
        await alice.content.press("Backspace");
        text = text.slice(0, start) + text.slice(start + 5);
        version++;
        for (const viewer of [alice, bob]) {
          await confirmed(viewer, version, text);
          await highlight(viewer, start, "");
        }
        await select(bob, 1);
        await caret(alice, bob, 1).waitFor();
        await caret(bob, alice, start).waitFor();
        await remove();
        for (const viewer of [alice, bob]) {
          await viewer.page.locator("[data-peer]").waitFor({
            state: "detached",
          });
          expect(await viewer.page.locator("[data-caret]").count()).toBe(0);
        }
        expect(bob.socket.isClosed()).toBe(true);

        // Changing membership retires the directory's live engine. Rejoin
        // as the owner and make sure new edits and carets stay private.
        await alice.reload();
        await confirmed(alice, version, text);
        await select(alice, text.length);
        await alice.content.press("?");
        await confirmed(alice, version + 1, text + "?");
        for (const viewer of [alice, bob]) {
          expect(await viewer.page.locator("[data-peer]").count()).toBe(0);
          expect(await viewer.page.locator("[data-caret]").count()).toBe(0);
        }
      });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
