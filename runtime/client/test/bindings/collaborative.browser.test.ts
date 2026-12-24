import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, unitOnly } from "../../integration/browser.ts";
import { buildShell } from "../../src/boot/assets.ts";

const origin = "https://shop.example";

describe("collaborative", { ignore: unitOnly }, () => {
  describe("embeddedEditor()", () => {
    it("shows the text, its highlights and why a person cannot change it", async () => {
      const { js } = await buildShell("src/bindings/collaborative.ts");
      const body = new TextDecoder().decode(js);
      await chrome(async (page) => {
        await page.route(
          "**/*",
          (route) =>
            new URL(route.request().url()).pathname === "/main.js"
              ? route.fulfill({ contentType: "text/javascript", body })
              : route.fulfill({
                contentType: "text/html",
                body:
                  '<!doctype html><cf-code-editor></cf-code-editor><script type=module>import * as editors from "/main.js";globalThis.editors = editors</script>',
              }),
        );
        await page.goto(origin);
        const element = page.locator("cf-code-editor");
        await element.evaluate((node) => {
          const { embeddedEditor, editorProperty } = Reflect.get(
            globalThis,
            "editors",
          );
          const release = embeddedEditor(node);
          editorProperty(node, "highlights")([
            { range: { from: 6, to: 12 }, active: true },
          ]);
          editorProperty(node, "value")("Bring plates");
          editorProperty(node, "title")("Picnic");
          node.addEventListener("disable", () => {
            editorProperty(node, "disabled")(true);
          });
          node.addEventListener("release", () => {
            release();
            node.toggleAttribute("free", !editorProperty(node, "value"));
          });
        });
        const input = element.locator("textarea");
        await input.focus();
        await page.keyboard.type("!");
        expect(await input.inputValue()).toBe("Bring plates");
        expect(await input.getAttribute("readonly")).toBe("");
        expect(await element.getAttribute("title")).toBe("Picnic");
        expect(await element.getByRole("note").innerText()).toBe(
          "This text cannot be edited here. If it has a page of its own, open that page to edit it.",
        );
        const mark = element.locator("mark.active");
        expect(await mark.allTextContents()).toEqual(["plates"]);
        expect(await input.isDisabled()).toBe(false);
        await element.dispatchEvent("disable");
        expect(await input.isDisabled()).toBe(true);
        await element.dispatchEvent("release");
        expect(await input.count()).toBe(0);
        expect(await element.getAttribute("free")).toBe("");
      });
    });
  });
});
