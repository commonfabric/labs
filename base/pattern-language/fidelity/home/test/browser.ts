/** Exercises the installed Home with two signers on the native row server. */

import { expect } from "@std/expect";
import { join, resolve } from "@std/path";

import {
  chrome,
  withShell,
} from "../../../../../runtime/row-client/integration/browser.ts";
import { commitGesture } from "../../../../../runtime/row-client/scripts/browser-transfers.ts";
import { buildFixture } from "../../../../../runtime/row-client/scripts/native-fixture.ts";
import { decodeServerMessage } from "../../../../../runtime/row-client/src/protocol/mod.ts";

const dir = resolve(Deno.args[0]);
const read = async (file: string) =>
  JSON.parse(await Deno.readTextFile(join(dir, file)));
const { plans, root } = await read("manifest.json");
const lock = await read("instance.lock");
const config = await read("server.json");
expect(plans).toHaveLength(5);
expect(plans[0].hash).toBe(root);
expect(plans[0].rootViewId).toBe(lock.views.active["entry#Home.[UI]"]);
expect(plans[0].links).toHaveLength(4);
expect(config.plans).toHaveLength(5);
expect(config.libraries).toEqual([]);

const scratch = await Deno.makeTempDir();
try {
  const { fixture } = await buildFixture(
    scratch,
    resolve("runtime/row-client/demo/fixtures.rs"),
  );
  // The shell reads the manifest beside the config. Keep the build reusable.
  await Deno.copyFile(
    join(dir, "manifest.json"),
    join(scratch, "manifest.json"),
  );
  await Deno.symlink(join(dir, "public"), join(scratch, "public"));
  config.database = join(scratch, "home.db");
  config.listen = "127.0.0.1:0";
  const path = join(scratch, "server.json");
  await Deno.writeTextFile(path, JSON.stringify(config));
  await withShell([
    "runtime/row-client/demo/serve.ts",
    "--dev-principals",
    "2",
    path,
  ], (local) =>
    chrome(async (owner) => {
      const browser = owner.context().browser()!;
      console.log("Chrome", browser.version(), local, root);
      const visitor = await browser.newPage();
      const errors: string[] = [];
      const deliveries: Uint8Array[] = [];
      let commits = 0;

      /** Requires an authenticated navigation and records faults through the last gesture. */
      const open = async (page: typeof owner, i: number) => {
        page.setDefaultTimeout(10000);
        page.on("pageerror", (error) => errors.push(error.message));
        page.on("console", (m) => {
          if (m.type() === "error") errors.push(m.text());
        });
        page.on("websocket", (socket) => {
          socket.on("socketerror", (e) => errors.push(String(e)));
          socket.on("close", () => errors.push("Disconnected viewer " + i));
          socket.on("framereceived", ({ payload }) => {
            if (typeof payload === "string") {
              throw new Error("Expected binary delivery");
            }
            const bytes = new Uint8Array(payload);
            if (i === 1) deliveries.push(bytes);
            const frame = decodeServerMessage(bytes);
            if (frame.kind === "frame") {
              for (const outcome of frame.outcomes) {
                if (outcome.kind === "committed") commits++;
                else errors.push(outcome.kind);
              }
            }
          });
        });
        const socket = page.waitForEvent("websocket");
        const response = await page.goto("http://" + local + "/?viewer=" + i);
        expect(response?.status()).toBe(200);
        await page.locator('body[data-ready="true"]').waitFor();
        if (i === 1) {
          expect(await page.locator("main").innerText()).toBe(
            "Home unavailable",
          );
          const first = await page.locator("#first").textContent();
          deliveries.push(
            Uint8Array.fromBase64(JSON.parse(first!).state.first),
          );
        }
        return await socket;
      };

      const sessions = await Promise.all([open(owner, 0), open(visitor, 1)]);
      const main = owner.locator("main");
      const unavailable = visitor.locator("main");
      const text = (name: string) => main.getByText(name, { exact: true });
      const button = (name: string) =>
        main.getByRole("button", { name, exact: true });
      const input = (name: string) =>
        main.locator('cf-input[aria-label="' + name + '"] input');
      const commit = (act: () => Promise<void>) =>
        commitGesture(sessions[0], act);
      const click = (name: string) => commit(() => button(name).click());
      const edit = (name: string, value: string) =>
        commit(() => input(name).fill(value));

      /** Checks the selected tab and the style delivered for its label. */
      const tab = async (name: string) => {
        await commit(() =>
          main.locator("nav").getByRole("button", { name, exact: true }).click()
        );
        await main.locator('nav button[aria-pressed="true"]').getByText(name, {
          exact: true,
        }).waitFor();
        const selected = await main.locator(
          'nav button[aria-pressed="true"] span',
        ).evaluate(async (el) => {
          await Promise.all(el.getAnimations().map((a) => a.finished));
          const css = getComputedStyle(el);
          return [
            css.backgroundColor,
            css.cursor,
            css.borderTopStyle,
            css.boxShadow !== "none",
            css.transitionProperty,
            css.fontFamily,
          ];
        });
        expect(selected).toEqual([
          "rgb(23, 87, 79)",
          "pointer",
          "solid",
          true,
          "box-shadow",
          "system-ui",
        ]);
        console.log(name, commits);
      };

      expect(await main.locator("nav button").count()).toBe(7);
      await main.getByRole("alert").getByText("Shares may not reach you")
        .waitFor();
      expect(
        await main.locator("header svg path").evaluate((el) =>
          el instanceof SVGPathElement
        ),
      ).toBe(true);
      expect(
        await main.locator("header").evaluate((el) =>
          getComputedStyle(el.parentElement!).boxShadow
        ),
      ).not.toBe("none");
      await click("Greenhouse");
      await main.locator("cf-card cf-markdown").getByText("Carrot seeds")
        .waitFor();
      await main.locator("cf-card cf-badge").getByText("To do").waitFor();
      await main.screenshot({ path: join(dir, "spaces.png") });
      // A second owner session can observe the same private row. The visitor
      // stays subscribed to the unavailable branch during both updates.
      const observer = await browser.newPage();
      const watching = await open(observer, 0);
      await commitGesture(watching, () =>
        observer.getByRole("button", { name: "Greenhouse" }).click());
      const peerBadge = observer.locator("cf-card cf-badge");
      await peerBadge.getByText("To do").waitFor();
      await click("Complete");
      await peerBadge.getByText("Done").waitFor();
      await text("Done").waitFor();
      await click("Reopen");
      await peerBadge.getByText("To do").waitFor();
      await text("To do").waitFor();
      await edit("Piece title", "Plant beans");
      await click("New task");
      await text("Plant beans").waitFor();
      await edit("Piece title", "Planting notes");
      await click("New note");
      await text("Planting notes").waitFor();
      await observer.getByText("Planting notes", { exact: true }).waitFor();
      await commit(() =>
        main.locator("cf-card").filter({ hasText: "Weeding" }).getByRole(
          "button",
          { name: "Favorite" },
        ).click()
      );
      await click("Close");
      await edit("Space label", "Potting shed");
      await commit(() =>
        input("Space label").press("Enter")
      );
      await text("Potting shed · Local label").waitFor();
      await commit(() =>
        main.getByRole("button", { name: "Remove space" }).last().click()
      );
      await text("Potting shed · Local label").waitFor({ state: "detached" });
      await edit("Default App Pattern URL", "/local/app.tsx");

      await tab("Favorites");
      const weed = main.locator("article").filter({ hasText: "Weeding" });
      await edit("Tag", "Weekend");
      await commit(() => weed.getByRole("button", { name: "Set tag" }).click());
      await text("Weekend").waitFor();
      await commit(() =>
        weed.getByRole("button", { name: "Pin to top" }).click()
      );
      await main.locator("article").first().getByText("Weeding").waitFor();
      await commit(() => weed.getByRole("button", { name: "Remove" }).click());
      await weed.waitFor({ state: "detached" });
      await text("Seed bank").waitFor();

      await tab("Profile");
      await main.locator("cf-avatar").getByText("A").waitFor();
      await click("Retire");
      await click("Restore");
      await click("Set default");
      await text("Default").waitFor();
      await edit("Profile name", "Tulip");
      await click("Create profile");
      await text("Tulip").waitFor();

      await tab("Self");
      await edit("Journal entry", "Order bulbs");
      await click("Add entry");
      await text("Order bulbs").waitFor();
      await tab("Agent runs");
      await text("Done").waitFor();
      expect(await main.locator("#home-agent-runs").innerText()).toContain(
        "Find seeds",
      );
      await tab("Chats");
      await text("Garden club").waitFor();
      await tab("Social spaces");
      await main.locator("#home-social-space-list code").getByText("chat-room")
        .waitFor();
      await main.screenshot({ path: join(dir, "catalog.png") });
      await owner.setViewportSize({ width: 390, height: 840 });
      expect(await main.evaluate((el) => el.scrollWidth <= el.clientWidth))
        .toBe(true);
      await owner.setViewportSize({ width: 1280, height: 720 });
      const search = (value: string) => edit("Find a social space", value);
      const empty = text("No social spaces match this view.");
      await search("unknown");
      await empty.waitFor();
      await search("  GARDEN  ");
      await text("Garden club").waitFor();
      await search("unknown");
      await empty.waitFor();
      await search("chat-room");
      await text("Garden club").waitFor();
      await search("unknown");
      await empty.waitFor();
      await search("ROOM.EXAMPLE");
      await text("Garden club").waitFor();
      await search("");
      await click("Looms");
      await empty.waitFor();
      await click("Archived");
      await text("Harvest").waitFor();
      await click("All types");
      await click("Saved");
      await click("Archive");
      await empty.waitFor();
      await click("Archived");
      await commit(() =>
        main.locator("article").filter({ hasText: "Garden club" }).getByRole(
          "button",
          { name: "Restore" },
        ).click()
      );
      await text("Garden club").waitFor({ state: "detached" });
      await click("Saved");
      await text("Garden club").waitFor();
      await tab("Spaces");
      await text("Greenhouse").waitFor();
      expect(await input("Default App Pattern URL").inputValue()).toBe(
        "/local/app.tsx",
      );
      const returning = await browser.newPage();
      const guest = await browser.newPage();
      const fresh = await Promise.all([open(returning, 0), open(guest, 1)]);
      expect(
        await returning.locator(
          'cf-input[aria-label="Default App Pattern URL"] input',
        ).inputValue(),
      ).toBe("/local/app.tsx");
      expect(
        await returning.locator('cf-input[aria-label="Space label"] input')
          .inputValue(),
      ).toBe("");
      await commitGesture(
        fresh[0],
        () => returning.getByRole("button", { name: "Greenhouse" }).click(),
      );
      await returning.getByText("Planting notes", { exact: true }).waitFor();
      expect(
        await returning.locator('cf-input[aria-label="Piece title"] input')
          .inputValue(),
      ).toBe("");
      expect(await unavailable.innerText()).toBe("Home unavailable");
      expect(await unavailable.locator("button, input, cf-input").count()).toBe(
        0,
      );
      for (const bytes of deliveries) {
        for (
          const content of [
            new TextDecoder().decode(bytes),
            new TextDecoder("utf-16le").decode(bytes),
            new TextDecoder("utf-16le").decode(bytes.subarray(1)),
          ]
        ) {
          expect(content).not.toMatch(
            /Greenhouse|Carrot seeds|Garden club|Weeding|Aster|Tulip|Order bulbs|Potting shed/,
          );
        }
      }
      expect(
        [...sessions, watching, ...fresh].every((socket) => !socket.isClosed()),
      )
        .toBe(true);
      expect(errors).toEqual([]);
      console.log(
        "Committed",
        commits,
        "gestures, two signers, owner updates and visitor isolation",
      );
    }), { ROW_FIXTURE_SERVER: fixture });
} finally {
  await Deno.remove(scratch, { recursive: true });
}
