/**
 * Serves a natively compiled view that passes objects to components, and
 * checks in Chrome that each component finds the fields by their names.
 */

import { expect } from "@std/expect";
import { join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { commitGesture } from "../scripts/browser-transfers.ts";
import { chrome, run, unitOnly, withShell } from "./browser.ts";

const builder = "runtime/client/scripts/build-browser.ts";
const fixture = "runtime/client/integration/component-fields.tsx";

describe("component-fields", { ignore: unitOnly }, () => {
  it("gives each component its fields by name, in light, in dark and after a change", async () => {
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
          const paths: string[] = [];
          page.on("request", (request) => {
            paths.push(new URL(request.url()).pathname);
          });
          await page.emulateMedia({ colorScheme: "light" });
          const [live] = await Promise.all([
            page.waitForEvent("websocket"),
            page.goto("http://" + local),
          ]);
          await page.locator('body[data-ready="true"]').waitFor();

          /** The colors each paragraph takes from the theme around it. */
          const painted = () =>
            page.evaluate(() =>
              Object.fromEntries(
                ["partial", "nested", "computed", "unsafe"].map((id) => {
                  const style = getComputedStyle(document.getElementById(id)!);
                  return [id, [style.color, style.backgroundColor]];
                }),
              )
            );
          const theme = page.locator("cf-theme:has(> #computed)");

          /** Changes the system's color scheme and waits for the page's event. */
          async function prefer(colorScheme: "light" | "dark") {
            const change = await page.evaluateHandle(() => ({
              ready: new Promise<void>((resolve) => {
                matchMedia("(prefers-color-scheme: dark)").addEventListener(
                  "change",
                  () => resolve(),
                  { once: true },
                );
              }),
            }));
            await page.emulateMedia({ colorScheme });
            await change.evaluate((event) => event.ready);
          }

          const light = {
            partial: ["rgb(255, 0, 0)", "rgb(255, 255, 255)"],
            nested: ["rgb(0, 170, 0)", "rgb(18, 52, 86)"],
            unsafe: ["rgb(0, 255, 0)", "rgb(255, 255, 255)"],
          };
          expect(await painted()).toEqual({
            ...light,
            computed: ["rgb(255, 0, 0)", "rgb(255, 248, 231)"],
          });
          expect(
            await page.locator("#nested").evaluate((node) =>
              getComputedStyle(node).borderRadius
            ),
          ).toBe("7px");
          expect(await theme.getAttribute("data-density")).toBe("comfortable");
          expect(
            await page.locator("cf-copy-button").getAttribute("text"),
          ).toBe("#ff0000");
          expect(await page.locator("cf-text").getAttribute("tone"))
            .toBe("muted");
          const tab = () =>
            page.locator("cf-tabs").evaluate((tabs) =>
              Reflect.get(tabs, "value")
            );
          expect(await tab()).toBe("muted");
          await page.locator("cf-markdown").getByText("muted").waitFor();

          await prefer("dark");
          expect(await painted()).toEqual({
            partial: ["rgb(255, 0, 0)", "rgb(30, 33, 39)"],
            nested: ["rgb(0, 0, 255)", "rgb(18, 52, 86)"],
            computed: ["rgb(255, 0, 0)", "rgb(255, 248, 231)"],
            unsafe: ["rgb(0, 255, 0)", "rgb(30, 33, 39)"],
          });

          // The click sets the computed theme to dark on a light page. Its new
          // surface is dropped as unsafe, which leaves the default dark one.
          await prefer("light");
          await commitGesture(
            live,
            () => page.locator("cf-button").click(),
          );
          await page.locator('cf-theme[data-density="compact"]').waitFor();
          expect(await painted()).toEqual({
            ...light,
            computed: ["rgb(0, 128, 0)", "rgb(30, 33, 39)"],
          });
          expect(await theme.evaluate((node) => node.style.colorScheme))
            .toBe("dark");
          expect(
            await page.locator("cf-copy-button").getAttribute("text"),
          ).toBe("#008000");
          expect(await page.locator("cf-text").getAttribute("tone"))
            .toBe("success");
          expect(await tab()).toBe("success");
          await page.locator("cf-markdown").getByText("success").waitFor();
          expect(paths).not.toContain("/load");
        }),
    );
  });
});
