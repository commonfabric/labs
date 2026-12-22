/** Exercises the views Home embeds, and the gestures on them, in Chrome. */

import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { chrome, run, serve } from "../../client/integration/browser.ts";
import type * as Module from "../src/row/space-view.ts";

const home = "did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL";
const other = "did:peer:3zQmT4JxRtWPPM2TusnCTeLHX1oTXbt9y9LB3RzuGoYxvnQm";
const homeRoot = "ab".repeat(32);

type Page = Parameters<Parameters<typeof chrome>[0]>[0];

/** The plan now installed for the embedding instance. */
interface Installed {
  readonly lineage: string;
  readonly planHash: string;
}

/** What the page exposes to a test. */
interface Fixture {
  readonly calls: string[];
  show(count: number, plan?: string): Promise<void>;
  removeFirst(): Promise<void>;
}

/** The page's global object once {@link setup} has run. */
type Fixtured = typeof globalThis & { fixture?: Fixture };

let bundled: Promise<string> | undefined;

/** Bundles the shell module once for every test. */
function shellModule() {
  return bundled ??= run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "--frozen",
    "runtime/shell/src/row/space-view.ts",
  ]);
}

/** Opens a page whose shell module embeds a button from another space. */
async function withHome(
  test: (page: Page) => Promise<void>,
  page: { space?: string; lineage?: string; homeRoot?: string } = {},
  upgraded?: Installed,
) {
  const script = await shellModule();
  await serve(
    (request) =>
      new URL(request.url).pathname === "/shell.js"
        ? new Response(script, {
          headers: { "Content-Type": "text/javascript" },
        })
        : new Response(
          '<!doctype html><link rel="icon" href="data:,"><main></main>',
          { headers: { "Content-Type": "text/html" } },
        ),
    (origin) =>
      chrome(async (tab) => {
        await tab.goto(origin);
        await tab.evaluate(setup, {
          other,
          upgraded,
          page: {
            space: home,
            principal: home,
            instance: "11".repeat(32),
            description: {
              lineage: page.lineage ?? homeRoot,
              planHash: "original",
            },
            homeRoot: "homeRoot" in page ? page.homeRoot : homeRoot,
            ...(page.space && { space: page.space }),
          },
        });
        await test(tab);
      }),
  );
}

/** Runs in the page. The driver answers from constants. */
async function setup(options: {
  other: string;
  upgraded?: Installed;
  page: Parameters<typeof Module.SpaceViews.for>[0];
}) {
  const url = new URL("/shell.js", location.href).href;
  const { SpaceViews }: typeof Module = await import(url);
  const calls: string[] = [];
  const mounted: Promise<unknown>[] = [];
  const ui = {
    kind: "view",
    id: 1,
    name: "[UI]",
    parameters: [],
  };
  const connect = (space: string) =>
    Promise.resolve({
      driver: {
        resolve: () =>
          Promise.resolve({
            kind: "found",
            space: "22".repeat(32),
            entity: "33".repeat(32),
            target: { kind: "row", instance: "33".repeat(32) },
          }),
        describe: () =>
          Promise.resolve(
            space === options.page.space
              ? options.upgraded ?? options.page.description
              : { exports: [ui] },
          ),
      },
    });
  const views = SpaceViews.for(
    options.page,
    connect as unknown as Parameters<typeof SpaceViews.for>[1],
    (root, _sub, address) => {
      calls.push("mount");
      const button = document.createElement("button");
      button.textContent = "Commit";
      button.style.cssText = "width:200px;height:40px";
      for (const type of ["pointerdown", "keydown", "click"]) {
        button.addEventListener(type, () => calls.push(type));
      }
      const field = document.createElement("input");
      field.addEventListener("input", () => calls.push("input"));
      root.append(button, field);
      root.dataset.address = address;
      return Promise.resolve(() => {
        calls.push("close");
        return Promise.resolve();
      });
    },
  );
  const bindings: { dispose?(): void }[] = [];
  const main = document.querySelector("main")!;
  (globalThis as Fixtured).fixture = {
    calls,
    async show(count, plan = "original") {
      for (let at = 0; at < count; at++) {
        const section = document.createElement("section");
        const host = document.createElement("cf-space-view");
        host.style.display = "block";
        section.append(host);
        main.append(section);
        const binding = views?.bind(host, plan);
        if (!binding) continue;
        bindings.push(binding);
        const drawn = new Promise((resolve) =>
          new MutationObserver((_, observer) => {
            if (!host.querySelector("button")) return;
            observer.disconnect();
            resolve(undefined);
          }).observe(host, { childList: true, subtree: true })
        );
        binding.write(`cf://${location.host}/${options.other}/~root`);
        mounted.push(drawn);
      }
      await Promise.all(mounted);
    },
    removeFirst() {
      bindings.shift()?.dispose?.();
      return Promise.resolve();
    },
  };
}

const calls = (page: Page) =>
  page.evaluate(() => (globalThis as Fixtured).fixture!.calls);
const show = (page: Page, count = 1, plan?: string) =>
  page.evaluate(
    ([count, plan]) => (globalThis as Fixtured).fixture!.show(count, plan),
    [count, plan] as const,
  );

