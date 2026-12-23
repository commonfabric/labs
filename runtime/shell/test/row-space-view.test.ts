/** Exercises the views a pattern embeds, and the gestures on them, in Chrome. */

import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { chrome, run, serve } from "../../client/integration/browser.ts";
import type * as Components from "../../ui/src/v2/row-components.ts";
import type * as Module from "../src/row/space-view.ts";

const other = "did:peer:3zQmT4JxRtWPPM2TusnCTeLHX1oTXbt9y9LB3RzuGoYxvnQm";

type Page = Parameters<Parameters<typeof chrome>[0]>[0];

/** What the page exposes to a test. */
interface Fixture {
  readonly calls: string[];
  /** Embeds this many instances, in the view last drawn when `nested`. */
  show(count: number, nested?: boolean): Promise<void>;

  /** Embeds the instance of the given name and waits for a result. */
  showInstance(name: string, nested?: boolean): Promise<void>;

  removeFirst(): Promise<void>;

  /** Asks one element for an instance that fails, then for another. */
  replaceFailing(): Promise<void>;

  /** Closes every view, as leaving the page does. */
  close(): Promise<void>;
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

let components: Promise<string> | undefined;

/** Bundles the registered components once for every test. */
function componentModule() {
  return components ??= run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "--frozen",
    "runtime/ui/src/v2/row-components.ts",
  ]);
}

/** Opens a page whose shell module embeds instances that hold a button. */
async function withPage(test: (page: Page) => Promise<void>) {
  const scripts = new Map([
    ["/shell.js", shellModule],
    ["/components.js", componentModule],
  ]);
  await serve(
    async (request) => {
      const script = scripts.get(new URL(request.url).pathname);
      return script
        ? new Response(await script(), {
          headers: { "Content-Type": "text/javascript" },
        })
        : new Response(
          '<!doctype html><link rel="icon" href="data:,"><main></main>',
          { headers: { "Content-Type": "text/html" } },
        );
    },
    (origin) =>
      chrome(async (tab) => {
        await tab.goto(origin);
        await tab.evaluate(setup, other);
        await test(tab);
      }),
  );
}

/** Runs in the page. The driver answers from constants. */
async function setup(other: string) {
  const url = new URL("/shell.js", location.href).href;
  const { SpaceViews }: typeof Module = await import(url);
  const calls: string[] = [];
  const ui = {
    kind: "view",
    id: 1,
    name: "[UI]",
    parameters: [],
  };
  const failing = Promise.withResolvers<never>();
  const connect = () =>
    Promise.resolve({
      driver: {
        // The last segment of an address names its instance.
        resolve: (address: string) => {
          const entity = address.split("/").at(-1);
          return entity === "failing" ? failing.promise : Promise.resolve({
            kind: "found",
            space: "22".repeat(32),
            entity,
            target: { kind: "instance" },
          });
        },
        // The view of `delegate` belongs to the instance `one`.
        describe: (instance: string) =>
          Promise.resolve({
            exports: [
              instance === "delegate"
                ? { ...ui, origin: { instance: "one" } }
                : ui,
            ],
          }),
      },
    });
  type Bind = InstanceType<typeof SpaceViews>["bind"];
  let innermost: { root: HTMLElement; bind: Bind } | undefined;
  const views = new SpaceViews(
    { space: "22".repeat(32), instance: "page" },
    connect as unknown as ConstructorParameters<typeof SpaceViews>[1],
    (root, _sub, address, onSpaceView) => {
      calls.push("mount");
      const button = document.createElement("button");
      button.textContent = "Commit";
      button.style.cssText = "width:200px;height:40px";
      for (const type of ["pointerdown", "keydown", "click"]) {
        button.addEventListener(type, () => calls.push(type));
      }
      const field = document.createElement("input");
      for (const type of ["input", "compositionstart"]) {
        field.addEventListener(type, () => calls.push(type));
      }
      root.append(button, field);
      innermost = { root, bind: onSpaceView };
      if (address.endsWith("/refused")) return Promise.resolve(undefined);
      return Promise.resolve(() => {
        calls.push("close");
        return Promise.resolve();
      });
    },
  );
  const bindings: { dispose?(): void }[] = [];
  const main = document.querySelector("main")!;
  let shown = 0;
  async function showInstance(name: string, nested = false) {
    const section = document.createElement("section");
    const host = document.createElement("cf-space-view");
    host.style.display = "block";
    section.append(host);
    const parent = nested ? innermost! : { root: main, bind: views.bind };
    parent.root.append(section);
    const binding = parent.bind(
      host as unknown as Parameters<Bind>[0],
    )!;
    bindings.push(binding);
    if (name === "replaced") {
      binding.write(`cf://${location.host}/${other}/failing`);
    }
    const drawn = new Promise((resolve) =>
      new MutationObserver((_, observer) => {
        if (!host.querySelector("button")) return;
        observer.disconnect();
        resolve(undefined);
      }).observe(host, { childList: true, subtree: true })
    );
    binding.write(`cf://${location.host}/${other}/${name}`);
    await drawn;
  }
  (globalThis as Fixtured).fixture = {
    calls,
    showInstance,
    async show(count, nested) {
      for (let at = 0; at < count; at++) {
        await showInstance(`instance${++shown}`, nested);
      }
    },
    removeFirst() {
      bindings.shift()?.dispose?.();
      return Promise.resolve();
    },
    async replaceFailing() {
      await showInstance("replaced");
      failing.reject(new Error("unavailable"));
    },
    close: () => views.close(),
  };
}

