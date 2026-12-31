import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, type Page, unitOnly } from "../../integration/browser.ts";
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

/** Loads a server drawing and leaves the core's paint under test control. */
async function drawing(
  visit: (page: Page) => Promise<void>,
  markup = "<main></main>",
) {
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
              `<!doctype html>${markup}<script type=module>import * as module from "/main.js";globalThis.fixture = module</script>`,
          }),
    );
    await visit(page);
  });
}

/** Navigation can finish before the fixture module has evaluated. */
async function openDrawing(page: Page, path: string) {
  await page.goto("https://shop.example/" + path);
  await page.waitForFunction(() => Reflect.has(globalThis, "fixture"));
}

describe("the server's drawing", { ignore: unitOnly }, () => {
  for (
    const [name, markup, opened] of [
      [
        "asks for a visible part before the first intersection report",
        "<main></main>",
        true,
      ],
      [
        "leaves a clipped part for the observer",
        '<main style="height:0;overflow:hidden"></main>',
        false,
      ],
      [
        "opens a visible part inside nested shadow roots",
        "<main data-shadow></main>",
        true,
      ],
      [
        "leaves a covered shadow host for the observer",
        '<main data-shadow></main><div style="position:fixed;inset:0"></div>',
        false,
      ],
    ] as const
  ) {
    it(
      name,
      () =>
        drawing(async (page) => {
          await page.addInitScript(() => {
            globalThis.IntersectionObserver = class
              extends IntersectionObserver {
              constructor() {
                super(() => {});
              }
            };
          });
          await openDrawing(page, "part");
          const result = await page.evaluate(() => {
            const f: typeof fixture = Reflect.get(globalThis, "fixture");
            return {
              opened: f.waits(),
              reports: f.reports,
            };
          });
          expect(await page.locator("cf-part").count()).toBe(1);
          expect(result).toEqual({ opened, reports: [] });
        }, markup),
    );
  }

  it("requests the visible part while the worker starts", () =>
    drawing(async (page) => {
      await openDrawing(page, "starting");
      expect(
        await page.evaluate(() => {
          const f: typeof fixture = Reflect.get(globalThis, "fixture");
          return f.startWorker();
        }),
      ).toBe(true);
      await page.waitForFunction(() => {
        const f: typeof fixture = Reflect.get(globalThis, "fixture");
        return f.waits();
      });
    }));

  for (
    const [path, reply, count] of [
      ["margin", "while the next screen waits", 1],
      ["queued", "ahead of a queued reply for the next screen", 2],
    ] as const
  ) {
    it("paints a visible part " + reply, () =>
      drawing(
        async (page) => {
          await openDrawing(page, path);
          await page.waitForFunction(() => {
            const f: typeof fixture = Reflect.get(globalThis, "fixture");
            return f.opened === 2;
          });
          expect(
            await page.evaluate(() => {
              const f: typeof fixture = Reflect.get(globalThis, "fixture");
              f.startWorker();
              return f.dispatchedBeforeMount;
            }),
          ).toBe(true);
          await page.waitForFunction((count) => {
            const f: typeof fixture = Reflect.get(globalThis, "fixture");
            return f.receivedParts === count && f.firstPaintAfter !== undefined;
          }, count);
          expect(
            await page.evaluate(() =>
              Reflect.get(globalThis, "fixture").firstPaintAfter
            ),
          ).toBe(1);
          expect((await page.evaluate(state)).reports).toEqual([]);
        },
        "<style>cf-part + cf-part { margin-top: 100vh }</style><main></main>",
      ));
  }

  it("keeps a plan limit in the place that reached it", () =>
    drawing(async (page) => {
      await openDrawing(page, "limit");
      await page.locator("cf-part", { hasText: "33554432 bytes" }).waitFor();
      expect((await page.evaluate(state)).reports).toEqual([]);
    }));
  it("opens a part again after a limit without a notice on its parent", () =>
    drawing(async (page) => {
      await page.goto("https://shop.example/retry");
      const notice = page.locator("cf-part").getByRole("status");
      await notice.waitFor();
      await page.evaluate(() => Reflect.get(globalThis, "fixture").retryPart());
      await page.waitForFunction(() =>
        Reflect.get(globalThis, "fixture").reopened
      );
      await page.evaluate(() =>
        Reflect.get(globalThis, "fixture").drawPart(false)
      );
      expect(await notice.count()).toBe(0);
      const result = await page.evaluate(state);
      expect(result.reports).toEqual([]);
      expect(result.texts[0]?.[0]).toBe("Current");
      expect(
        await page.evaluate(() => Reflect.get(globalThis, "fixture").retired),
      ).toEqual([]);
    }));
  it("keeps the part when the server refuses a window change", () =>
    drawing(async (page) => {
      await openDrawing(page, "part");
      await page.waitForFunction(() =>
        Reflect.get(globalThis, "fixture")?.waits()
      );
      await page.evaluate(() =>
        Reflect.get(globalThis, "fixture").drawPart(true)
      );
      await page.locator("cf-part").getByRole("status").waitFor();
      const result = await page.evaluate(state);
      expect(result.reports).toEqual([]);
      expect(result.texts[0]?.[0]).toBe("Current");
      expect(
        await page.evaluate(() => Reflect.get(globalThis, "fixture").retired),
      ).toEqual([]);
    }));
  it("retires an open part when the worker replaces its page", () =>
    drawing(async (page) => {
      await openDrawing(page, "part");
      await page.waitForFunction(() =>
        Reflect.get(globalThis, "fixture")?.waits()
      );
      const result = await page.evaluate(() => {
        const f: typeof fixture = Reflect.get(globalThis, "fixture");
        f.render("Replacement");
        return {
          retired: f.retired,
          reports: f.reports,
          parts: document.querySelectorAll("cf-part").length,
        };
      });
      expect(result.retired).toHaveLength(1);
      expect(result.retired).not.toContain(1);
      expect(result.parts).toBe(0);
      expect(result.reports).toEqual([]);
      expect((await page.evaluate(state)).texts).toEqual([[
        "Replacement",
        true,
      ]]);
    }));
  it("asks for an editor's address only after the core's first frame", () =>
    drawing(async (page) => {
      for (const text of [undefined, "Rendered"]) {
        await openDrawing(page, "");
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
    }));
});
