/** Drives the carried row patterns with two signed Chrome sessions per plan. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import type { Page } from "playwright-core";

import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

import { commitGesture } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import type { SeedRow } from "../scripts/fabrichat-browser.ts";
import { decodeServerMessage } from "../src/protocol/mod.ts";
import { chrome, root, unitOnly, withShell } from "./browser.ts";

const workspace = fromFileUrl(root);
const exact = { exact: true };

/** Each navigation binds gestures to the new document's live connection. */
async function open(page: Page, url: string, errors: string[]) {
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
    await page.locator("body[data-ready=true]").waitFor();
    const first = JSON.parse((await page.locator("#first").textContent())!);
    frames.push(Uint8Array.fromBase64(first.state.first));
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
      join(workspace, "patterns-row", entry),
      dir,
      "127.0.0.1:0",
      seed,
      true,
      undefined,
      "rust",
    );
    const worker = await runDenoCommandWithTemporaryLock({
      root: workspace,
      args: (lock) => [
        "bundle",
        "--frozen",
        "--lock=" + lock,
        "--platform=browser",
        "--minify",
        "runtime/row-client/integration/parity-worker.ts",
      ],
    });
    if (!worker.success) {
      throw new Error(new TextDecoder().decode(worker.stderr));
    }
    await Deno.writeFile(join(dir, "public/worker.js"), worker.stdout);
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

/** Checks both byte alignments of a string inside a binary delivery. */
function contains(frame: Uint8Array, value: string) {
  return ["utf-8", "utf-16le", "utf-16be"].some((encoding) =>
    [0, 1].some((offset) =>
      new TextDecoder(encoding).decode(frame.subarray(offset)).includes(value)
    )
  );
}

describe("parity-browser", { ignore: unitOnly }, () => {
  it("shares a new Lunch Poll option and keeps the second viewer's vote across reload", async () => {
    const seed = JSON.parse(
      await Deno.readTextFile(
        new URL("../demo/lunch-poll.json", import.meta.url),
      ),
    );
    seed.rows.push({
      relation: "options",
      subject: 0,
      fields: { title: "Soup", addedBy: { context: "principal" } },
    });
    await exercise(
      "apps/lunch-poll/main.tsx",
      seed.rows,
      async (alice, bob) => {
        const viewers = [alice, bob];
        for (const viewer of viewers) {
          await viewer.page.getByRole("heading", {
            name: "Where should we eat?",
          }).waitFor();
          await viewer.page.getByRole("heading", { name: "Soup" }).waitFor();
          await viewer.click("Join poll");
          await viewer.page.getByText("Claim host", exact).waitFor();
        }
        const input = alice.input("Option title");
        // The native bootstrap supplies one row per relation. Add the second
        // choice through the host before both viewers open the populated poll.
        await input.fill("Rice");
        await alice.commit(() => input.press("Enter"));
        for (const viewer of viewers) {
          await viewer.reload();
          expect(await viewer.page.locator("article h2").allTextContents())
            .toEqual(["Soup", "Rice"]);
        }
        await input.click();
        await alice.page.keyboard.insertText("Noodles");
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
          has: bob.page.getByRole("heading", { name: "Noodles", exact: true }),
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
      },
    );
  });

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

  it("delivers a FabriChat message in a new room and restores it on reload", async () => {
    // The inline profile record orders name before principal. The signer
    // DID gives each viewer a distinct, verifiable display name.
    const rows = [{
      relation: "/PerUser",
      fields: {
        profile: { 0: { context: "subject" }, 1: { context: "principal" } },
      },
      attest: ["profile"],
    }];
    await exercise("system/fabrichat/main.tsx", rows, async (alice, bob) => {
      const viewers = [alice, bob];
      for (const { page, identity } of viewers) {
        await page.getByRole("heading", { name: "FabriChat" }).waitFor();
        await page.locator("nav").getByText(identity, exact).waitFor();
      }
      const group = alice.input("New group");
      await group.fill("Garden club");
      await alice.commit(() => group.press("Enter"));
      const room = (page: Page) =>
        page.getByRole("heading", { name: "Garden club", exact: true })
          .waitFor();
      for (const viewer of viewers) {
        await viewer.click("# Garden club");
        await room(viewer.page);
      }
      const draft = alice.page.locator("footer cf-textarea textarea");
      const text = "Bring the basil to the garden.";
      await draft.fill(text);
      expect(await draft.inputValue()).toBe(text);
      await alice.click("Send");
      const message = async (page: Page, author: string) => {
        const article = page.locator("article");
        await article.getByText(text, exact).waitFor();
        await article.getByText(author, exact).waitFor();
      };
      await message(bob.page, alice.identity);
      await message(alice.page, "You");
      expect(await draft.inputValue()).toBe("");
      await bob.reload();
      await room(bob.page);
      await message(bob.page, alice.identity);
    });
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
      await owner.click("Profile");
      await owner.page.getByText("No profiles yet.", exact).waitFor();
      await owner.input("Profile name").fill(name);
      await owner.click("Create profile");
      const profile = async () => {
        const summary = owner.page.locator("#home-profile-summary");
        await summary.getByText(name, exact).waitFor();
        await summary.getByText("Default", exact).waitFor();
      };
      await profile();
      await owner.reload();
      await spaces();
      await owner.click("Profile");
      await profile();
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
