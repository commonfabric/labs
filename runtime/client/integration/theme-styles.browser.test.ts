/** Checks inline references to theme variables against Chrome's cascade. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, run, serve, unitOnly } from "./browser.ts";

describe("Theme variables in template styles", { ignore: unitOnly }, () => {
  it("resolve from the nearest theme, in light and dark, and never load a resource", async () => {
    const script = await run(Deno.execPath(), [
      "bundle",
      "--platform",
      "browser",
      "runtime/client/integration/theme-styles.fixture.ts",
    ]);
    const paths: string[] = [];
    await chrome(async (page) => {
      await serve(
        (request) => {
          paths.push(new URL(request.url).pathname);
          return new Response("<!doctype html><body>", {
            headers: { "content-type": "text/html" },
          });
        },
        async (origin) => {
          await page.emulateMedia({ colorScheme: "light" });
          await page.goto(origin);
          await page.addScriptTag({ type: "module", content: script });
          await page.locator("body[data-state=ready]").waitFor();

          /** The painted values that each element takes from a variable. */
          const painted = () =>
            page.evaluate(() => {
              const style = (id: string) =>
                getComputedStyle(document.getElementById(id)!);
              const section = getComputedStyle(
                document.querySelector("section")!,
              );
              return {
                surface: section.backgroundColor,
                text: section.color,
                border: style("constant").borderTopColor,
                hole: style("hole").backgroundColor,
                chained: style("chained").color,
                tinted: style("tinted").color,
              };
            });
          const light = {
            surface: "rgb(255, 255, 255)",
            text: "rgb(52, 55, 60)",
            border: "rgb(52, 55, 60)",
            hole: "rgb(73, 121, 250)",
            chained: "rgb(73, 121, 250)",
            tinted: "rgb(255, 0, 0)",
          };
          expect(await painted()).toEqual(light);
          expect(
            await page.locator("#constant").evaluate((node) => {
              const { borderRadius, fontFamily } = getComputedStyle(node);
              return [borderRadius, fontFamily];
            }),
          ).toEqual(["9999px", "system-ui, -apple-system, sans-serif"]);

          // A misspelled name drops its whole attribute and is named.
          expect(await page.locator("#typo").getAttribute("style")).toBeNull();
          expect(await page.locator("body").getAttribute("data-refused")).toBe(
            JSON.stringify(["color:var(--cf-theme-colour-text)"]),
          );

          const change = await page.evaluateHandle(() => ({
            ready: new Promise<void>((resolve) => {
              matchMedia("(prefers-color-scheme: dark)").addEventListener(
                "change",
                () => resolve(),
                { once: true },
              );
            }),
          }));
          await page.emulateMedia({ colorScheme: "dark" });
          await change.evaluate((event) => event.ready);
          expect(await painted()).toEqual({
            surface: "rgb(30, 33, 39)",
            text: "rgb(228, 230, 234)",
            border: "rgb(228, 230, 234)",
            hole: "rgb(107, 147, 255)",
            chained: "rgb(107, 147, 255)",
            tinted: "rgb(255, 0, 0)",
          });

          // The nested theme drops its unsafe entries, so its paragraph and
          // card inherit those of the outer theme and keep the safe one.
          await page.evaluate(() =>
            document.dispatchEvent(new Event("unsafe-theme"))
          );
          await page.locator("body[data-state=unsafe]").waitFor();
          expect((await painted()).tinted).toBe("rgb(107, 147, 255)");
          expect(
            await page.locator("cf-card").evaluate((card) => {
              const style = getComputedStyle(card);
              return ["surface", "text", "primary"].map((name) =>
                style.getPropertyValue("--cf-theme-color-" + name)
              );
            }),
          ).toEqual(["#1e2127", "#00ff00", "#6b93ff"]);
          await page.screenshot();
          expect(paths).not.toContain("/load");
        },
      );
    });
  });
});
