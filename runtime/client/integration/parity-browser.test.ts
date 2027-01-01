/** Drives the carried row patterns with two signed Chrome sessions per plan. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { compile, install, tools } from "../bench/bench-install.ts";
import { commitGesture } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import { testBinDir } from "../scripts/native-fixture.ts";
import type { SeedRow } from "../scripts/fabrichat-browser.ts";
import { decodeServerMessage } from "../src/protocol/mod.ts";
import {
  bindFixture,
  checkAuthor,
  chrome,
  root,
  run,
  unitOnly,
  withShell,
} from "./browser.ts";

const workspace = fromFileUrl(root);
const exact = { exact: true };

/** Each navigation binds gestures to the new document's live connection. */
async function open(
  page: Page,
  url: string,
  errors: string[],
  credentials?: string,
) {
  if (credentials) await bindFixture(page, url, credentials);
  const frames: Uint8Array[] = [];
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
      const bytes = new Uint8Array(payload);
      frames.push(bytes);
      const message = decodeServerMessage(bytes);
      if (message.kind === "frame") {
        for (const outcome of message.outcomes) {
          if (outcome.kind !== "committed") {
            errors.push(Deno.inspect(outcome));
          }
        }
      }
    });
  });

  /** Includes the prefilled delivery in the same record as live frames. */
  async function navigate(reload: boolean) {
    const [socket, response] = await Promise.all([
      page.waitForEvent("websocket"),
      reload ? page.reload() : page.goto(url),
    ]);
    expect(response?.status()).toBe(200);
    if (!credentials) {
      await page.locator("body[data-ready=true]").waitFor();
      const first = JSON.parse((await page.locator("#first").textContent())!);
      frames.push(Uint8Array.fromBase64(first.state.first));
    }
    const identity = await page.getByLabel("Development identity").inputValue();
    return { socket, identity };
  }

  let { socket, identity } = await navigate(false);
  const commit = (action: () => Promise<void>) => commitGesture(socket, action);
  return {
    page,
    identity,
    frames,
    commit,
    input: (label: string) =>
      page.locator(`cf-input[aria-label="${label}"] input`),
    click: (name: string) =>
      commit(() => page.getByRole("button", { name, exact: true }).click()),
    async reload() {
      const next = await navigate(true);
      expect(next.identity).toBe(identity);
      socket = next.socket;
    },
  };
}

type Viewer = Awaited<ReturnType<typeof open>>;

/** Compiles the shipped entry and serves its own temporary native database. */
async function exercise(
  entry: string,
  rows: SeedRow[],
  visit: (alice: Viewer, bob: Viewer) => Promise<void>,
) {
  const dir = await Deno.makeTempDir();
  try {
    const seed = join(dir, "seed.json");
    await Deno.writeTextFile(seed, JSON.stringify({ rows }));
    await build(
      join(workspace, "patterns", entry),
      dir,
      "127.0.0.1:0",
      seed,
      true,
    );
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
        testBinDir(),
        "commonfabric-row-server",
      ),
    });
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** Checks both byte alignments of a string inside a binary delivery. */
function contains(frame: Uint8Array, value: string) {
  return ["utf-8", "utf-16le", "utf-16be"].some((encoding) =>
    [0, 1].some((offset) =>
      new TextDecoder(encoding).decode(frame.subarray(offset)).includes(value)
    )
  );
}