const calls = (page: Page) =>
  page.evaluate(() => (globalThis as Fixtured).fixture!.calls);
const show = (page: Page, count = 1, nested = false) =>
  page.evaluate(
    ([count, nested]) => (globalThis as Fixtured).fixture!.show(count, nested),
    [count, nested] as const,
  );
const showInstance = (page: Page, name: string, nested = false) =>
  page.evaluate(
    ([name, nested]) =>
      (globalThis as Fixtured).fixture!.showInstance(name, nested),
    [name, nested] as const,
  );

/** Adds something to drag beside the view, or in it, and a place to drop it. */
const addDragging = (page: Page, source: "beside" | "within") =>
  page.evaluate(async (source) => {
    const url = new URL("/components.js", location.href).href;
    const { registerRowComponents }: typeof Components = await import(url);
    registerRowComponents();
    const { calls } = (globalThis as Fixtured).fixture!;
    const view = document.querySelector(".row-inline-space")!;
    const item = document.createElement("cf-drag-source");
    item.cell = "row";
    item.type = "A topic title";
    item.textContent = "Drag me";
    item.style.cssText = "width:120px;height:40px";
    const zone = document.createElement("cf-drop-zone");
    zone.textContent = "Drop here";
    zone.style.cssText = "width:200px;height:60px";
    for (const type of ["cf-drag-enter", "cf-drag-leave", "cf-drop"]) {
      zone.addEventListener(type, () => calls.push(type));
    }
    item.addEventListener("cf-drag-end", () => calls.push("cf-drag-end"));
    view.append(zone);
    if (source === "within") view.append(item);
    else document.querySelector("main")!.after(item);
    await Promise.all([item.updateComplete, zone.updateComplete]);
  }, source);

/** Drags from the item's corner to a point this far from the target's. */
async function drag(page: Page, target: string, across: number, down: number) {
  const from = (await page.locator("cf-drag-source").boundingBox())!;
  const to = (await page.locator(target).boundingBox())!;
  await page.mouse.move(from.x + 4, from.y + 2);
  await page.mouse.down();
  await page.mouse.move(to.x + across, to.y + down, { steps: 4 });
  await page.mouse.up();
}

const mounts = async (page: Page) =>
  (await calls(page)).filter((call) => call === "mount").length;

