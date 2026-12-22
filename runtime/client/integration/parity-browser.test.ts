/** Drives the carried row patterns with two signed Chrome sessions per plan. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { roomRows } from "../scripts/bench-chat.ts";
import { compile, install, tools } from "../bench/bench-install.ts";
import { commitGesture } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import { testBinDir } from "../scripts/native-fixture.ts";
import type { SeedRow } from "../scripts/fabrichat-browser.ts";
import { decodeServerMessage } from "../src/protocol/mod.ts";
import {
  bindFixture,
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
            errors.push(JSON.stringify(outcome));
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
        await article.getByText("Alice", exact).waitFor();
      };
      for (const viewer of viewers) await read(viewer);
      await bob.input("Display name").fill("Bob");
      await bob.input("Comment").fill("I can bring basil.");
      await bob.click("Post Comment");
      const reply = async ({ page }: Viewer) => {
        const comments = page.locator("article ol li");
        await comments.getByText("I can bring basil.", exact).waitFor();
        expect(await comments.locator("strong").innerText()).toBe("Bob");
      };
      for (const viewer of viewers) await reply(viewer);
      await alice.reload();
      await read(alice);
      await reply(alice);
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

  it("delivers a FabriChat message in a new room and restores it on reload", async () => {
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
      const space = await install(
        join(dir, "test"),
        join(bin, "commonfabric-row-server"),
        0,
        assets,
        app,
        roomRows(false).filter((row) => row.relation === "cards"),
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
          // LANG-54. The per-message Preview receives the optional card
          // through a computed capture on both clients.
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
            const article = page.locator("article");
            await article.getByText(text, exact).waitFor();
            expect(await article.locator("strong").innerText()).toBe(author);
            const preview = page.getByText("Saturday or Sunday", exact);
            await preview.waitFor();
            expect(await preview.locator("..").locator("strong").innerText())
              .toBe("Best day?");
          };
          await message(bob.page, "Member 1");
          await message(alice.page, "You");
          expect(await draft.inputValue()).toBe("");
          await bob.reload();
          await room(bob.page);
          await message(bob.page, "Member 1");
          const next = "Also bring a watering can.";
          await alice.commit(() => draft.fill(next));
          await alice.commit(() => draft.press("Control+Enter"));
          await bob.page.locator("article").getByText(next, exact).waitFor();
          expect(await alice.page.getByRole("dialog").count()).toBe(0);
          expect(await bob.page.locator("article").count()).toBe(2);
          const last = (name: string) =>
            alice.page.getByRole("button", { name, exact: true }).last();
          await alice.commit(() => last("Delete").click());
          await alice.click("Delete message and keep author name");
          const removed = bob.page.locator("article").last();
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
          // region around the mounted preview on both clients.
          await bob.click("Quote");
          const composer = bob.page.locator("footer");
          await composer.getByText("Replying to " + text).waitFor();
          await alice.click("Delete");
          await alice.click("Delete message and keep author name");
          await composer.getByText("Replying to Message deleted").waitFor();
          for (const { page } of [alice, bob]) {
            await page.locator("article").first()
              .getByText("Message deleted", exact).waitFor();
            await page.getByText("Saturday or Sunday", exact).waitFor({
              state: "detached",
            });
          }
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
});