describe("T-CLIENT-36 space views", () => {
  it("draws the other space's view in the person's own Home and commits a visible click", () =>
    withHome(async (page) => {
      await show(page);
      await page.getByRole("button", { name: "Commit" }).click();
      await page.getByRole("textbox").pressSequentially("ab");
      expect(await calls(page)).toEqual([
        "mount",
        "pointerdown",
        "click",
        "input",
        "input",
      ]);
    }));

  for (
    const [name, options] of [
      ["another person's space under Home's lineage", { space: other }],
      ["another pattern in the person's own space", {
        lineage: "cd".repeat(32),
      }],
      ["a deployment that names no Home", { homeRoot: undefined }],
    ] as const
  ) {
    it(`draws nothing for ${name}`, () =>
      withHome(async (page) => {
        await show(page);
        expect(await calls(page)).toEqual([]);
        expect(await page.locator("main").innerText()).toBe("");
      }, options));
  }

  it("refuses a template of another plan and accepts an upgraded Home", async () => {
    await withHome(async (page) => {
      await show(page, 1, "borrowed");
      expect(await calls(page)).toEqual([]);
      expect(await page.locator("main").innerText()).toContain("unavailable");
    });
    await withHome(
      async (page) => {
        await show(page, 1, "next");
        expect(await calls(page)).toEqual(["mount"]);
      },
      {},
      { lineage: homeRoot, planHash: "next" },
    );
  });

  it("holds four views at a time", () =>
    withHome(async (page) => {
      await show(page, 5);
      expect((await calls(page)).filter((call) => call === "mount").length)
        .toBe(4);
      const retry = page.getByRole("button", { name: "Retry" });
      expect(await retry.count()).toBe(1);
      await page.evaluate(() =>
        (globalThis as Fixtured).fixture!.removeFirst()
      );
      await retry.click();
      await retry.waitFor({ state: "detached" });
      expect((await calls(page)).filter((call) => call === "mount").length)
        .toBe(5);
    }));

  it("refuses pointer and keyboard use of a view its surroundings hide", () =>
    withHome(async (page) => {
      await show(page);
      for (
        const css of [
          "opacity:0.01",
          "opacity:0.9",
          "overflow:hidden;height:30px",
          "overflow:hidden;width:60px",
          "overflow:auto;height:12px",
          "width:40px",
        ]
      ) {
        await page.evaluate((css) => {
          document.querySelector("section")!.style.cssText = css;
          document.querySelector("input")!.blur();
        }, css);
        const box = (await page.locator("button").boundingBox())!;
        await page.mouse.click(box.x + 8, box.y + 8);
        await page.locator("button").focus();
        await page.keyboard.press("Enter");
        await page.getByRole("textbox").focus();
        await page.keyboard.type("a");
        expect(await calls(page), css).toEqual(["mount"]);
      }
    }));

  for (
    const [name, css] of [
      ["another element", "inset:0 0 0 24px;background:white"],
      [
        "an element that lets clicks through",
        "inset:0;background:white;pointer-events:none",
      ],
      [
        "another element's shadow",
        "left:0;bottom:-4px;width:1px;height:1px;box-shadow:0 0 0 900px white",
      ],
    ]
  ) {
    it(`refuses use of a view covered by ${name}`, () =>
      withHome(async (page) => {
        await show(page);
        await page.evaluate((css) => {
          const section = document.querySelector("section")!;
          section.style.position = "relative";
          const cover = document.createElement("div");
          cover.style.cssText = "position:absolute;" + css;
          section.append(cover);
        }, css);
        const box = (await page.locator("button").boundingBox())!;
        await page.mouse.click(box.x + 8, box.y + 8);
        await page.locator("button").focus();
        await page.keyboard.press("Enter");
        expect(await calls(page)).toEqual(["mount"]);
      }));
  }

  it("accepts use of a view beside an element with an ordinary shadow", () =>
    withHome(async (page) => {
      await show(page);
      await page.evaluate(() => {
        const card = document.createElement("div");
        card.style.cssText = "height:40px;box-shadow:0 2px 8px gray";
        document.querySelector("section")!.after(card);
      });
      await page.getByRole("button", { name: "Commit" }).click();
      expect(await calls(page)).toEqual(["mount", "pointerdown", "click"]);
    }));

  it("accepts use of a view whose own components pass clicks through", () =>
    withHome(async (page) => {
      await show(page);
      await page.evaluate(() => {
        const component = document.createElement("div");
        component.style.cssText = "position:absolute;inset:0";
        component.style.pointerEvents = "none";
        component.attachShadow({ mode: "open" }).innerHTML =
          '<p style="position:absolute;inset:0;pointer-events:none">';
        document.querySelector(".row-inline-space")!.append(component);
      });
      await page.getByRole("button", { name: "Commit" }).click();
      expect(await calls(page)).toEqual(["mount", "pointerdown", "click"]);
    }));

  it("accepts use of a view the person has scrolled partly out of sight", () =>
    withHome(async (page) => {
      await show(page);
      await page.evaluate(() => {
        const section = document.querySelector("section")!;
        section.style.cssText = "overflow:auto;height:120px";
        const filler = document.createElement("div");
        filler.style.height = "400px";
        section.append(filler);
        section.scrollTop = 10;
      });
      await page.getByRole("button", { name: "Commit" }).click();
      expect(await calls(page)).toEqual(["mount", "pointerdown", "click"]);
    }));
});
