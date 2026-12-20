import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, unitOnly } from "../integration/browser.ts";
import { registerTabs } from "../src/bindings/tabs.ts";

describe("tabs", { ignore: unitOnly }, () => {
  it("switches panels on click and arrow keys and emits only user changes", async () => {
    await chrome(async (page) => {
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      await page.setContent(`
        <cf-tabs value="first">
          <cf-tab-list>
            <cf-tab value="first">First</cf-tab>
            <cf-tab value="second">Second</cf-tab>
            <cf-tab value="third">Third</cf-tab>
          </cf-tab-list>
          <cf-tab-panel value="first">One</cf-tab-panel>
          <cf-tab-panel value="second">Two</cf-tab-panel>
          <cf-tab-panel value="third">Three</cf-tab-panel>
        </cf-tabs>
        <output></output>
      `);
      await page.evaluate(registerTabs);
      await page.evaluate(() => {
        const tabs = document.querySelector("cf-tabs")!;
        const output = document.querySelector("output")!;
        tabs.addEventListener("cf-change", (event) => {
          if (event instanceof CustomEvent) {
            output.value += event.detail.oldValue + ">" + event.detail.value +
              " ";
          }
        });
        Reflect.set(
          document.querySelector('[value="second"]')!,
          "disabled",
          true,
        );
      });
      const visible = page.locator("cf-tab-panel:visible");
      expect(await visible.allTextContents()).toEqual(["One"]);
      await page.locator('cf-tab[value="third"]').click();
      expect(await visible.allTextContents()).toEqual(["Three"]);
      await page.keyboard.press("ArrowLeft");
      expect(await visible.allTextContents()).toEqual(["One"]);
      await page.keyboard.press("End");
      expect(await visible.allTextContents()).toEqual(["Three"]);
      await page.keyboard.press("Home");
      expect(await visible.allTextContents()).toEqual(["One"]);
      await page.keyboard.press("Enter");
      await page.locator("cf-tabs").evaluate((tabs) =>
        Reflect.set(tabs, "value", "third")
      );
      expect(await visible.allTextContents()).toEqual(["Three"]);
      expect(
        await page.locator('[role="tab"][aria-selected="true"]')
          .allTextContents(),
      ).toEqual(["Third"]);
      expect(await page.locator("output").textContent()).toBe(
        "first>third third>first first>third third>first ",
      );
      expect(errors).toEqual([]);
    });
  });
});
