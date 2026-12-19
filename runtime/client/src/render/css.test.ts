import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  element,
  fixture,
  key,
  mount,
  setHole,
  template,
} from "../../test/fixtures.ts";

describe("template styles", () => {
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
