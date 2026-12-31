/**
 * Serves a natively compiled view of the controls CFS uses and checks, in
 * Chrome, that each one upgrades, shows the values the plan binds and
 * delivers its own events to the bound handlers.
 */

import { expect } from "@std/expect";
import { join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { commitGesture } from "../scripts/browser-transfers.ts";
import { chrome, run, unitOnly, withShell } from "./browser.ts";

const builder = "runtime/client/scripts/build-browser.ts";
const fixture = "runtime/client/integration/display-controls.tsx";
const tags = [
  "cf-heading",
  "cf-text",
  "cf-separator",
  "cf-progress",
  "cf-hover-reveal",
  "cf-chip",
  "cf-list-item",
  "cf-keybind",
  "cf-collapsible",
  "cf-resizable-panel-group",
  "cf-resizable-panel",
  "cf-resizable-handle",
];

describe("display controls in a native view", { ignore: unitOnly }, () => {
  it("upgrades each control and delivers its events to the plan", async () => {
    await using resources = new AsyncDisposableStack();
    const dir = await Deno.makeTempDir();
    resources.defer(() => Deno.remove(dir, { recursive: true }));
    await run(Deno.execPath(), [
      "run",
      "--frozen",
      "-A",
      builder,
      fixture,
      dir,
    ]);
    const config = join(dir, "server.json");
    const server = JSON.parse(await Deno.readTextFile(config));
    server.listen = "127.0.0.1:0";
    await Deno.writeTextFile(config, JSON.stringify(server));
    await withShell(
      ["runtime/client/demo/serve.ts", config],
      (local) =>
        chrome(async (page) => {
          const errors: string[] = [];
          page.on("pageerror", (error) => errors.push(error.message));
          page.on("console", (message) => {
            if (message.type() === "error") errors.push(message.text());
          });
          const socket = page.waitForEvent("websocket");
          const response = await page.goto("http://" + local);
          expect(response?.status()).toBe(200);
          await page.locator('body[data-ready="true"]').waitFor();
          const live = await socket;

          expect(
            await page.evaluate(
              (tags) =>
                tags.map((tag) => !!document.querySelector(tag)?.shadowRoot),
              tags,
            ),
          ).toEqual(tags.map(() => true));
          expect(
            await page.locator("cf-heading [role=heading]").getAttribute(
              "aria-level",
            ),
          ).toBe("2");
          const count = page.locator("cf-text").first();
          expect(await count.getAttribute("variant")).toBe("caption");
          expect(await count.getAttribute("tone")).toBe("muted");
          expect(await count.evaluate((node) => getComputedStyle(node).display))
            .toBe("block");
          expect(
            await page.locator("cf-separator .separator").getAttribute(
              "aria-orientation",
            ),
          ).toBe("horizontal");
          expect(await page.locator("cf-chip .chip-label").textContent())
            .toContain("Alice");
          const progress = page.locator("cf-progress");
          expect(await progress.getAttribute("aria-valuemax")).toBe("4");
          expect(await progress.getAttribute("aria-valuenow")).toBe("0");
          const reveal = page.locator("cf-hover-reveal");
          expect(await reveal.getAttribute("revealed")).toBeNull();
          expect(
            await reveal.locator('[slot="actions"]').evaluate((node) =>
              node.assignedSlot?.getAttribute("name")
            ),
          ).toBe("actions");

          await commitGesture(
            live,
            () => page.locator("cf-chip .chip-action").click(),
          );
          await page.getByText("Taps: 1").waitFor();
          await page.locator('cf-text[tone="success"]').waitFor();
          await page.locator('cf-progress[aria-valuenow="1"]').waitFor();
          expect(await progress.getAttribute("aria-valuetext")).toBe("25%");

          await commitGesture(
            live,
            () => page.locator("cf-chip .chip-remove").click(),
          );
          await page.getByText("Removals: 1").waitFor();
          await page.locator("cf-hover-reveal[revealed]").waitFor();
          expect(await page.getByText("Taps: 1").count()).toBe(1);

          await commitGesture(
            live,
            () => page.locator('cf-list-item[label="Settings"] button').click(),
          );
          await page.locator("cf-list-item .description", {
            hasText: "Settings",
          })
            .waitFor();

          await commitGesture(
            live,
            () => page.locator('cf-list-item[label="Details"] button').click(),
          );
          await page.getByText("Open: yes").waitFor();

          expect(await page.locator("#untouched").textContent()).toBe("none");
          await page.getByText("Tile: none").waitFor();
          await commitGesture(
            live,
            () => page.keyboard.press("Control+KeyK"),
          );
          await page.getByText("Keys: 1").waitFor();
          // A value whose computation fails shows nothing, and the rest stays.
          await page.locator("#guarded", { hasText: "failed" }).waitFor();
          expect(await page.locator("#untouched").textContent()).toBe("");
          expect(await page.locator(".tile").count()).toBe(0);
          await page.getByText("Open: yes").waitFor();

          await commitGesture(
            live,
            () => page.locator('cf-collapsible [slot="trigger"]').click(),
          );
          await page.getByText("Folds: 1").waitFor();

          const widths = await page.locator("cf-resizable-panel").evaluateAll(
            (panels) =>
              panels.map((panel) => panel.getBoundingClientRect().width),
          );
          expect(widths[0]).toBeGreaterThan(90);
          expect(widths[0]).toBeLessThan(110);
          expect(widths[1]).toBeGreaterThan(270);
          expect(errors).toEqual([]);
        }),
    );
  });
});
