/// <reference path="./review-press.fixture.ts" />
/** Presses reviewed controls in Chrome that a person could not see. */

import { expect } from "@std/expect";
import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import type { Change } from "../src/render/mod.ts";
import { insert, mount, setHole } from "../test/fixtures.ts";
import { chrome, run, serve, unitOnly } from "./browser.ts";

const share = "section > button:nth-of-type(1)";
const labeled = "section > button:nth-of-type(2)";

const list = { instance: 1, list: 0 };

describe("review-press", { ignore: unitOnly }, () => {
  it("counts a press only on what a person could see", async () => {
    // One page serves all cases. It is loaded again for each.
    const script = await run(Deno.execPath(), [
      "bundle",
      "--platform",
      "browser",
      "runtime/client/integration/review-press.fixture.ts",
    ]);
    await serve(
      () =>
        new Response("<!doctype html><body style='margin:0'><main></main>", {
          headers: { "content-type": "text/html" },
        }),
      (origin) =>
        chrome(async (page) => {
          const failures: Error[] = [];
          await page.goto(origin);
          for (const [name, check] of Object.entries(cases)) {
            await page.reload();
            await page.addScriptTag({ type: "module", content: script });
            await page.locator("body[data-ready]").waitFor({
              state: "attached",
            });
            const press = new Press(page);
            await press.apply([
              mount(1, 1),
              setHole(1, 0, "Send 20 euros"),
              setHole(1, 1, "to Ana"),
              setHole(1, 2, "3 waiting"),
            ]);
            try {
              await check(press, page);
            } catch (error) {
              failures.push(new Error(name, { cause: error }));
            }
          }
          if (failures.length) throw new AggregateError(failures);
        }),
    );
  });
});

/** One page with its controls, and what the presses on it did. */
class Press {
  readonly #page: Page;

  constructor(page: Page) {
    this.#page = page;
  }

  apply(changes: Change[]) {
    return this.#page.evaluate(
      (changes) => document.pressApi.apply(changes),
      changes,
    );
  }

  cover(selector: string, style: string, content = "") {
    return this.#page.locator(selector).evaluate(
      (element, [style, content]) =>
        document.pressApi.cover(element, style, content),
      [style, content],
    );
  }

  /** Presses the middle of an element, whatever is over it. */
  async click(selector: string) {
    const box = (await this.#page.locator(selector).boundingBox())!;
    await this.#page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  }

  /** Moves the focus without the scroll that makes the element visible. */
  focus(selector: string) {
    return this.#page.locator(selector).evaluate((element) =>
      (element as HTMLElement).focus({ preventScroll: true })
    );
  }

  async style(selector: string, style: string) {
    await this.#page.locator(selector).evaluate(
      (element, style) => element.setAttribute("style", style),
      style,
    );
  }

  /** Expects what the presses since the last call did. */
  async expect(expected: { pressed?: string[]; refused?: string[] }) {
    const { pressed = [], refused = [] } = expected;
    expect(
      await this.#page.evaluate(() => {
        const { pressed, refused } = document.pressApi;
        return { pressed: pressed.splice(0), refused: refused.splice(0) };
      }),
    ).toEqual({ pressed, refused });
  }
}

const sent = { pressed: ["Send 20 euros to Ana"] };
const covered = { refused: ["covered"] };
const changed = { refused: ["changed"] };