describe("T-CLIENT-38 space views", () => {
  it("draws another instance's view and commits a visible click", () =>
    withPage(async (page) => {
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

  it("draws a view inside an embedded view and commits a click there", () =>
    withPage(async (page) => {
      await show(page);
      await show(page, 1, true);
      await page.getByRole("button", { name: "Commit" }).nth(1).click();
      expect(await calls(page)).toEqual([
        "mount",
        "mount",
        "pointerdown",
        "click",
      ]);
    }));

  it("refuses a view that would contain itself and draws it beside itself", () =>
    withPage(async (page) => {
      await showInstance(page, "page");
      expect(await mounts(page)).toBe(0);
      await showInstance(page, "one");
      await showInstance(page, "one", true);
      expect(await mounts(page)).toBe(1);
      expect(await page.getByText("already open around it").count()).toBe(2);
      await showInstance(page, "one");
      expect(await mounts(page)).toBe(2);
    }));

  it("refuses the instance whose view a delegating one already shows", () =>
    withPage(async (page) => {
      await showInstance(page, "delegate");
      await showInstance(page, "one", true);
      expect(await mounts(page)).toBe(1);
      expect(await page.getByText("already open around it").count()).toBe(1);
    }));

  it("closes a view whose element first asked for one that failed", () =>
    withPage(async (page) => {
      await page.evaluate(() =>
        (globalThis as Fixtured).fixture!.replaceFailing()
      );
      await page.evaluate(() => (globalThis as Fixtured).fixture!.close());
      expect(await calls(page)).toEqual(["mount", "close"]);
    }));

  it("counts no view that the server refused against the limit", () =>
    withPage(async (page) => {
      await page.evaluate(async () => {
        const { showInstance } = (globalThis as Fixtured).fixture!;
        for (let at = 0; at < 33; at++) await showInstance("refused");
      });
      expect(await mounts(page)).toBe(33);
    }));

  it("bounds the depth of views and their number on a page", () =>
    withPage(async (page) => {
      await show(page);
      for (let depth = 2; depth <= 5; depth++) await show(page, 1, true);
      expect(await mounts(page)).toBe(4);
      await show(page, 29);
      expect(await mounts(page)).toBe(32);
      const retry = page.getByRole("button", { name: "Retry" }).last();
      await page.evaluate(() =>
        (globalThis as Fixtured).fixture!.removeFirst()
      );
      await retry.click();
      await page.waitForFunction(() =>
        (globalThis as Fixtured).fixture!.calls
          .filter((call) => call === "mount").length === 33
      );
    }));

  it("refuses use of an inner view that the view around it hides", () =>
    withPage(async (page) => {
      await show(page);
      await show(page, 1, true);
      await page.evaluate(() => {
        const inner = document.querySelector("section section");
        (inner as HTMLElement).style.opacity = "0.01";
      });
      const button = page.getByRole("button", { name: "Commit" });
      await button.nth(1).click();
      expect(await calls(page)).toEqual(["mount", "mount"]);
      await button.first().click();
      expect(await calls(page)).toEqual([
        "mount",
        "mount",
        "pointerdown",
        "click",
      ]);
    }));

  it("takes a guest frame out of use while its surroundings hide it", () =>
    withPage(async (page) => {
      await show(page);
      await page.evaluate(() => {
        const guest = document.createElement("cf-iframe");
        guest.style.cssText = "display:block;width:300px;height:100px";
        const frame = document.createElement("iframe");
        frame.srcdoc = "<input>";
        guest.attachShadow({ mode: "open" }).append(frame);
        document.querySelector(".row-inline-space")!.append(guest);
      });
      const inert = (expected: boolean) =>
        page.waitForFunction(
          (expected) =>
            (document.querySelector("cf-iframe") as HTMLElement).inert ===
              expected,
          expected,
        );
      const style = (css: string) =>
        page.evaluate((css) => {
          document.querySelector("section")!.style.cssText = css;
        }, css);
      await inert(false);
      await style("opacity:0.01");
      await inert(true);
      await style("");
      await inert(false);
      await style("overflow:hidden;height:30px");
      await inert(true);
      await style("");
      await inert(false);

      const field = page.frameLocator("cf-iframe iframe").getByRole("textbox");
      const left = () =>
        page.waitForFunction(() =>
          document.activeElement?.localName !== "cf-iframe"
        );
      await field.focus();
      await page.keyboard.type("a");
      await style("opacity:0.01");
      await left();
      await page.keyboard.type("b");
      await style("");
      await inert(false);

      // Scrolling past a frame leaves it available to a screen reader, and
      // only ends typing in it.
      await page.evaluate(() => {
        document.querySelector("main")!.style.marginBottom = "4000px";
      });
      await field.focus();
      await page.keyboard.type("c");
      await page.evaluate(() => scrollTo(0, 3000));
      await left();
      await inert(false);
      await page.keyboard.type("d");
      expect((await field.inputValue()).split("").sort().join("")).toBe("ac");
    }));

  it("accepts use of a narrow view and refuses one too narrow to read", () =>
    withPage(async (page) => {
      await show(page);
      await page.evaluate(() => {
        for (const control of document.querySelectorAll("button,input")) {
          (control as HTMLElement).style.width = "100%";
        }
      });
      const click = async (width: string) => {
        await page.evaluate((width) => {
          document.querySelector("section")!.style.width = width;
        }, width);
        const box = (await page.locator("button").boundingBox())!;
        await page.mouse.click(box.x + 4, box.y + 8);
      };
      await click("8px");
      expect(await calls(page)).toEqual(["mount"]);
      await click("100px");
      expect(await calls(page)).toEqual(["mount", "pointerdown", "click"]);
    }));

  it("refuses pointer and keyboard use of a view its surroundings hide", () =>
    withPage(async (page) => {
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
        await page.keyboard.press("Escape");
        await page.keyboard.press("Tab");
        expect(await page.evaluate(() => document.activeElement?.localName))
          .toBe("input");
        await page.keyboard.type("a");
        expect(await calls(page), css).toEqual(["mount"]);
      }
    }));

  it("refuses text an input method composes in a hidden view", () =>
    withPage(async (page) => {
      await show(page);
      const compose = async (text: string) => {
        await page.getByRole("textbox").focus();
        const devtools = await page.context().newCDPSession(page);
        await devtools.send("Input.imeSetComposition", {
          text,
          selectionStart: 1,
          selectionEnd: 1,
        });
        await devtools.detach();
      };
      await page.evaluate(() => {
        document.querySelector("section")!.style.opacity = "0.01";
      });
      await compose("a");
      expect(await calls(page)).toEqual(["mount"]);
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
      withPage(async (page) => {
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

  it("accepts use of a tall view in a scrolling box", () =>
    withPage(async (page) => {
      await show(page);
      await page.evaluate(() => {
        const filler = document.createElement("div");
        filler.style.height = "900px";
        document.querySelector(".row-inline-space")!.append(filler);
        document.querySelector("section")!.style.cssText =
          "overflow:auto;height:120px";
      });
      await page.getByRole("button", { name: "Commit" }).click();
      expect(await calls(page)).toEqual(["mount", "pointerdown", "click"]);
    }));

  it("refuses use of a view of which a scrolling box shows a sliver", () =>
    withPage(async (page) => {
      await show(page);
      await page.evaluate(() => {
        const section = document.querySelector("section")!;
        section.style.cssText = "overflow:auto;height:200px";
        const filler = document.createElement("div");
        filler.style.height = "180px";
        section.prepend(filler);
      });
      const box = (await page.locator("button").boundingBox())!;
      await page.mouse.click(box.x + 8, box.y + 8);
      expect(await calls(page)).toEqual(["mount"]);
    }));

  it("accepts use of a view in a clipping box that itself is cut off", () =>
    withPage(async (page) => {
      await show(page);
      await page.evaluate(() => {
        const section = document.querySelector("section")!;
        section.style.cssText = "overflow:hidden;height:900px";
        document.querySelector("main")!.style.cssText =
          "overflow:hidden;height:200px";
      });
      await page.getByRole("button", { name: "Commit" }).click();
      expect(await calls(page)).toEqual(["mount", "pointerdown", "click"]);
    }));

  it("keeps the content of a view off the pattern around it", () =>
    withPage(async (page) => {
      await show(page);
      await page.evaluate(() => {
        const { calls } = (globalThis as Fixtured).fixture!;
        const cover = document.createElement("div");
        cover.style.cssText =
          "position:absolute;left:0;top:0;width:3000px;height:3000px;" +
          "z-index:1000";
        cover.addEventListener("click", () => calls.push("covered"));
        document.querySelector(".row-inline-space")!.append(cover);
        const around = document.createElement("button");
        around.textContent = "Around";
        around.addEventListener("click", () => calls.push("around"));
        document.querySelector("section")!.after(around);
      });
      const box = (await page.getByRole("button", { name: "Around" })
        .boundingBox())!;
      await page.mouse.click(box.x + 8, box.y + 8);
      expect(await calls(page)).toEqual(["mount", "around"]);
    }));

  it("shows a dialog of a view outside the view's edge and accepts its use", () =>
    withPage(async (page) => {
      await show(page);
      await page.evaluate(() => {
        const { calls } = (globalThis as Fixtured).fixture!;
        const dialog = document.createElement("dialog");
        dialog.style.cssText = "top:300px;margin:0";
        const confirm = document.createElement("button");
        confirm.textContent = "Confirm";
        confirm.addEventListener("click", () => calls.push("confirm"));
        dialog.append(confirm);
        document.querySelector(".row-inline-space")!.append(dialog);
        dialog.showModal();
      });
      const box = (await page.getByRole("button", { name: "Confirm" })
        .boundingBox())!;
      expect(box.y).toBeGreaterThan(300);
      await page.mouse.click(box.x + 8, box.y + 8);
      expect(await calls(page)).toEqual(["mount", "confirm"]);
    }));

  it("accepts a drop on a view and refuses one its surroundings hide", () =>
    withPage(async (page) => {
      await show(page);
      await addDragging(page, "beside");
      await drag(page, "cf-drop-zone", 20, 20);
      const dropped = [
        "mount",
        "cf-drag-enter",
        "cf-drag-leave",
        "cf-drag-end",
        "cf-drop",
      ];
      await page.waitForFunction(
        (count) => (globalThis as Fixtured).fixture!.calls.length === count,
        dropped.length,
      );
      expect(await calls(page)).toEqual(dropped);
      await page.evaluate(() => {
        document.querySelector("section")!.style.opacity = "0.01";
      });
      await drag(page, "cf-drop-zone", 20, 20);
      expect(await calls(page)).toEqual([...dropped, "cf-drag-end"]);
    }));

  it("ends a drag in a view although its preview covers the item", () =>
    withPage(async (page) => {
      await show(page);
      await addDragging(page, "within");
      await drag(page, "cf-drag-source", 12, 2);
      expect(await calls(page)).toEqual(["mount", "cf-drag-end"]);
    }));

  it("accepts use of a view beside an element with an ordinary shadow", () =>
    withPage(async (page) => {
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
    withPage(async (page) => {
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
    withPage(async (page) => {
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
