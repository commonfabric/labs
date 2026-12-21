import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { testDom } from "../../test/dom.ts";
import {
  element,
  fixture,
  key,
  mount,
  setHole,
  template,
} from "../../test/fixtures.ts";
import { Renderer } from "./renderer.ts";

describe("template styles", () => {
  it("reduces motion on mount and restores only current, valid transitions", () => {
    const media = Object.assign(new EventTarget(), {
      matches: true,
      media: "(prefers-reduced-motion: reduce)",
      onchange: null,
      addListener() {},
      removeListener() {},
    });
    const { document, root } = testDom();
    const renderer = new Renderer(
      Object.assign(document, {
        defaultView: { matchMedia: () => media },
      }),
      root,
    );
    renderer.registerTemplate(
      key(1),
      template(
        element("button", [], [["transition", { kind: "Hole", hole: 0 }]]),
        [{ kind: "Style" }],
      ),
    );
    const fades = "opacity .5s, background-color 1s, border-color .3s";
    const full = "left 1s ease .2s, " + fades;
    expect(renderer.apply([mount(1, 1), setHole(1, 0, full)])).toEqual([]);
    const button = root.elements("button")[0];
    const current = () => button.style.getPropertyValue("transition");
    const reduce = (matches: boolean) => {
      media.matches = matches;
      media.dispatchEvent(new Event("change"));
    };
    expect(current()).toBe(fades);
    reduce(false);
    expect(current()).toBe(full);
    reduce(true);
    expect(renderer.apply([setHole(1, 0, "width 1s")])).toEqual([]);
    expect(current()).toBe("none");
    expect(renderer.apply([setHole(1, 0, "all 1s")])[0].kind).toBe(
      "sink-violation",
    );
    reduce(false);
    expect(current()).toBe("");
    expect(
      renderer.apply([setHole(1, 0, full), { kind: "Unmount", instance: 1 }]),
    ).toEqual([]);
    reduce(true);
    expect(current()).toBe(full);
  });

  it("mounts numeric typography and solid backgrounds and rejects unsafe replacements", () => {
    const { renderer, root } = fixture();
    const initial =
      "font-size:3rem;font-weight:bold;font-variant-numeric:tabular-nums";
    const editor = "padding:0.5rem;background:#f5f5f5;white-space:pre-wrap";
    renderer.registerTemplate(
      key(1),
      template(
        element("div", [
          element("p", [], [["style", { kind: "Hole", hole: 0 }]]),
        ], [["style", { kind: "Constant", value: 0 }]]),
        [{ kind: "Style" }],
      ),
      new Map([[0, initial]]),
    );
    expect(renderer.apply([mount(1, 1), setHole(1, 0, editor)])).toEqual([]);
    expect(root.elements("div")[0].attributes.get("style")).toBe(initial);
    const paragraph = root.elements("div")[0].elements("p")[0];
    expect(paragraph.attributes.get("style")).toBe(editor);
    for (
      const value of [
        "background:url(/image)",
        "background:image-set('image' 1x)",
        "--paint:red;background:var(--paint)",
        "font-variant-numeric:tabular-nums;position:fixed",
      ]
    ) {
      expect(renderer.apply([setHole(1, 0, value)])).toEqual([
        {
          kind: "sink-violation",
          templateKey: key(1),
          changeIndex: 0,
          hole: 0,
        },
      ]);
      expect(paragraph.attributes.has("style")).toBe(false);
    }
  });

  it("marks elements with explicit height or aspect-ratio declarations via data-cf-sized", () => {
    const { renderer, root } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("div", [
          element("section", [], [["style", { kind: "Hole", hole: 0 }]]),
          element("article", [], [
            ["height", { kind: "Hole", hole: 1 }],
            ["aspect-ratio", { kind: "Hole", hole: 2 }],
          ]),
          element("aside", [], [["style", { kind: "Constant", value: 0 }]]),
        ]),
        [{ kind: "Style" }, { kind: "Style" }, { kind: "Style" }],
      ),
      new Map([[0, "height: 50svh"]]),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const section = root.elements("div")[0].elements("section")[0];
    const article = root.elements("div")[0].elements("article")[0];
    const aside = root.elements("div")[0].elements("aside")[0];
    expect(aside.attributes.has("data-cf-sized")).toBe(true);

    for (
      const sized of [
        "height: 96px",
        "  HEIGHT : 96px ;\n",
        "height: 50svh",
        "height: 40lvh",
        "height: 50svb",
        "height: calc(50dvh - 2rem)",
        "height: calc(50dvi - 1rem)",
        "height: calc(2 * 48px)",
        "height: calc(48px / 2)",
        "height: 96px; height: bogus",
        "width: 100%;   ASPECT-RATIO: 2 / 1",
        "height: auto; height: 120px",
      ]
    ) {
      expect(renderer.apply([setHole(1, 0, sized)])).toEqual([]);
      expect(section.attributes.has("data-cf-sized")).toBe(true);
    }

    for (
      const unsized of [
        "min-height: 380px",
        "max-height: 500px; line-height: 1.5",
        "--aspect-ratio: 2; padding: 8px",
        "height: 96",
        "height: calc(2 + 3)",
        "height: calc(24px + 1)",
        "height: calc(2 / 48px)",
        "height: calc(48px / 0)",
        "height: 96px; height: auto",
        "height: 100%",
        "height: calc(100% - 1rem)",
        "height: fit-content",
        "aspect-ratio: auto",
        "aspect-ratio: 0",
        "",
      ]
    ) {
      expect(renderer.apply([setHole(1, 0, unsized)])).toEqual([]);
      expect(section.attributes.has("data-cf-sized")).toBe(false);
    }

    expect(renderer.apply([setHole(1, 0, "height: 96px")])).toEqual([]);
    expect(section.attributes.has("data-cf-sized")).toBe(true);
    expect(renderer.apply([setHole(1, 0, undefined)])).toEqual([]);
    expect(section.attributes.has("data-cf-sized")).toBe(false);

    expect(renderer.apply([setHole(1, 0, "height: 96px")])).toEqual([]);
    expect(section.attributes.has("data-cf-sized")).toBe(true);
    expect(renderer.apply([setHole(1, 0, "position: fixed")])).toEqual([
      {
        kind: "sink-violation",
        templateKey: key(1),
        changeIndex: 0,
        hole: 0,
      },
    ]);
    expect(section.attributes.has("data-cf-sized")).toBe(false);

    expect(renderer.apply([setHole(1, 1, "88px")])).toEqual([]);
    expect(article.attributes.has("data-cf-sized")).toBe(true);
    expect(renderer.apply([setHole(1, 2, "16 / 9")])).toEqual([]);
    expect(article.attributes.has("data-cf-sized")).toBe(true);
    expect(renderer.apply([setHole(1, 1, "auto")])).toEqual([]);
    expect(article.attributes.has("data-cf-sized")).toBe(true);
    expect(renderer.apply([setHole(1, 2, undefined)])).toEqual([]);
    expect(article.attributes.has("data-cf-sized")).toBe(false);
  });
});