describe("parity-browser", { ignore: unitOnly }, () => {
  /** Exercises a fresh poll so each typing speed submits the same title. */
  async function lunchPoll(delay: number) {
    const dir = await Deno.makeTempDir();
    try {
      const bin = testBinDir();
      const system = join(workspace, "patterns/system");
      const assets = await tools(dir, bin);
      const app = await compile(
        join(dir, "poll"),
        bin,
        join(workspace, "patterns/apps/lunch-poll/main.tsx"),
      );
      const home = await compile(
        join(dir, "home"),
        bin,
        join(system, "home/main.tsx"),
      );
      const profile = await compile(
        join(dir, "profile"),
        bin,
        join(system, "profile/main.tsx"),
      );
      const space = await install(
        join(dir, "test"),
        join(bin, "commonfabric-row-server"),
        0,
        assets,
        app,
        [],
        2,
        home,
        profile,
      );
      await space.seed((url) =>
        chrome(async (page) => {
          const peer = await page.context().browser()!.newPage();
          const errors: string[] = [];
          const [alice, bob] = await Promise.all([page, peer].map((tab, i) =>
            open(tab, url + "/?viewer=" + i, errors, space.credentials(i))
          ));
          expect(alice.identity).not.toBe(bob.identity);
          const viewers = [alice, bob];
          for (const viewer of viewers) {
            await viewer.page.getByRole("heading", {
              name: "Where should we eat?",
            }).waitFor();
            await viewer.click("Join poll");
            await viewer.page.getByText("Claim host", exact).waitFor();
          }
          const input = alice.input("Option title");
          for (const choice of ["Soup", "Rice"]) {
            await input.fill(choice);
            await alice.commit(() =>
              input.press("Enter")
            );
            // A draft update can have its own receipt. Wait for the option
            // on the other connection before entering another title or reloading.
            await bob.page.getByRole("heading", {
              name: choice,
              exact: true,
            }).waitFor();
          }
          for (const viewer of viewers) {
            await viewer.reload();
            await viewer.page.getByRole("heading", {
              name: "Rice",
              exact: true,
            }).waitFor();
            expect(await viewer.page.locator("article h2").allTextContents())
              .toEqual(["Soup", "Rice"]);
          }
          await input.pressSequentially("Noodles", { delay });
          expect(await input.inputValue()).toBe("Noodles");
          await alice.commit(() => input.press("Enter"));
          const tally = (viewer: Viewer, green: number) =>
            viewer.page.getByText(
              `Noodles: ${green} green, 0 yellow, 0 red`,
              exact,
            ).waitFor();
          for (const viewer of viewers) await tally(viewer, 0);
          expect(await input.inputValue()).toBe("");
          const option = bob.page.locator("article").filter({
            has: bob.page.getByRole("heading", {
              name: "Noodles",
              exact: true,
            }),
          });
          await bob.commit(() =>
            option.getByRole("button", { name: "green" }).click()
          );
          for (const viewer of viewers) await tally(viewer, 1);
          for (const viewer of viewers) {
            await viewer.reload();
            await tally(viewer, 1);
            await viewer.page.getByText("Soup: 0 green, 0 yellow, 0 red", exact)
              .waitFor();
          }
          await option.getByRole("button", { name: "green", pressed: true })
            .waitFor();

          // The host edits the option that already holds a vote.
          const card = alice.page.locator("article").filter({
            has: alice.page.getByRole("heading", {
              name: "Noodles",
              exact: true,
            }),
          });
          await alice.commit(() =>
            card.getByRole("button", { name: "Manage option" }).click()
          );
          const title = alice.input("Edit option title");
          await title.fill("Udon");
          await alice.commit(() => title.press("Enter"));
          for (const viewer of viewers) {
            await viewer.page.getByText("Udon: 1 green, 0 yellow, 0 red", exact)
              .waitFor();
          }
          await alice.click("Reset votes");
          await alice.click("Confirm reset");
          for (const viewer of viewers) {
            await viewer.page.getByText("Udon: 0 green, 0 yellow, 0 red", exact)
              .waitFor();
          }
          const renamed = bob.page.locator("article").filter({
            has: bob.page.getByRole("heading", { name: "Udon", exact: true }),
          });
          for (const name of ["yellow", "red"]) {
            await bob.commit(() =>
              renamed.getByRole("button", { name }).click()
            );
            await renamed.getByRole("button", { name, pressed: true })
              .waitFor();
            expect(
              await renamed.getByRole("button", { pressed: true }).count(),
            ).toBe(1);
          }
          expect(
            await alice.page.getByRole("button", { name: "Confirm reset" })
              .count(),
          ).toBe(0);
          await alice.commit(() =>
            alice.page.locator("article").filter({
              has: alice.page.getByRole("heading", {
                name: "Udon",
                exact: true,
              }),
            }).getByRole("button", { name: "Manage option" }).click()
          );
          await alice.click("Confirm removal · Udon");
          await bob.page.getByRole("heading", { name: "Udon", exact: true })
            .waitFor({
              state: "detached",
            });
          expect(await bob.page.locator("article h2").allTextContents())
            .toEqual(["Soup", "Rice"]);
          await Promise.all([page.close(), peer.close()]);
          expect(errors).toEqual([]);
        })
      );
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  }

  it("shares a new Lunch Poll option and keeps the second viewer's vote across reload", () =>
    lunchPoll(0));

  it("submits the complete Lunch Poll title at 15 ms per keystroke", () =>
    lunchPoll(15));

  it("shows a newly filed Topics discussion and its reply live and after reload", async () => {
    await exercise("apps/topics/ui.tsx", [], async (alice, bob) => {
      const viewers = [alice, bob];
      for (const { page } of viewers) {
        await page.getByRole("heading", { name: "Topics" }).waitFor();
        await page.getByText("0 filed", exact).waitFor();
      }
      await alice.page.getByText("New Topic", exact).click();
      await alice.input("Display name").fill("Alice");
      await alice.input("Title").fill("Seed exchange");
      await alice.input("Body").fill("Which seeds should we bring?");
      await alice.click("File Topic");

      // The selected topic belongs to the session, so reopen it after reload.
      const read = async (viewer: Viewer) => {
        const { page } = viewer;
        await page.getByText("1 filed", exact).waitFor();
        await viewer.commit(() =>
          page.locator("aside").getByRole("button", {
            name: /#1 Seed exchange/,
          }).click()
        );
        const article = page.locator("article");
        await article.getByText("Which seeds should we bring?", exact)
          .waitFor();
        await checkAuthor(article, "Filed by", "Alice", alice, viewer);
      };
      for (const viewer of viewers) await read(viewer);
      await bob.input("Display name").fill("Bob");
      await bob.input("Comment").fill("I can bring basil.");
      await bob.click("Post Comment");
      const reply = async (viewer: Viewer) => {
        const comments = viewer.page.locator("article ol li");
        await comments.getByText("I can bring basil.", exact).waitFor();
        await checkAuthor(comments, "Comment posted by", "Bob", bob, viewer);
      };
      for (const viewer of viewers) await reply(viewer);
      await alice.reload();
      await read(alice);
      await reply(alice);
    });
  });

  it("links, mentions, retitles and retracts from the Topics discussion", async () => {
    await exercise("apps/topics/ui.tsx", [], async (alice, bob) => {
      const file = async (title: string, total: number) => {
        await alice.input("Title").fill(title);
        await alice.click("File Topic");
        await bob.page.getByText(total + " filed", exact).waitFor();
      };
      const card = (viewer: Viewer, name: RegExp) =>
        viewer.commit(() =>
          viewer.page.locator("aside").getByRole("button", { name }).click()
        );
      const article = (viewer: Viewer) => viewer.page.locator("article");
      const inbound = (viewer: Viewer, name: string) =>
        article(viewer).getByRole("button", { name, exact: true });
      await alice.page.getByText("New Topic", exact).click();
      await alice.input("Display name").fill("Alice");
      await alice.input("Body").fill("One");
      await file("Alpha", 1);
      await alice.page.getByText("1 filed", exact).waitFor();
      expect(await alice.input("Title").inputValue()).toBe("");
      expect(await alice.input("Body").inputValue()).toBe("");
      await file("Beta", 2);
      await card(alice, /^#2 Beta/);
      await card(bob, /^#1 Alpha/);

      // The edge appears on its target and nowhere else.
      await alice.page.getByText("Mention a topic", exact).click();
      await alice.click("Mention #1 Alpha");
      await inbound(bob, "#2 Beta").waitFor();
      expect(await inbound(alice, "#1 Alpha").count()).toBe(0);
      await alice.page.getByText("Edit from the title and body fields above")
        .click();
      await alice.input("Title").fill("New beta");
      await alice.click("Update title");
      await inbound(bob, "#2 New beta").waitFor();
      await article(alice).getByText(
        "Title edited by You Nickname: Alice",
        exact,
      )
        .waitFor();
      await alice.input("Body").fill("Blue sky");
      await alice.click("Update body");
      await article(alice).getByText(
        /^Body edited by You Nickname: Alice at [0-9]+$/,
      )
        .waitFor();
      await article(alice).getByText("Blue sky", exact).waitFor();
      await bob.commit(() => inbound(bob, "#2 New beta").click());
      await article(bob).getByRole("heading", { name: "#2 New beta" })
        .waitFor();

      // Both members read the link and the comment from the same topic.
      await alice.input("Link URL").fill("https://example.org/one");
      await alice.click("Add link");
      const link = article(bob).getByText("https://example.org/one", exact);
      await link.waitFor();
      await alice.input("Comment").fill("First");
      await alice.click("Post Comment");
      const comment = article(bob).locator("ol").getByText("First", exact);
      await comment.waitFor();
      await article(alice).locator("ol").getByText("First", exact).waitFor();
      expect(await alice.input("Link URL").inputValue()).toBe("");
      expect(await alice.input("Comment").inputValue()).toBe("");
      await alice.click("Retract link");
      await link.waitFor({ state: "detached" });
      const retracted = (what: string) =>
        checkAuthor(
          article(bob).locator("small").filter({
            hasText: `${what} retracted by`,
          }).first(),
          `${what} retracted by`,
          "Alice",
          alice,
          bob,
        );
      await retracted("Link");
      await alice.click("Retract comment");
      await comment.waitFor({ state: "detached" });
      await retracted("Comment");
      await alice.click("Unmention #1");
      await card(bob, /^#1 Alpha/);
      await article(bob).getByRole("heading", { name: "#1 Alpha" }).waitFor();
      expect(await inbound(bob, "#2 New beta").count()).toBe(0);

      // A comment raises its topic above the one with older activity.
      const first = (viewer: Viewer) =>
        viewer.page.locator("aside li button").first();
      await first(alice).filter({ hasText: /^#2 New beta/ }).waitFor();
      // Activity times have a resolution of one second.
      await bob.page.waitForTimeout(1_100);
      await bob.input("Comment").fill("Newest");
      await bob.click("Post Comment");
      for (const viewer of [alice, bob]) {
        await first(viewer).filter({ hasText: "#1 Alpha · 1 comments" })
          .waitFor();
      }
    });
  });

  it("saves the visible draft on the first paired click without a dialog", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const bin = testBinDir();
      const patterns = join(workspace, "patterns");
      const assets = await tools(dir, bin);
      const app = await compile(
        join(dir, "save"),
        bin,
        join(patterns, "examples/cfc-authorized-save/main.tsx"),
        patterns,
      );
      const space = await install(
        join(dir, "test"),
        join(bin, "commonfabric-row-server"),
        0,
        assets,
        app,
        [],
        1,
      );
      await space.seed((url) =>
        chrome(async (page) => {
          const errors: string[] = [];
          const viewer = await open(
            page,
            url + "/?viewer=0",
            errors,
            space.credentials(0),
          );
          const draft = page.getByLabel("Draft title", exact);
          await viewer.commit(() => draft.fill("New title"));
          await page.locator('cf-button[aria-label="Trusted save title"]')
            .click();
          await page.getByRole("status", { name: "Saved title" })
            .filter({ hasText: "New title" }).waitFor();
          expect(await page.getByRole("dialog").count()).toBe(0);
          expect(errors).toEqual([]);
        })
      );
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });

  it("reauthorizes removal on an existing FabriChat message across a room upgrade", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const bin = testBinDir();
      const system = join(workspace, "patterns/system");
      const assets = await tools(dir, bin);
      // The installed byline can only be written by submit. Keep all
      // handlers and locked symbols, including the removal control.
      const prior = join(dir, "prior");
      await run("cp", ["-R", system, prior]);
      const rows = join(prior, "fabrichat/rows.tsx");
      const source = await Deno.readTextFile(rows);
      const earlier = source.replace(
        /type Posted<T> = AuthoredByCurrentUser<[\s\S]*?\n>;/,
        'type Posted<T> = AuthoredByCurrentUser<TrustedActionWrite<T, typeof submit, "Post", "FabriChat">>;',
      );
      expect(earlier).not.toBe(source);
      await Deno.writeTextFile(rows, earlier);
      const room = (name: string, root: string) =>
        compile(join(dir, name), bin, join(root, "fabrichat/main.tsx"), root);
      const space = await install(
        join(dir, "test"),
        join(bin, "commonfabric-row-server"),
        0,
        assets,
        await room("first", prior),
        [],
        2,
        await compile(join(dir, "home"), bin, join(system, "home/main.tsx")),
        await compile(
          join(dir, "profile"),
          bin,
          join(system, "profile/main.tsx"),
        ),
      );
      const text = "Keep the room and its history.";
      const errors: string[] = [];
      await space.seed((url) =>
        chrome(async (page) => {
          const author = await open(
            page,
            url + "/?viewer=0",
            errors,
            space.credentials(0),
          );
          const draft = page.locator("footer cf-textarea textarea");
          await author.commit(() => draft.fill(text));
          await author.click("Send");
          await page.locator("article").getByText(text, exact).waitFor();
        })
      );
      await space.upgrade(await room("second", system), 1n);
      await space.seed((url) =>
        chrome(async (page) => {
          const reader = await page.context().browser()!.newPage();
          const owner = await open(
            page,
            url + "/?viewer=0",
            errors,
            space.credentials(0),
          );
          const peer = await open(
            reader,
            url + "/?viewer=1",
            errors,
            space.credentials(1),
          );
          const article = reader.locator("article");
          await article.getByText(text, exact).waitFor();
          expect(await article.locator("strong").innerText()).toBe("Member 1");
          expect(
            await reader.getByRole("button", { name: "Obliterate" }).count(),
          ).toBe(0);
          await owner.click("Obliterate");
          await owner.click("Remove message and author details");
          await article.getByText("Message deleted", exact).waitFor();
          await peer.reload();
          await article.getByText("Message deleted", exact).waitFor();
          expect(await article.locator("strong").innerText()).toBe("");
          await reader.close();
        })
      );
      expect(errors).toEqual([]);
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });

  it("delivers a FabriChat message with a shared piece in an empty room", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const bin = testBinDir();
      const system = join(workspace, "patterns/system");
      const assets = await tools(dir, bin);
      const app = await compile(
        join(dir, "room"),
        bin,
        join(system, "fabrichat/main.tsx"),
        system,
      );
      const home = await compile(
        join(dir, "home"),
        bin,
        join(system, "home/main.tsx"),
      );
      const profile = await compile(
        join(dir, "profile"),
        bin,
        join(system, "profile/main.tsx"),
      );
      const piece = await compile(
        join(dir, "poll"),
        bin,
        join(system, "fabrichat/poll.fixture.tsx"),
      );
      const space = await install(
        join(dir, "test"),
        join(bin, "commonfabric-row-server"),
        0,
        assets,
        app,
        [],
        2,
        home,
        profile,
        piece,
      );
      await space.seed((url) =>
        chrome(async (page) => {
          const peer = await page.context().browser()!.newPage();
          const errors: string[] = [];
          const [alice, bob] = await Promise.all([page, peer].map((tab, i) =>
            open(tab, url + "/?viewer=" + i, errors, space.credentials(i))
          ));
          expect(alice.identity).not.toBe(bob.identity);
          const room = (page: Page) =>
            page.getByRole("heading", { name: "Design studio", exact: true })
              .waitFor();
          for (const [i, { page, identity }] of [alice, bob].entries()) {
            await page.getByRole("heading", { name: "FabriChat" }).waitFor();
            await page.locator("nav cf-principal").filter({ hasText: identity })
              .waitFor();
            await page.locator("nav").getByText("Member " + (i + 1), exact)
              .waitFor();
            await room(page);
          }
          for (const { page } of [alice, bob]) {
            await page.getByText("No pieces shared yet.", exact).waitFor();
            await page.getByText("Share a piece", exact).click();
          }
          expect(await peer.getByText("Share · Best day?", exact).count())
            .toBe(0);
          await alice.click("Share · Best day?");
          await peer.locator("nav").getByText("Best day?", exact).waitFor();
          await alice.page.getByText("＋ Attach a piece", exact).click();
          await alice.page.getByRole("button", {
            name: "Best day?",
            exact: true,
          }).click();
          await alice.page.getByText("Best day? ×", exact).waitFor();
          const draft = alice.page.locator("footer cf-textarea textarea");
          const text = "Bring the basil to the garden.";
          await alice.commit(() =>
            draft.fill(text)
          );
          expect(await draft.inputValue()).toBe(text);
          const send = alice.page.getByRole("button", {
            name: "Send",
            exact: true,
          });
          // Scripted activation of either control must leave the draft alone.
          await send.evaluate((element) =>
            (element as HTMLButtonElement).click()
          );
          await alice.page.locator("footer cf-textarea").dispatchEvent(
            "cf-submit",
          );
          await alice.click("Send");
          expect(await alice.page.getByRole("dialog").count()).toBe(0);
          const message = async (page: Page, author: string) => {
            const article = page.locator("cf-vscroll article");
            await article.getByText(text, exact).waitFor();
            expect(await article.locator("strong").innerText()).toBe(author);
            const preview = page.getByRole("button", {
              name: "Toggle pin · Best day?",
            });
            await preview.waitFor();
            await page.locator("cf-vscroll").getByText("Best day?", exact)
              .waitFor();
          };
          await message(bob.page, "Member 1");
          await message(alice.page, "You");
          expect(await draft.inputValue()).toBe("");
          await bob.reload();
          await room(bob.page);
          await message(bob.page, "Member 1");
          await bob.click("Toggle pin · Best day?");
          // Read the saved title from the provider again in both sessions.
          await Promise.all([alice.reload(), bob.reload()]);
          for (const { page } of [alice, bob]) {
            await page.locator("nav").getByText("Poll · Pinned", exact)
              .waitFor();
          }
          const next = "Also bring a watering can.";
          await alice.commit(() => draft.fill(next));
          await alice.commit(() => draft.press("Control+Enter"));
          await bob.page.locator("cf-vscroll article").getByText(next, exact)
            .waitFor();
          expect(await alice.page.getByRole("dialog").count()).toBe(0);
          expect(await bob.page.locator("cf-vscroll article").count()).toBe(2);
          const last = (name: string) =>
            alice.page.getByRole("button", { name, exact: true }).last();
          await alice.commit(() => last("Edit").click());
          const revision = "Also bring a hose.";
          await alice.commit(() => draft.fill(revision));
          await alice.click("Save");
          const edited = bob.page.locator("cf-vscroll article").last();
          await edited.getByText(revision, exact).waitFor();
          expect(await edited.locator("small").innerText()).toContain(
            "(edited)",
          );
          await alice.commit(() => last("0 replies").click());
          const drawer = alice.page.locator("aside");
          const reply = "I have one.";
          await alice.commit(() =>
            drawer.locator("cf-textarea textarea").fill(reply)
          );
          await alice.click("Reply in thread");
          await drawer.getByText(reply, exact).waitFor();
          await bob.page.getByRole("button", { name: "1 reply", exact: true })
            .waitFor();
          expect(await bob.page.getByText(reply, exact).count()).toBe(0);
          await alice.click("Close thread");
          await drawer.waitFor({ state: "detached" });
          await alice.commit(() => last("Delete").click());
          await alice.click("Delete message and keep author name");
          const removed = bob.page.locator("cf-vscroll article").last();
          await removed.getByText("Message deleted", exact).waitFor();
          expect(await removed.locator("strong").innerText()).toBe("Member 1");
          await alice.commit(() => last("Obliterate").click());
          await alice.page.getByText(
            "Remove “Message deleted” and its author details from",
          ).waitFor();
          await alice.click("Remove message and author details");
          await removed.locator("strong").filter({ hasText: /^$/ }).waitFor({
            state: "attached",
          });
          expect(await removed.locator("strong").innerText()).toBe("");
          // The remaining live message has a card. Its deletion replaces the
          // region around the preview on both clients.
          await bob.click("Quote");
          const composer = bob.page.locator("footer");
          await composer.getByText("Replying to " + text).waitFor();
          await alice.click("Delete");
          await alice.click("Delete message and keep author name");
          await composer.getByText("Replying to Message deleted").waitFor();
          for (const { page } of [alice, bob]) {
            await page.locator("cf-vscroll article").first()
              .getByText("Message deleted", exact).waitFor();
            await page.getByText("Toggle pin · Poll · Pinned", exact).waitFor({
              state: "detached",
            });
          }
          await alice.click("Remove · Poll · Pinned");
          await peer.getByText("No pieces shared yet.", exact).waitFor();
          const question = "Who has the ladder?";
          await alice.commit(() => draft.fill(question));
          await alice.click("Send");
          await bob.page.locator("cf-vscroll article").last().getByText(
            question,
            exact,
          )
            .waitFor();
          await bob.commit(() =>
            bob.page.getByRole("button", { name: "Quote", exact: true }).last()
              .click()
          );
          await bob.commit(() =>
            bob.page.locator("footer cf-textarea textarea").fill("I do.")
          );
          await bob.click("Send");
          const answer = alice.page.locator("cf-vscroll article").last();
          await answer.getByText("I do.", exact).waitFor();
          expect(await answer.locator("strong").innerText()).toBe("Member 2");
          expect(await answer.locator("blockquote").innerText()).toBe(question);
          await alice.commit(() => last("Delete").click());
          await alice.click("Delete message and keep author name");
          for (const viewer of [alice.page, bob.page]) {
            await viewer.locator("cf-vscroll article").last().locator(
              "blockquote",
            )
              .getByText("Message deleted", exact).waitFor();
          }
          const note = alice.input("New shared note");
          await alice.page.getByText("Share a piece", exact).click();
          await note.fill("Garden notes");
          await alice.commit(() => note.press("Enter"));
          await peer.locator("nav").getByText("Garden notes", exact).waitFor();
          await alice.page.getByText("＋ Attach a piece", exact).click();
          await alice.click("Garden notes");
          await alice.click("Send");
          await bob.click("Toggle pin · Garden notes");
          await alice.page.locator("nav").getByText("Note · Pinned", exact)
            .waitFor();
          await peer.locator("cf-vscroll").getByText("Pin changes · 1", exact)
            .waitFor();
          await bob.reload();
          await peer.locator("cf-vscroll").getByText("Pin changes · 1", exact)
            .waitFor();
          await alice.click("Toggle pin · Garden notes");
          await peer.locator("cf-vscroll").getByText("Pin changes · 2", exact)
            .waitFor();
          await alice.click("Remove · Garden notes");
          await peer.locator("cf-vscroll").getByText("Piece removed", exact)
            .waitFor();
          await peer.getByText("No pieces shared yet.", exact).waitFor();
          await Promise.all([page.close(), peer.close()]);
          expect(errors).toEqual([]);
        })
      );
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });

  it("keeps the Home owner's new profile after reload and hides it from a visitor", async () => {
    const label = "Orchard workspace";
    const name = "Orchard gardener";
    const rows = [
      {
        relation: "/PerSpace",
        subject: 0,
        fields: { owner: { context: "principal" } },
      },
      { relation: "directory", fields: { label } },
    ];
    await exercise("system/home/main.tsx", rows, async (owner, visitor) => {
      const openProfile = () => owner.page.getByText("Profile", exact).click();
      const spaces = () =>
        owner.page.getByRole("heading", { name: "My Spaces" }).waitFor();
      const unavailable = async () => {
        const main = visitor.page.locator("main");
        expect(await main.innerText()).toBe("Home unavailable");
        expect(await main.locator("button, input, textarea").count()).toBe(0);
      };
      await spaces();
      await owner.page.getByText(label, exact).waitFor();
      await unavailable();
      await openProfile();
      await owner.page.getByText("No profiles yet.", exact).waitFor();
      await owner.commit(() => owner.page.getByText("Self", exact).click());
      await owner.page.getByRole("heading", { name: "Journal", exact: true })
        .waitFor();
      await owner.commit(() => owner.input("Journal entry").fill(name));
      await owner.click("Add entry");
      const entry = () => owner.page.getByText(name, exact).waitFor();
      await entry();
      await owner.reload();
      await spaces();
      await owner.page.getByText("Self", exact).click();
      await entry();
      await unavailable();
      await visitor.reload();
      await unavailable();
      for (const value of [label, name]) {
        expect(owner.frames.some((frame) => contains(frame, value))).toBe(true);
        expect(visitor.frames.some((frame) => contains(frame, value))).toBe(
          false,
        );
      }
    });
  });

  it("shows the Home owner's refusals, pieces and shared spaces on their cards", async () => {
    // The fixture loader applies the owner's label to rows with this marker.
    const own = (relation: string, fields: SeedRow["fields"]) => ({
      relation,
      fields,
      private: true,
      singleton: false,
    });
    const space = (title: string, did: string, membership: string) =>
      own("shared", {
        title,
        did,
        host: "South",
        kind: "chat",
        membership,
        revision: 1,
        receipt: "",
      });
    const rows = [
      {
        relation: "/PerSpace",
        subject: 0,
        fields: { owner: { context: "principal" } },
      },
      own("refusals", {
        code: "inbox-access-refused",
        noticed: "Monday",
        own: false,
      }),
      own("spaces", {
        did: "workspace",
        name: "Office",
        membershipId: "",
        role: "",
      }),
      space("Studio", "social-0", "saved"),
      space("Book club", "social-1", "offered"),
    ];
    await exercise("system/home/main.tsx", rows, async (owner, visitor) => {
      const { page } = owner;
      const notice = page.locator("aside");
      await notice.getByText("Home was refused access to it.", exact).waitFor();
      expect(await notice.innerText()).toContain("First noticed Monday.");
      expect(await notice.locator("code").innerText()).toBe(
        "inbox-access-refused",
      );
      await owner.click("Office");
      await page.getByText("No pieces yet.", exact).waitFor();
      await owner.commit(() => owner.input("Piece title").fill("Buy tea"));
      await owner.click("New task");
      const task = page.locator("cf-card");
      await task.getByText("Buy tea", exact).waitFor();
      await task.getByText("To do", exact).waitFor();
      await owner.click("Complete");
      await task.getByText("Done", exact).waitFor();
      await page.getByText("Social spaces", exact).click();
      const list = page.locator("#home-social-space-list article");
      await list.getByText("Studio", exact).waitFor();
      expect(await list.count()).toBe(1);
      await owner.click("Archive");
      await list.waitFor({ state: "detached" });
      await owner.click("Other states");
      await list.getByText("Book club", exact).waitFor();
      expect(await list.innerText()).toContain("chat · offered");
      expect(await list.locator("code").innerText()).toBe("social-1");
      expect(await list.locator("button").count()).toBe(0);
      expect(await visitor.page.locator("main").innerText()).toBe(
        "Home unavailable",
      );
      // The plan holds every reason code, so check values stored in this Home.
      for (const value of ["Studio", "Buy tea", "Monday"]) {
        expect(owner.frames.some((frame) => contains(frame, value))).toBe(true);
        expect(visitor.frames.some((frame) => contains(frame, value))).toBe(
          false,
        );
      }
    });
  });
});
