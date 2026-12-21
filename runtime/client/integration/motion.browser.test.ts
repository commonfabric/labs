/** Checks native transitions as Chrome changes motion preferences. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, run, serve, unitOnly } from "./browser.ts";

describe("Template transitions", { ignore: unitOnly }, () => {
  it("keeps feedback and focus when the viewer reduces motion", async () => {
    const script = await run(Deno.execPath(), [
      "bundle",
      "--platform",
      "browser",
      "runtime/client/integration/motion.fixture.ts",
    ]);
    await chrome(async (page) => {
      await serve(
        () =>
          new Response("<!doctype html><body>", {
            headers: { "content-type": "text/html" },
          }),
        async (origin) => {
          await page.goto(origin);
        },
      );
      await page.emulateMedia({ reducedMotion: "no-preference" });
      await page.addScriptTag({ type: "module", content: script });
      const first = page.locator("main > button").first();
      await first.focus();
      expect(
        await first.evaluate((button) => {
          const start = getComputedStyle(button).left;
          document.dispatchEvent(new Event("change-motion"));
          return [
            start,
            button.getAnimations().map((animation) => {
              animation.pause();
              return (animation as CSSTransition).transitionProperty;
            }).sort(),
          ];
        }),
      ).toEqual(["0px", ["left", "opacity"]]);

      /** Waits for Chrome to deliver the media change before reading styles. */
      async function motion(reduce: boolean) {
        const change = await page.evaluateHandle(() => ({
          ready: new Promise<void>((resolve) => {
            matchMedia("(prefers-reduced-motion: reduce)").addEventListener(
              "change",
              () => resolve(),
              { once: true },
            );
          }),
        }));
        await page.emulateMedia({
          reducedMotion: reduce ? "reduce" : "no-preference",
        });
        await change.evaluate((event) => event.ready);
        await change.dispose();
      }
      const styles = () =>
        first.evaluate((button) =>
          [button, ...button.children].map((el) =>
            getComputedStyle(el).transitionProperty
          )
        );
      await motion(true);
      expect(await styles()).toEqual(["opacity", "color", "none"]);
      expect(
        await first.evaluate((button) => [
          button === document.activeElement,
          getComputedStyle(button).left,
          button.getAnimations().map((a) =>
            (a as CSSTransition).transitionProperty
          ),
          getComputedStyle(button.children[0]).transitionDelay,
        ]),
      ).toEqual([true, "80px", ["opacity"], "0.3s"]);
      await motion(false);
      expect(await styles()).toEqual([
        "left, opacity",
        "height, color",
        "left",
      ]);
      await motion(true);
      await page.evaluate(() =>
        document.dispatchEvent(new Event("replace-motion"))
      );
      const second = await page.locator("main > button").nth(1).elementHandle();
      if (!second) throw new Error("Missing cloned button");
      expect(
        await second.evaluate((el) => getComputedStyle(el).transitionProperty),
      ).toBe("opacity");
      await motion(false);
      expect(
        await first.evaluate((button) =>
          [...button.children].map((el) => (el as HTMLElement).style.transition)
        ),
      ).toEqual(["", ""]);
      expect(
        await second.evaluate((el) => getComputedStyle(el).transitionProperty),
      ).toBe("left, opacity");
      await page.evaluate(() =>
        document.dispatchEvent(new Event("dispose-motion"))
      );
      await motion(true);
      expect(
        await second.evaluate(
          (el) => [el.isConnected, el.style.transitionProperty],
        ),
      ).toEqual([false, "left, opacity"]);
    });
  });
});
