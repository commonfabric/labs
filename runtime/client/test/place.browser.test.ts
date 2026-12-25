import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, unitOnly } from "../integration/browser.ts";
import { hasPlace, placeAt } from "../src/render/place.ts";

const BOX = "display:block;width:300px;height:200px;padding:0;border:0;";

/** Each page has one `#box`, and a mark inside it at 0.25 and 0.8. */
const PAGES = {
  "a plain element": `<button id="box" style="${BOX}">MARK</button>`,
  "an element with a border":
    `<button id="box" style="${BOX}border:20px solid">MARK</button>`,
  "a turned element":
    `<button id="box" style="${BOX}transform:rotate(30deg)">MARK</button>`,
  "a turned element with another origin":
    `<button id="box" style="${BOX}transform-origin:10px 90%;transform:rotate(30deg) scale(0.5,1.5)">MARK</button>`,
  "a mirrored and skewed element":
    `<button id="box" style="${BOX}transform:scaleX(-1) skewX(20deg)">MARK</button>`,
  "the rotate and scale properties":
    `<button id="box" style="${BOX}rotate:40deg;scale:1.5 0.7;transform:skewY(10deg)">MARK</button>`,
  "a turned parent":
    `<div style="rotate:-20deg;scale:0.8"><p style="transform:rotate(50deg);margin:90px"><button id="box" style="${BOX}">MARK</button></p></div>`,
  "an axis in the rotate property":
    `<button id="box" style="${BOX}rotate:z 25deg">MARK</button>`,
  "a zoomed parent":
    `<div style="zoom:2"><button id="box" style="${BOX}transform:rotate(15deg)">MARK</button></div>`,
};

const MARK =
  `<i id="mark" style="position:absolute;left:25%;top:80%;width:0;height:0"></i>`;

describe("the place of a press", { ignore: unitOnly }, () => {
  it("is inside the element that has the handler, however it is drawn", async () => {
    await chrome(async (page) => {
      for (const [name, html] of Object.entries(PAGES)) {
        await page.setContent(
          `<div style="height:300px"></div>${
            html.replace("display:block;", "display:block;position:relative;")
              .replace("MARK", MARK)
          }<div style="height:3000px"></div>`,
        );
        await page.evaluate(() => scrollTo(0, 150));
        const at = await page.locator("#mark").evaluate((mark) => {
          const { x, y } = mark.getBoundingClientRect();
          return { x, y };
        });
        const place = await page.locator("#box").evaluate(
          (box, [source, x, y]) =>
            new Function(`return ${source}`)()(box, x, y),
          [placeAt.toString(), at.x, at.y] as const,
        );
        const border = name.includes("border") ? 20 : 0;
        const x = (border + 0.25 * (300 - 2 * border)) / 300;
        const y = (border + 0.8 * (200 - 2 * border)) / 200;
        // Within half a pixel of the page.
        expect([
          name,
          Math.abs(place.fractionX - x) * 300 < 0.5,
          Math.abs(place.fractionY - y) * 200 < 0.5,
        ]).toEqual([name, true, true]);
      }
    });
  });

  it("is absent for a press without a pointer", async () => {
    await chrome(async (page) => {
      await page.setContent(
        `<label for="tick">Label</label><input id="tick" type="checkbox">
         <button id="box">Press</button><output></output>`,
      );
      await page.evaluate((source) => {
        const has = new Function(`return ${source}`)();
        const output = document.querySelector("output")!;
        for (const e of document.querySelectorAll("button,input")) {
          e.addEventListener("click", (event) => {
            output.value += has(event) ? "place " : "none ";
          });
        }
      }, hasPlace.toString());
      await page.locator("#box").click();
      await page.keyboard.press("Enter");
      await page.keyboard.press("Space");
      await page.locator("#box").evaluate((box) =>
        (box as HTMLElement).click()
      );
      await page.locator("label").click();
      await page.locator("#tick").click();
      expect(await page.locator("output").textContent()).toEqual(
        "place none none none none place ",
      );
    });
  });
});