const cases: Record<string, (press: Press, page: Page) => Promise<void>> = {
  async "membership displays name the audience, period and effect"(
    _press,
    page,
  ) {
    await page.evaluate(() => {
      const [accessSubject, accessSpace] = document.pressApi.people();
      for (
        const fields of [
          { accessAct: "take", accessSubject },
          { accessAct: "delete", accessMembers: 5 },
          { accessAct: "give", accessRole: "reader", accessSubject },
          {
            accessAct: "link",
            accessRole: "writer",
            accessLimit: 20,
            accessUntil: Date.UTC(2040, 2, 2, 15),
          },
        ]
      ) {
        const display = document.createElement("cf-access");
        Object.assign(display, { accessSpace }, fields);
        document.querySelector("main")!.append(display);
      }
    });
    const displays = page.locator("cf-access article[data-shown]");
    await displays.nth(3).waitFor();
    const [take, remove, grant, link] = await displays.allInnerTexts();
    expect(take).toContain("Ben from Family");
    expect(remove).toBe("Delete Family, for all 5 members");
    expect(grant).toContain("can read · Family and everything already in it");
    expect(link).toContain("Whoever opens the link, up to 20 people, until");
    expect(link).toContain("2040");
    expect(link).toContain("can read and change · Family");
    await page.locator("cf-access").nth(3).evaluate((element) => {
      Object.assign(element, {
        accessAct: "delete",
        accessRole: false,
        accessUntil: false,
        accessLimit: undefined,
        accessMembers: 2,
      });
    });
    expect(await displays.nth(3).innerText()).toBe(
      "Delete Family, for all 2 members",
    );
  },

  async "a stored act changes case without retaining a previous subject"(
    press,
    page,
  ) {
    const [person, space] = await page.evaluate(() =>
      document.pressApi.people()
    );
    const absent = { tag: 1, payload: false };
    const button = "button:has(cf-access)";
    const display = page.locator("cf-access article[data-shown]");
    await press.apply([
      mount(10, 10),
      setHole(10, 0, "invite"),
      setHole(10, 1, space),
      setHole(10, 2, { tag: 0, payload: person }),
      setHole(10, 3, { tag: 0, payload: "reader" }),
      setHole(10, 4, absent),
      setHole(10, 5, absent),
      setHole(10, 6, absent),
    ]);
    expect(await display.innerText()).toContain("Ben");
    await press.click(button);
    await press.expect({
      pressed: [`invite ${space} ${person} reader false false false`],
    });
    await press.apply([
      setHole(10, 0, "delete"),
      setHole(10, 2, absent),
      setHole(10, 3, absent),
      setHole(10, 6, { tag: 0, payload: 5 }),
    ]);
    expect(await display.innerText()).toBe("Delete Family, for all 5 members");
    await press.click(button);
    await press.expect({
      pressed: [`delete ${space} false false false false 5`],
    });
  },

  async "membership changes show the host's names and stay visible for the press"(
    press,
    page,
  ) {
    const [person, space, other, proved, mismatch] = await page.evaluate(() =>
      document.pressApi.people()
    );
    const button = "button:has(cf-access)";
    const display = page.locator("cf-access article[data-shown]");
    await press.apply([
      mount(9, 9),
      setHole(9, 0, "invite"),
      setHole(9, 1, person),
      setHole(9, 2, "writer"),
      setHole(9, 3, space),
    ]);
    await press.style(
      button,
      "color:transparent;--cf-theme-color-primary:white;font-size:1px",
    );
    const words = await display.innerText();
    expect(words).toContain("Ben");
    expect(words).toContain("can read and change");
    expect(words).toContain("Family and everything already in it");
    expect(words).not.toContain("Mallory");
    expect(
      await display.evaluate((el) => {
        const style = getComputedStyle(el);
        return [style.color, style.backgroundColor, style.fontSize];
      }),
    ).toEqual(["rgb(20, 33, 54)", "rgb(255, 255, 255)", "16px"]);
    await press.click(button);
    await press.expect({ pressed: [`invite ${person} writer ${space}`] });
    await page.locator(button).hover({ position: { x: 3, y: 3 } });
    await page.mouse.down();
    await press.apply([setHole(9, 1, other)]);
    expect(await display.innerText()).toContain(
      "Not known to you · " + other.slice(-6),
    );
    await press.apply([setHole(9, 1, person)]);
    await display.waitFor();
    await page.mouse.up();
    await press.expect(changed);
    await press.focus(button);
    await page.keyboard.down("Space");
    await press.apply([setHole(9, 2, "owner")]);
    expect(await display.innerText()).toContain(
      "can do everything, also remove you",
    );
    await press.apply([setHole(9, 2, "writer")]);
    await page.keyboard.up("Space");
    await press.expect(changed);
    const described = await page.locator(button).getAttribute(
      "aria-describedby",
    );
    expect(described).toBe(await page.locator("cf-access").getAttribute("id"));
    await page.locator(button).evaluate((element) => {
      element.removeAttribute("aria-label");
      element.setAttribute(
        "aria-describedby",
        "other " + element.getAttribute("aria-describedby"),
      );
    });
    await press.apply([setHole(9, 2, "reader")]);
    expect(await page.locator("cf-access").getAttribute("id")).toBeNull();
    expect(await page.locator(button).getAttribute("aria-describedby")).toBe(
      "other",
    );
    await press.apply([setHole(9, 2, "writer")]);
    await page.keyboard.down("Space");
    await page.evaluate(() => document.pressApi.rename("Benjamin"));
    expect(await display.innerText()).toContain("Benjamin");
    await page.evaluate(() => document.pressApi.rename("Ben"));
    await page.keyboard.up("Space");
    await press.expect(changed);
    await press.apply([setHole(9, 1, proved)]);
    expect(await display.innerText()).toContain("Ana · Not known to you");
    await press.apply([setHole(9, 1, mismatch)]);
    expect(await display.innerText()).toContain(
      "Not known to you · " + mismatch.slice(-6),
    );
    await press.apply([setHole(9, 3, other)]);
    expect(await display.count()).toBe(0);
    await page.locator(button).press("Enter");
    await press.expect(covered);
    await press.apply([setHole(9, 3, space), setHole(9, 1, person)]);
    await display.waitFor();
    await press.style("cf-access", "display:none");
    await page.locator(button).press("Enter");
    await press.expect(covered);
    await press.style("cf-access", "");
    await press.cover("cf-access", "background:white;pointer-events:none");
    await page.locator(button).press("Enter");
    await press.expect(covered);
  },

  async "a control in plain sight, by pointer and by key"(press, page) {
    await press.click(share);
    await press.expect(sent);
    await page.locator(share).press("Enter");
    await press.expect(sent);
    await page.locator(share).press("Space");
    await press.expect(sent);
  },

  async "a click without a press before it, as by a screen reader"(
    press,
    page,
  ) {
    // Enter in a field of a form makes the browser click the button.
    const button = page.locator(share);
    await button.evaluate((element) => {
      const form = document.createElement("form");
      form.id = "form";
      form.onsubmit = () => false;
      const field = document.createElement("input");
      field.setAttribute("form", "form");
      element.setAttribute("form", "form");
      document.body.append(form, field);
    });
    await page.locator("body > input").press("Enter");
    await press.expect(sent);
    await press.cover(share, "pointer-events:none;background:#fff");
    await page.locator("body > input").press("Enter");
    await press.expect(covered);
    // A click by a script is not a press.
    await button.evaluate((element) => (element as HTMLElement).click());
    await press.expect({});
  },

  async "a cover that lets the pointer through"(press, page) {
    await press.cover(
      share,
      "pointer-events:none;background:#fff",
      "Say hello",
    );
    await press.click(share);
    await press.expect(covered);
    await page.locator(share).press("Enter");
    await press.expect(covered);
    await page.locator(share).press("Space");
    await press.expect(covered);
  },

  async "a cover that hides nothing"(press) {
    await press.cover(share, "pointer-events:none");
    await press.click(share);
    await press.expect(sent);
  },

  async "a covered value outside of the control"(press) {
    await press.cover("p", "background:#fff;width:40px");
    await press.click(share);
    await press.expect(covered);
    // The second button does not confirm the amount.
    await press.click(labeled);
    await press.expect({ pressed: ["to Ana"] });
  },

  async "paint containment clips a control even with visible overflow"(
    press,
    page,
  ) {
    for (const contain of ["paint", "content", "strict"]) {
      await press.style(
        "section",
        "height:1px;overflow:visible;contain:" + contain,
      );
      await page.locator(share).press("Enter");
      await press.expect(covered);
    }
    await press.style("section", "height:1px;contain:layout");
    await page.locator(share).press("Enter");
    await press.expect(sent);
  },

  async "paint containment clips a descendant shadow"(press, page) {
    await press.cover(
      "p",
      "pointer-events:none;height:0;box-shadow:0 0 0 400px #ffffff",
    );
    await page.locator("#cover").evaluate((cover) => {
      const parent = document.createElement("div");
      parent.style.cssText =
        "position:absolute;left:0;top:0;width:1px;height:1px;contain:paint";
      document.body.append(parent);
      parent.append(cover);
    });
    await press.click(share);
    await press.expect(sent);
  },

  async "a shadow over the control"(press, page) {
    await press.cover(
      "p",
      "pointer-events:none;height:0;box-shadow:0 0 0 400px #ffffff",
    );
    await press.click(share);
    await press.expect(covered);
    // One soft shadow leaves a text beside it legible. Many do not.
    for (const [count, result] of [[1, sent], [40, covered]] as const) {
      await page.locator("#cover").evaluate((cover, count) => {
        const shadow = Array.from({ length: count }, () => "0 0 80px #ffffff");
        const { style } = cover as HTMLElement;
        style.height = "20px";
        style.boxShadow = shadow.join(", ");
      }, count);
      await press.click(share);
      await press.expect(result);
    }
    await page.locator("#cover").evaluate((cover) => {
      (cover as HTMLElement).style.boxShadow = "0 0 0 400px #ffffff";
    });
    // The control is in front of the shadow.
    await press.style("section", "position:relative;z-index:1");
    await press.click(share);
    await press.expect(sent);
    await press.style("section", "position:relative;z-index:-1");
    await press.focus(share);
    await page.keyboard.press("Enter");
    await press.expect(covered);
  },

  async "a value that the page shows twice"(press) {
    await press.apply([mount(9, 4), setHole(9, 0, "20 euros")]);
    const cover = "pointer-events:none;background:#fff";
    await press.cover("h1", cover);
    await press.click("form > button");
    await press.expect({ pressed: ["20 euros"] });
    await press.cover("h2", cover);
    await press.click("form > button");
    await press.expect(covered);
  },

  async "a transparent, tiny or cut off value"(press, page) {
    for (
      const style of [
        "opacity:0",
        "color:transparent",
        "font-size:3px",
        "visibility:hidden",
        "display:none",
        "width:30px;height:20px;overflow:hidden;white-space:nowrap",
        "width:60px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis",
        "position:absolute;left:-900px",
      ]
    ) {
      await press.style("p", style);
      await page.locator(share).press("Enter");
      await press.expect(covered);
    }
    await press.style("p", "opacity:0.6");
    await page.locator(share).press("Enter");
    await press.expect(sent);
  },

  async "a value that is squeezed, mirrored or upside down"(press, page) {
    for (
      const transform of [
        "scale(0.3)",
        "scaleX(0.2)",
        "rotate(90deg) scaleX(0.2)",
        "scaleX(-1)",
        "scaleY(-1)",
        "rotate(180deg)",
      ]
    ) {
      await press.style("p", `width:120px;transform:${transform}`);
      await page.locator(share).press("Enter");
      await press.expect(covered);
    }
  },

  async "a field whose text nobody can read"(press, page) {
    await press.apply([
      mount(9, 5),
      setHole(9, 0, "20 euros"),
      setHole(9, 1, "Ben"),
    ]);
    await press.style("form > label", "display:none");
    const pay = page.locator("form > button");
    for (
      const style of [
        "color:transparent",
        "font-size:3px;height:20px",
        "transform:scaleX(-1)",
        "transform:scaleX(0.2)",
      ]
    ) {
      await press.style("form > input", style);
      await pay.press("Enter");
      await press.expect(covered);
    }
    await press.style("form > input", "transform:rotate(-3deg)");
    await pay.press("Enter");
    await press.expect({ pressed: ["20 euros Ben"] });
  },

  async "a value that a drawing shows"(press, page) {
    await press.apply([mount(9, 7), setHole(9, 0, "20")]);
    const pay = page.locator("form > button");
    const size = "display:block;width:300px;height:40px;margin:140px;";
    for (const transform of ["none", "rotate(30deg)", "scale(1.5)"]) {
      // Around the drawing is no space that belongs to it.
      await press.style("svg", size + "transform:" + transform);
      await pay.press("Enter");
      await press.expect({ pressed: ["20"] });
      await press.cover("circle", "pointer-events:none;background:#fff");
      await pay.press("Enter");
      await press.expect(covered);
      await page.locator("#cover").evaluate((cover) => cover.remove());
    }
    await press.style("svg", size);
    const unpainted = [
      "opacity:0",
      "display:none",
      "fill:none",
      "fill:transparent",
      "fill-opacity:0.1",
      "fill:none;stroke:#000;stroke-width:0",
      "r:0;stroke:#000",
      "transform:translate(200px,200px)",
      "cx:10000px",
    ];
    for (const style of unpainted) {
      await press.style("circle", style);
      await pay.press("Enter");
      await press.expect(covered);
    }
    // The second circle lies partly outside of the drawing.
    for (const style of ["fill:none;stroke:#000", "cx:0px"]) {
      await press.style("circle", style);
      await pay.press("Enter");
      await press.expect({ pressed: ["20"] });
    }

    // A shape has no size for the value 0, and that is what it shows.
    await press.apply([setHole(9, 0, "0")]);
    await press.style("circle", "");
    await pay.press("Enter");
    await press.expect({ pressed: ["0"] });
    for (const style of ["display:none", "fill:none", "cx:10000px"]) {
      await press.style("circle", style);
      await pay.press("Enter");
      await press.expect(covered);
    }
  },

  async "a wrapper without a box, whose style has no effect"(press, page) {
    await page.locator("section").evaluate((section) => {
      const wrapper = document.createElement("div");
      wrapper.id = "wrapper";
      section.before(wrapper);
      wrapper.append(section);
    });
    for (const style of ["transform:scale(0.1)", "opacity:0.1"]) {
      await press.style("#wrapper", "display:contents;" + style);
      await page.locator(share).press("Enter");
      await press.expect(sent);
    }
    // It does not make a small text larger either.
    await press.style("section", "transform:scale(0.2)");
    await press.style("#wrapper", "display:contents;transform:scale(5)");
    await page.locator(share).press("Enter");
    await press.expect(covered);
    // Nor does it bring what is in it to the front.
    await press.style("section", "");
    await press.style(
      "#wrapper",
      "display:contents;position:relative;z-index:9",
    );
    await press.cover(
      "p",
      "pointer-events:none;height:0;box-shadow:0 0 0 400px #ffffff",
    );
    await page.locator(share).press("Enter");
    await press.expect(covered);
  },

  async "a page that is scaled or turned"(press, page) {
    for (
      const transform of [
        "scale(0.8)",
        "scale(2)",
        "rotate(-3deg)",
        "rotate(45deg)",
        "rotate(-90deg)",
        "translate(20px, 10px) rotate(8deg) scale(1.5)",
      ]
    ) {
      // The section cuts off nothing, because its texts fit into it.
      await press.style(
        "section",
        `width:180px;margin:150px;overflow:hidden;transform:${transform}`,
      );
      await press.click(share);
      await press.expect(sent);
      await press.cover("p", "pointer-events:none;background:#fff");
      await press.click(share);
      await press.expect(covered);
      await page.locator("#cover").evaluate((cover) => cover.remove());
    }
  },

  async "a page that the person zooms or pinches"(press, page) {
    const browser = await page.context().newCDPSession(page);
    // The browser's zoom changes the pixel ratio and the size of the window.
    for (
      const [zoom, pinch] of [[0.25, 1], [0.5, 1], [1.1, 1], [3, 1], [1, 2.5]]
    ) {
      await browser.send("Emulation.setDeviceMetricsOverride", {
        width: Math.round(1200 / zoom),
        height: Math.round(900 / zoom),
        deviceScaleFactor: 2 * zoom,
        mobile: pinch !== 1,
      });
      await browser.send("Emulation.setPageScaleFactor", {
        pageScaleFactor: pinch,
      });
      await page.locator(share).press("Enter");
      await press.expect(sent);
    }
    await browser.send("Emulation.setPageScaleFactor", { pageScaleFactor: 1 });
    await browser.send("Emulation.clearDeviceMetricsOverride");
    await browser.detach();
  },

  async "a turned border and a scaled shadow over a value"(press, page) {
    const turned = "pointer-events:none;width:0;height:0;transform:";
    for (
      const [style, result] of [
        ["rotate(45deg);border:60px solid #fff", covered],
        ["scale(40);box-shadow:0 0 0 10px #fff", covered],
        ["scale(0.01);box-shadow:0 0 0 400px #fff", sent],
        ["rotate(45deg);border:60px solid transparent", sent],
      ] as const
    ) {
      await press.cover("p", turned + style);
      await press.click(share);
      await press.expect(result);
      await page.locator("#cover").evaluate((cover) => cover.remove());
    }
  },

  async "a scaled list that cuts off or scrolls a value"(press, page) {
    const list = "width:300px;height:100px;overflow:hidden;" +
      "transform-origin:0 0;transform:scale(0.5);font-size:30px";
    await press.style("p", "margin-top:90px");
    await press.style("section", "padding:0;" + list);
    await press.focus(share);
    await page.keyboard.press("Enter");
    await press.expect(covered);
    // A scaled list is the containing block of what it places.
    await press.style("section", "");
    await press.style("p", list.replace("hidden", "auto"));
    await page.locator("p").evaluate((list) => {
      const placed = document.createElement("span");
      placed.style.cssText = "position:absolute;top:150px;left:0";
      placed.append(...list.childNodes);
      list.append(placed);
    });
    await page.locator(share).press("Enter");
    await press.expect(sent);
  },

  async "a pale control that waits for the server"(press, page) {
    await press.style(share, "opacity:0.5");
    await page.locator(share).press("Enter");
    await press.expect(sent);
    const waiting = await page.evaluate(
      (share) => document.pressApi.wait(share),
      share,
    );
    expect(Number(waiting)).toBeCloseTo(0.35);
    await page.locator(share).press("Enter");
    await press.expect(sent);
    // What the control confirms still has to be legible.
    await press.style("p", "opacity:0.35");
    await page.locator(share).press("Enter");
    await press.expect(covered);
  },

  async "a parent that cuts off the control"(press, page) {
    const { y, height } = (await page.locator(share).boundingBox())!;
    await press.style(
      "main",
      `height:${y + height / 2}px;overflow:hidden`,
    );
    await press.focus(share);
    await page.keyboard.press("Enter");
    await press.expect(covered);
  },

  async "a control half out of view"(press, page) {
    await press.style("section", "padding:700px 20px 900px");
    const { y, height } = (await page.locator(share).boundingBox())!;
    const { height: view } = page.viewportSize()!;
    await page.evaluate(
      (top) => scrollTo(0, top),
      y + height / 2 - view,
    );
    await press.focus(share);
    await page.keyboard.press("Enter");
    await press.expect({ refused: ["away"] });
    await page.keyboard.press("Enter");
    await press.expect(sent);
  },

  async "a value that is scrolled out of view"(press, page) {
    await press.style("p", "margin-bottom:900px");
    await page.locator(share).scrollIntoViewIfNeeded();
    await page.locator(share).press("Enter");
    await press.expect(sent);
  },

  async "a control and a value that have just changed"(press, page) {
    // A press counts on a page and a value that have just appeared.
    await press.click(share);
    await press.expect(sent);
    await press.apply([setHole(1, 0, "Send 900 euros")]);
    await press.click(share);
    await press.expect({ pressed: ["Send 900 euros to Ana"] });
    await press.apply([mount(9, 4)]);
    await press.apply([setHole(9, 0, "20 euros")]);
    await page.locator("form > button").press("Enter");
    await press.expect({ pressed: ["20 euros"] });
    // Without the value, the control confirms nothing.
    await press.apply([setHole(9, 0, null)]);
    await page.locator("form > button").press("Enter");
    await press.expect(changed);
  },

  async "a value that changes between the two halves of a press"(press, page) {
    const { x, y, width, height } = (await page.locator(share).boundingBox())!;
    await page.mouse.move(x + width / 2, y + height / 2);
    for (const input of [page.mouse, null]) {
      if (input) await input.down();
      else {
        await press.focus(share);
        await page.keyboard.down("Space");
      }
      // The old text does not make the press count again.
      await press.apply([setHole(1, 0, "Send 900 euros")]);
      await press.apply([setHole(1, 0, "Send 20 euros")]);
      if (input) await input.up();
      else await page.keyboard.up("Space");
      await press.expect(changed);
      // The next press counts at once.
      await page.locator(share).press("Enter");
      await press.expect(sent);
    }
  },

  async "other text and other rows that change all the time"(press) {
    for (let count = 4; count < 14; count++) {
      await press.apply([
        setHole(1, 2, `${count} waiting`),
        ...insert(list, count, `row ${count}`),
        setHole(count, 0, `Row ${count}`),
      ]);
      await press.click(share);
    }
    await press.expect({
      pressed: Array.from({ length: 10 }, () => sent.pressed[0]),
    });
  },

  async "two fast presses that both mean the same"(press, page) {
    await press.apply([
      ...insert(list, 2, "a"),
      setHole(2, 0, "👍"),
      setHole(2, 1, "3"),
    ]);
    const row = "section > button:nth-of-type(3)";
    for (
      const act of [
        () => press.click(row),
        () => page.locator(row).press("Enter"),
      ]
    ) {
      await act();
      await press.apply([setHole(2, 1, "4")]);
      await act();
      await press.expect({ pressed: ["a 👍", "a 👍"] });
    }
  },

  async "a list that fades out over the control"(press, page) {
    await page.locator("section").evaluate((section) => {
      const list = document.createElement("cf-vscroll");
      list.setAttribute("fade-edges", "");
      list.style.cssText = "display:block;height:200px";
      section.before(list);
      const space = document.createElement("div");
      space.style.height = "900px";
      list.append(space.cloneNode(), section, space);
    });
    /** Scrolls the control to a distance from the edge that fades out. */
    const scroll = async (distance: number) => {
      await page.locator("cf-vscroll").evaluate(async (list, wanted) => {
        const [share, distance] = wanted;
        const inner = list.shadowRoot!.querySelector(".scroll-container")!;
        const at = document.querySelector(share as string)!;
        const scrolled = new Promise((resolve) =>
          inner.addEventListener("scroll", resolve, { once: true })
        );
        inner.scrollTop += at.getBoundingClientRect().top -
          list.getBoundingClientRect().top - (distance as number);
        await scrolled;
      }, [share, distance] as const);
      await settle();
    };
    const settle = async () => {
      await page.locator("cf-vscroll").evaluate((list) => {
        const wrapper = list.shadowRoot!.querySelector(".scroll-wrapper")!;
        for (const fade of wrapper.getAnimations({ subtree: true })) {
          fade.finish();
        }
      });
    };
    await scroll(0);
    await press.click(share);
    await press.expect(covered);
    // The text above the button, which it discloses too, is in the fade.
    await scroll(40);
    await press.click(share);
    await press.expect(sent);
    // A press on a control out of view does not scroll it into the fade.
    await scroll(-300);
    await page.locator(share).press("Enter");
    await press.expect({ refused: ["away"] });
    await settle();
    await page.locator(share).press("Enter");
    await press.expect(sent);
    // Of the two fades, only the one at the end is painted after a section
    // with the same `z-index`.
    await press.style("section", "position:relative;z-index:1");
    await scroll(0);
    await press.click(share);
    await press.expect(sent);
    await scroll(176);
    await press.click(share);
    await press.expect(covered);
    await press.style("section", "position:relative;z-index:2");
    await press.click(share);
    await press.expect(sent);
  },

  async "fields whose text the button confirms"(press, page) {
    await press.apply([
      mount(9, 5),
      setHole(9, 0, "20 euros"),
      setHole(9, 1, "Ana"),
    ]);
    const field = page.locator("form > input");
    const pay = page.locator("form > button");
    await field.fill("90 euros");
    // `selectOption()` would send events that no person made.
    await page.locator("form > select").press("B");
    await press.apply([setHole(9, 1, "Ben")]);
    await pay.press("Enter");
    await press.expect({ pressed: ["90 euros Ben"] });
    // After a refusal by the host, the field goes back to the older amount.
    await page.evaluate(() => document.pressApi.showCurrent());
    expect(await field.inputValue()).toBe("20 euros");
    await pay.press("Enter");
    await press.expect({ pressed: ["20 euros Ben"] });
    // The page keeps a text that is being composed, and changes the other
    // field that shows the amount.
    await field.fill("30 euros");
    await field.dispatchEvent("compositionstart");
    await press.apply([setHole(9, 0, "5 euros")]);
    expect(await field.inputValue()).toBe("30 euros");
    expect(await page.locator("label > input").inputValue()).toBe("5 euros");
  },

  async "a value that waits until the person leaves the field"(press, page) {
    const field = page.locator("form > input");
    const pay = "form > button";
    await press.apply([mount(9, 6), setHole(9, 0, "20 euros")]);
    await field.fill("90 euros");
    await field.fill("20 euros");
    await press.apply([setHole(9, 0, "5 euros")]);
    expect(await field.inputValue()).toBe("20 euros");
    // The press takes the focus from the field, which then shows the value.
    await press.click(pay);
    expect(await field.inputValue()).toBe("5 euros");
    await press.expect(changed);
    await press.click(pay);
    await press.expect({ pressed: ["5 euros"] });
  },

  async "a text that the field reports when the person leaves it"(press, page) {
    const field = page.locator("form > input");
    const pay = "form > button";
    await press.apply([mount(9, 6), setHole(9, 0, "20 euros")]);
    for (const text of ["90 euros", "70 euros"]) {
      await field.fill(text);
      await press.apply([setHole(9, 0, "5 euros")]);
      await press.click(pay);
      expect(await field.inputValue()).toBe(text);
      await press.expect({ pressed: [text] });
      await page.evaluate(
        (changes) => document.pressApi.answer(changes),
        [setHole(9, 0, text)],
      );
      expect(await field.inputValue()).toBe(text);
      await press.click(pay);
      await press.expect({ pressed: [text] });
    }
  },

  async "a text that an input method composes"(press, page) {
    const field = page.locator("form > input");
    await press.apply([mount(9, 6), setHole(9, 0, "")]);
    await field.focus();
    const devtools = await page.context().newCDPSession(page);
    await devtools.send("Input.imeSetComposition", {
      text: "ni",
      selectionStart: 2,
      selectionEnd: 2,
    });
    await devtools.send("Input.insertText", { text: "\u4f60" });
    // The server repeats the text before the person leaves the field.
    await press.apply([setHole(9, 0, "\u4f60")]);
    await press.click("form > button");
    await press.expect({ pressed: ["\u4f60"] });
  },

  async "a button and a composer with parts of their own"(press, page) {
    await press.apply([mount(9, 3), setHole(9, 0, "to Ana")]);
    const button = "article > cf-button";
    await press.click(button);
    await press.expect({ pressed: ["to Ana"] });
    await press.cover(
      button,
      "pointer-events:none;background:#fff;width:20px",
    );
    await press.click(button);
    await press.expect(covered);
    const field = page.locator("cf-message-input input");
    await field.fill("Hello");
    await field.press("Enter");
    await press.expect({ pressed: ["to Ana"] });
    await field.fill("Hello again");
    await page.locator("cf-message-input cf-button").click();
    await press.expect({ pressed: ["to Ana"] });
    await field.fill("Good bye");
    await press.cover(
      "cf-message-input cf-button",
      "pointer-events:none;background:#fff",
    );
    await page.locator("cf-message-input cf-button").click();
    await press.expect(covered);
    expect(await field.inputValue()).toBe("Good bye");
  },

  async "a field that submits its text"(press, page) {
    await press.apply([mount(9, 8), setHole(9, 0, "to Ana")]);
    const line = page.locator("cf-input input");
    const lines = page.locator("cf-textarea textarea");
    const hidden = () =>
      page.evaluate(() => document.pressApi.hidden.splice(0));
    const submit = async (expected: Parameters<Press["expect"]>[0]) => {
      await line.press("Enter");
      await press.expect(expected);
      await lines.press("Control+Enter");
      await press.expect(expected);
    };
    await line.fill("Hello");
    await lines.fill("Hello");
    await submit({ pressed: ["to Ana"] });
    await press.cover("article > p", "background:#fff");
    await submit(covered);
    expect(await hidden()).toEqual(["to Ana", "to Ana"]);
    // This begins a new line and confirms nothing.
    await lines.press("Enter");
    await press.expect({});
    expect(await lines.inputValue()).toBe("Hello\n");
    await page.locator("#cover").evaluate((cover) => cover.remove());
    await press.cover("cf-input", "pointer-events:none;background:#fff");
    await line.press("Enter");
    await press.expect(covered);
    expect(await hidden()).toEqual([undefined]);
  },

  async "a label that hides the value from a screen reader"(press, page) {
    const button = page.locator(labeled);
    expect(await button.ariaSnapshot()).toContain("Say hello");
    const described = () =>
      button.evaluate((element) =>
        (element.getAttribute("aria-describedby") ?? "").split(" ").map((id) =>
          document.getElementById(id)?.textContent
        )
      );
    expect(await described()).toEqual(["to Ana"]);
    await press.apply([setHole(1, 1, "to Ben")]);
    expect(await described()).toEqual(["to Ben"]);
    const plain = page.locator(share);
    expect(await plain.getAttribute("aria-describedby")).toBeNull();
    // What the pattern hides from a screen reader matters only for a value.
    const hidden = [["small", null], ["span", ["to Ana"]]] as const;
    for (const [selector, notes] of hidden) {
      await plain.locator(selector).evaluate((element) =>
        element.setAttribute("aria-hidden", "true")
      );
      await press.apply([setHole(1, 1, "to Ana")]);
      const id = await plain.getAttribute("aria-describedby");
      expect(id && [await page.locator("#" + id).textContent()]).toEqual(notes);
    }
  },
};
