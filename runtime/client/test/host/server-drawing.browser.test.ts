import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, unitOnly } from "../../integration/browser.ts";
import { buildShell } from "../../src/boot/assets.ts";
import type * as fixture from "./server-drawing.fixture.ts";

/** Reads the editors of the page, and what the page has asked for. */
function state() {
  const { located, requests, reports }: typeof fixture = Reflect.get(
    globalThis,
    "fixture",
  );
  const editors = [...document.querySelectorAll("cf-code-editor")];
  return {
    texts: editors.map((editor) => {
      const input = editor.shadowRoot!.querySelector("textarea")!;
      return [input.value, input.readOnly];
    }),
    located,
    requests,
    reports,
  };
}

describe("an editor on the server's drawing", { ignore: unitOnly }, () => {
  it("asks for its address only after the core's first frame", async () => {
    const { js } = await buildShell("test/host/server-drawing.fixture.ts");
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
                '<!doctype html><main></main><script type=module>import * as module from "/main.js";globalThis.fixture = module</script>',
            }),
      );
      for (const text of [undefined, "Rendered"]) {
        await page.goto("https://shop.example");
        await page.waitForFunction(() =>
          Reflect.get(globalThis, "fixture")?.waits()
        );
        expect(await page.evaluate(state)).toEqual({
          texts: [["Drawn", true]],
          located: [],
          requests: [],
          reports: [],
        });
        await page.evaluate((text) => {
          const f: typeof fixture = Reflect.get(globalThis, "fixture");
          f.render(text);
        }, text);
        // The editor of the replaced drawing asks for nothing.
        expect(await page.evaluate(state)).toEqual({
          texts: [[text ?? "Drawn", true]],
          located: [[1]],
          requests: ["snapshot", "join"],
          reports: [],
        });
      }
    });
  });
});
