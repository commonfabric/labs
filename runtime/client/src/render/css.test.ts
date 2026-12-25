import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/verify/vectors/css.json" with {
  type: "json",
};
import { themePropertyNames } from "../../../ui/src/v2/components/theme-context.ts";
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
  // The plan verifier's test reads the same list.
  for (const [property, { accepted, refused }] of Object.entries(vectors)) {
    it(`writes the values of \`${property}\` that the verifier accepts`, () => {
      const { renderer, root } = fixture();
      renderer.registerTemplate(
        key(1),
        template(element("p", [], [[property, { kind: "Hole", hole: 0 }]]), [{
          kind: "Style",
        }]),
      );
      renderer.apply([mount(1, 1)]);
      const { style } = root.elements("p")[0];
      for (const value of accepted) {
        expect([value, renderer.apply([setHole(1, 0, value)])])
          .toEqual([value, []]);
        expect(style.getPropertyValue(property)).toBe(value);
      }
      for (const value of refused) {
        expect([value, renderer.apply([setHole(1, 0, value)]).length])
          .toEqual([value, 1]);
        expect(style.getPropertyValue(property)).toBe("");
      }
    });
  }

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
    const full = "left 1s ease .2s, transform 1s, " + fades;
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
      const [value, declaration] of [
        ["background:url(/image)", "background"],
        ["background:image-set('image' 1x)", "background"],
        ["--paint:red;background:var(--paint)", "background"],
        ["font-variant-numeric:tabular-nums;position:fixed", "position"],
      ]
    ) {
      expect(renderer.apply([setHole(1, 0, value)])).toEqual([
        {
          kind: "sink-violation",
          templateKey: key(1),
          changeIndex: 0,
          hole: 0,
          declaration,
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
        declaration: "position",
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

  describe("theme variables", () => {
    /** Mounts a constant `style` and returns its issues and what it left. */
    function constant(style: string) {
      const { renderer, root } = fixture();
      renderer.registerTemplate(
        key(1),
        template(
          element("p", [], [["style", { kind: "Constant", value: 0 }]]),
        ),
        new Map([[0, style]]),
      );
      const issues = renderer.apply([mount(1, 1)]);
      return { issues, style: root.elements("p")[0].getAttribute("style") };
    }

    /**
     * Mounts a section and a paragraph inside it, each with a hole for its
     * whole `style`, and a hole for the paragraph's `color` property.
     */
    function holes() {
      const { renderer, root } = fixture();
      renderer.registerTemplate(
        key(1),
        template(
          element("section", [
            element("p", [], [
              ["style", { kind: "Hole", hole: 1 }],
              ["color", { kind: "Hole", hole: 2 }],
            ]),
          ], [["style", { kind: "Hole", hole: 0 }]]),
          [{ kind: "Style" }, { kind: "Style" }, { kind: "Style" }],
        ),
      );
      expect(renderer.apply([mount(1, 1)])).toEqual([]);
      const section = root.elements("section")[0];
      return { renderer, section, paragraph: section.elements("p")[0] };
    }

    /** The issue for a refused hole of `holes()`. */
    const refused = (hole: number, declaration?: string) => ({
      kind: "sink-violation",
      templateKey: key(1),
      changeIndex: 0,
      hole,
      ...(declaration && { declaration }),
    });

    it("accepts every variable `cf-theme` publishes, with nothing set around the element", () => {
      const { renderer, paragraph } = holes();
      const names = themePropertyNames().filter((name) =>
        name.startsWith("--")
      );
      expect(names).toContain("--cf-theme-color-text");
      expect(names).toContain("--cf-theme-border-radius-full");
      for (const name of names) {
        const style = `--copy: var(${name})`;
        expect(constant(style)).toEqual({ issues: [], style });
        expect(renderer.apply([setHole(1, 1, style)])).toEqual([]);
        expect(paragraph.getAttribute("style")).toBe(style);
      }
    });

    it("accepts them within a larger value, a font stack, and `calc()`", () => {
      const style = "color: var(--cf-theme-color-text); " +
        "border: 1px solid var(--cf-theme-color-border); " +
        "border-radius: var(--cf-theme-border-radius-full); " +
        "font-family: var(--cf-theme-font-family), serif; " +
        "padding: calc(var(--cf-theme-spacing-normal) * 2)";
      expect(constant(style)).toEqual({ issues: [], style });
    });

    it("accepts one written to a single property", () => {
      const { renderer, paragraph } = holes();
      const value = "var(--cf-theme-color-primary)";
      expect(renderer.apply([setHole(1, 2, value)])).toEqual([]);
      expect(paragraph.style.getPropertyValue("color")).toBe(value);
    });

    it("accepts a custom property an ancestor sets from one", () => {
      const { renderer, root } = fixture();
      renderer.registerTemplate(
        key(1),
        template(
          element("section", [
            element("p", [], [["style", { kind: "Hole", hole: 1 }]]),
          ], [["--accent", { kind: "Hole", hole: 0 }]]),
          [{ kind: "Style" }, { kind: "Style" }],
        ),
      );
      const use = "color: var(--accent)";
      expect(renderer.apply([
        mount(1, 1),
        setHole(1, 0, "var(--cf-theme-color-primary)"),
        setHole(1, 1, use),
      ])).toEqual([]);
      const paragraph = root.elements("section")[0].elements("p")[0];
      expect(paragraph.getAttribute("style")).toBe(use);
      expect(renderer.apply([
        setHole(1, 0, "var(--cf-theme-colour-primary)"),
        setHole(1, 1, use),
      ])).toHaveLength(2);
      expect(paragraph.getAttribute("style")).toBeNull();
    });

    it("refuses an unpublished name with the theme prefix", () => {
      const declaration = "color: var(--cf-theme-colour-text)";
      expect(constant("padding: 8px; " + declaration)).toEqual({
        issues: [{
          kind: "sink-violation",
          templateKey: key(1),
          changeIndex: 0,
          declaration,
        }],
        style: null,
      });
      const { renderer, paragraph } = holes();
      expect(renderer.apply([setHole(1, 1, "padding: 8px; " + declaration)]))
        .toEqual([refused(1, "color")]);
      expect(paragraph.getAttribute("style")).toBeNull();
      expect(renderer.apply([setHole(1, 2, "var(--cf-theme-colour-text)")]))
        .toEqual([refused(2, "color")]);
      expect(paragraph.style.getPropertyValue("color")).toBe("");
    });

    it("refuses an unsafe value set for one, with the declarations around it", () => {
      const { renderer, section, paragraph } = holes();
      for (
        const value of ["url(https://example.test/x)", "var(--unknown)", "@x"]
      ) {
        const set = "--cf-theme-color-text: " + value;
        const use = "color: var(--cf-theme-color-text)";
        expect(constant(set + "; " + use).style).toBeNull();
        expect(constant(use + "; " + set).style).toBeNull();
        expect(renderer.apply([setHole(1, 0, set)])).toEqual([refused(0)]);
        expect(section.getAttribute("style")).toBeNull();
        // The paragraph then inherits the checked value of the theme.
        expect(renderer.apply([setHole(1, 1, use)])).toEqual([]);
        expect(paragraph.getAttribute("style")).toBe(use);
      }
    });

    it("refuses a fallback, whether or not the variable is published", () => {
      for (
        const value of [
          "var(--cf-theme-color-text, #333)",
          "var(--cf-theme-color-text, url(https://example.test/x))",
          "var(--cf-theme-colour-text, url(https://example.test/x))",
          "var(--cf-theme-color-text,)",
        ]
      ) {
        expect(constant("color: " + value).style).toBeNull();
        const { renderer } = holes();
        expect(renderer.apply([setHole(1, 1, "color: " + value)])).toEqual([
          refused(1, "color"),
        ]);
        expect(renderer.apply([setHole(1, 2, value)])).toEqual([
          refused(2, "color"),
        ]);
      }
    });

    it("refuses one where the property takes only literal values", () => {
      for (
        const declaration of [
          "background: var(--cf-theme-color-surface)",
          "position: var(--cf-theme-color-text)",
          "z-index: var(--cf-theme-font-size)",
          "cursor: var(--cf-theme-color-text)",
          "transition: opacity var(--cf-theme-animation-duration)",
        ]
      ) {
        const { issues, style } = constant("padding: 0; " + declaration);
        expect(issues).toEqual([expect.objectContaining({ declaration })]);
        expect(style).toBeNull();
      }
    });
  });

  it("omits from an issue a property name that only the row data supplies", () => {
    const { renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(element("p", [], [["style", { kind: "Hole", hole: 0 }]]), [{
        kind: "Style",
      }]),
    );
    expect(renderer.apply([mount(1, 1), setHole(1, 0, "diagnosis: flu")]))
      .toEqual([{
        kind: "sink-violation",
        templateKey: key(1),
        changeIndex: 1,
        hole: 0,
      }]);
  });
});
