import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { decodeServerMessage, encodeMessage } from "../src/protocol/mod.ts";
import { TrustedValue } from "../src/mod.ts";
import {
  elementAttributes,
  safeUrl,
  UnavailableValue,
  writeAttribute,
} from "../src/render/sinks.ts";
import {
  element,
  fixture,
  key,
  listNode,
  mount,
  setHole,
  template,
} from "./fixtures.ts";

describe("sinks", () => {
  describe("the template render surface", () => {
    for (
      const tag of [
        "link",
        "iframe",
        "script",
        "style",
        "object",
        "embed",
        "base",
        "meta",
      ]
    ) {
      it(`rejects <${tag}> before creating the element`, () => {
        const { document, root, renderer } = fixture();
        renderer.registerTemplate(
          key(1),
          template(element(
            tag,
            [],
            tag === "link"
              ? [
                ["rel", { kind: "Constant", value: 0 }],
                ["href", { kind: "Constant", value: 1 }],
              ]
              : [],
          )),
          new Map([[0, "stylesheet"], [1, "https://example.test/style.css"]]),
        );
        expect(renderer.apply([mount(1, 1), mount(2, 1)])).toEqual(
          [0, 1].map((changeIndex) => ({
            kind: "invalid-template",
            changeIndex,
            templateKey: key(1),
            message: `Template tag <${tag}> is outside the HTML render surface`,
          })),
        );
        expect(document.operations.elements).not.toContain(tag);
        expect(root.childNodes).toEqual([]);
      });
    }

    it("rejects form submission destinations from constants and holes", () => {
      const { root, renderer } = fixture();
      renderer.registerTemplate(
        key(1),
        template(
          element("form", [], [["action", { kind: "Constant", value: 0 }]]),
        ),
        new Map([[0, "https://example.test/submit"]]),
      );
      renderer.registerTemplate(
        key(2),
        template(
          element("form", [
            element("button", [], [["formAction", { kind: "Hole", hole: 0 }]]),
          ]),
          [{ kind: "Url" }],
        ),
      );
      renderer.registerTemplate(
        key(3),
        template(
          element("button", [], [["form", { kind: "Constant", value: 0 }]]),
        ),
        new Map([[0, "host-form"]]),
      );
      expect(renderer.apply([mount(1, 1), mount(2, 2), mount(3, 3)])).toEqual(
        [0, 1, 2].map((changeIndex) => ({
          kind: "invalid-template",
          changeIndex,
          templateKey: key(changeIndex + 1),
          message: "Template cannot set a native form submission destination",
        })),
      );
      expect(root.childNodes).toEqual([]);
    });

    for (const tag of ["select", "textarea", "fieldset", "output", "div"]) {
      it(`rejects a form association in a <${tag}> template`, () => {
        const { root, renderer } = fixture();
        renderer.registerTemplate(
          key(1),
          template(
            element(tag, [], [["form", { kind: "Constant", value: 0 }]]),
          ),
          new Map([[0, "ext"]]),
        );
        renderer.registerTemplate(
          key(2),
          template(
            element(tag, [], [["form", { kind: "Hole", hole: 0 }]]),
            [{ kind: "Attribute" }],
          ),
        );

        expect(renderer.apply([mount(1, 1), mount(2, 2)])).toEqual(
          [0, 1].map((changeIndex) => ({
            kind: "invalid-template",
            changeIndex,
            templateKey: key(changeIndex + 1),
            message: "Template cannot set a native form submission destination",
          })),
        );
        expect(root.childNodes).toEqual([]);
      });
    }

    it("cancels native form submission when the template has no submit binding", () => {
      const { root, renderer } = fixture();
      renderer.registerTemplate(key(1), template(element("form")));
      expect(renderer.apply([mount(1, 1)])).toEqual([]);
      const [form] = root.elements("form");
      const submit = new Event("submit", { cancelable: true });
      form.dispatch(submit);
      expect(submit.defaultPrevented).toBe(true);
    });

    it("requires guest frames to use a Guest node", () => {
      const { root, renderer } = fixture();
      renderer.registerTemplate(key(1), template(element("cf-iframe")));
      renderer.registerTemplate(
        key(2),
        template({
          kind: "Component",
          component: "cf-iframe",
          children: [],
          properties: new Map(),
          events: new Map(),
        }),
      );
      expect(renderer.apply([mount(1, 1), mount(2, 2)])).toEqual([
        {
          kind: "invalid-template",
          changeIndex: 0,
          templateKey: key(1),
          message: "Template guest frames require a guest declaration",
        },
        {
          kind: "invalid-template",
          changeIndex: 1,
          templateKey: key(2),
          message: "Template guest frames require a guest declaration",
        },
      ]);
      expect(root.elements("cf-iframe").length).toBe(0);
    });
  });

  it("writes literal text and preserves JS code units through DOM text and attributes", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("p", [{ kind: "Hole", hole: 0 }], [["title", {
          kind: "Hole",
          hole: 1,
        }]]),
        [{ kind: "Text" }, { kind: "Attribute" }],
      ),
    );
    const text = "<script>alert(1)</script>\ud800😀\udc00";
    expect(
      renderer.apply([mount(1, 1), setHole(1, 0, text), setHole(1, 1, text)]),
    ).toEqual([]);
    const [paragraph] = root.elements("p");
    expect(paragraph.textContent).toBe(text);
    expect(paragraph.elements()).toEqual([]);
    expect(paragraph.attributes.get("title")).toBe(text);
    expect(renderer.apply([setHole(1, 0, undefined), setHole(1, 1, undefined)]))
      .toEqual([]);
    expect(paragraph.textContent).toBe("");
    expect(paragraph.attributes.has("title")).toBe(false);
  });

  it("checks the scheme and path of an address", () => {
    for (
      const value of [
        "http://example.test",
        "https://example.test",
        "mailto:a@example.test",
        "/relative",
        "./child",
        "../parent",
        "#target",
        "",
      ]
    ) expect(safeUrl(value), value).toBe(true);
    for (
      const value of [
        "javascript:alert(1)",
        "java\tscript:alert(1)",
        "vbscript:alert(1)",
        "data:text/html,hi",
        "https://",
        "//example.test",
        "/\\example.test",
        "relative",
      ]
    ) expect(safeUrl(value), value).toBe(false);
  });

  // The host draws the field for the address of a picture (CLIENT-92).
  it("writes no part of the address field on <cf-file>", () => {
    for (
      const [property, accepted] of [
        ["address", false],
        ["value", false],
        ["addPicture", false],
        ["transfer", false],
        ["downloadUrl", false],
        ["name", true],
      ] as const
    ) {
      const { root, renderer } = fixture();
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Component",
          component: "cf-file",
          properties: new Map([[property, { kind: "Hole", hole: 0 }]]),
          children: [],
          events: new Map(),
        }, [{ kind: "ComponentProperty", property }]),
      );
      const issues = renderer.apply([mount(1, 1), setHole(1, 0, "x")]);
      expect(issues.length === 0, property).toBe(accepted);
      for (const file of root.elements("cf-file")) {
        expect(Reflect.get(file, property) === "x", property).toBe(accepted);
      }
    }
  });

  // An address in `src` is requested as soon as the view is drawn, and can
  // carry row data to its host.
  for (const tag of ["img", "audio", "video", "cf-avatar", "cf-file"]) {
    it(`writes no address to src on <${tag}>`, () => {
      const { root, renderer } = fixture();
      const src = [["src", { kind: "Hole", hole: 0 }]] as const;
      renderer.registerTemplate(
        key(1),
        template(
          tag.startsWith("cf-")
            ? {
              kind: "Component",
              component: tag,
              properties: new Map(src),
              children: [],
              events: new Map(),
            }
            : element(tag, [], src),
          [{ kind: "Url" }],
        ),
      );
      renderer.apply([mount(1, 1)]);
      for (const value of ["https://example.test/?q=note", "/relative"]) {
        expect(renderer.apply([setHole(1, 0, value)])[0]?.kind).toBe(
          "sink-violation",
        );
      }
      expect(root.elements(tag)[0].attributes.has("src")).toBe(false);
    });
  }

  it("rejects executable attributes, URL sink bypasses, and HTML property writes", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("a", [], [
          ["onCLick", { kind: "Hole", hole: 0 }],
          ["onerror", { kind: "Hole", hole: 0 }],
          ["srcdoc", { kind: "Hole", hole: 0 }],
          ["href", { kind: "Hole", hole: 1 }],
          ["innerHTML", { kind: "Hole", hole: 2 }],
          ["onload", { kind: "Constant", value: 1 }],
        ]),
        [
          { kind: "Attribute" },
          { kind: "Attribute" },
          { kind: "ComponentProperty", property: "innerHTML" },
        ],
      ),
      new Map([[1, "constant handler"]]),
    );

    expect(renderer.apply([
      mount(1, 1),
      setHole(1, 0, "handler"),
      setHole(1, 1, "/url"),
      setHole(1, 2, "<p>unsafe</p>"),
    ])).toEqual([
      { kind: "sink-violation", changeIndex: 0, templateKey: key(1) },
      ...[0, 1, 2].map((hole) => ({
        kind: "sink-violation",
        changeIndex: hole + 1,
        templateKey: key(1),
        hole,
      })),
    ]);
    const [link] = root.elements("a");
    expect([...link.attributes]).toEqual([]);
    expect("innerHTML" in link).toBe(false);
  });

  it("reports a rejected file input value and applies the next command in the batch", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("div", [
          element("input", [], [
            ["type", { kind: "Constant", value: 0 }],
            ["value", { kind: "Hole", hole: 0 }],
          ]),
          element("span", [{ kind: "Hole", hole: 1 }]),
        ]),
        [
          { kind: "ComponentProperty", property: "value" },
          { kind: "Text" },
        ],
      ),
      new Map([[0, "file"]]),
    );
    expect(renderer.apply([
      mount(1, 1),
      setHole(1, 0, "invalid"),
      setHole(1, 1, "applied"),
    ])).toEqual([
      { kind: "sink-violation", changeIndex: 1, templateKey: key(1), hole: 0 },
    ]);
    const [input, label] = root.elements("div")[0].elements();
    expect(input.value).toBe("");
    expect(label.textContent).toBe("applied");
  });

  it("checks style declarations and clears an invalid CSS value", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("p", [], [
          ["style", { kind: "Hole", hole: 0 }],
          ["color", { kind: "Hole", hole: 1 }],
        ]),
        [{ kind: "Style" }, { kind: "Style" }],
      ),
    );
    expect(renderer.apply([
      mount(1, 1),
      setHole(1, 0, "color: red; width: 10px"),
      setHole(1, 1, "#123"),
    ])).toEqual([]);
    const [paragraph] = root.elements("p");
    expect(paragraph.attributes.get("style")).toBe("color: red; width: 10px");
    expect(paragraph.properties.get("color")).toBe("#123");

    expect(renderer.apply([
      setHole(1, 0, "color: red; background-image: url(/load)"),
      setHole(1, 1, "var(--external)"),
    ])).toEqual([
      { kind: "sink-violation", changeIndex: 0, templateKey: key(1), hole: 0 },
      {
        kind: "sink-violation",
        changeIndex: 1,
        templateKey: key(1),
        hole: 1,
        declaration: "color",
      },
    ]);
    expect(paragraph.attributes.has("style")).toBe(false);
    expect(paragraph.properties.has("color")).toBe(false);
  });

  it("accepts layout, typography and paint through static and live styles", () => {
    const { root, renderer } = fixture();
    const css = [
      'font-family: "Avenir Next", "Iowan Old Style", Palatino, Georgia, Inter, Helvetica Neue, sans-serif, serif, monospace, system-ui, -apple-system, ui-sans-serif, ui-serif, ui-monospace',
      "flex: 1 0 auto",
      "flex-wrap: wrap",
      "flex-grow: 1",
      "flex-shrink: 0",
      "flex-basis: 20%",
      "border: 1px solid #abc",
      "border-top: none",
      "border-right: 2px dotted gray",
      "border-bottom: 1px solid black",
      "border-left: 0",
      "box-shadow: 0 2px 8px rgba(0,0,0,0.2)",
      "cursor: pointer",
      "text-overflow: ellipsis",
      "white-space: nowrap",
      "overflow-x: hidden",
      "overflow-y: auto",
      "opacity: .5",
      "transition: opacity .2s ease-in, width 150ms linear",
      "object-fit: cover",
      "aspect-ratio: 16 / 9",
      "grid-template-columns: repeat(2, minmax(0, 1fr))",
      "grid-template-rows: auto 1fr",
      "grid-column: 1 / -1",
      "grid-row: span 2",
      "place-items: center",
      "letter-spacing: .1em",
      "text-transform: uppercase",
      "text-decoration: underline",
      "user-select: none",
      "word-break: break-all",
      "overflow-wrap: anywhere",
      "min-height: 0",
      "max-height: 20rem",
      "vertical-align: middle",
      "position: sticky",
      "top: 0",
      "right: 0",
      "bottom: 0",
      "left: 0",
      "inset: 0 1px",
      "z-index: -2",
      "--Tint_1: #abc",
      "background-color: var(--Tint_1)",
      "--space: 2rem",
      "width: calc(100% - var(--space) * 2 / 3 + 1px)",
      "height: calc((100% - 4px) / 2)",
    ].join("; ");
    renderer.registerTemplate(
      key(1),
      template(
        element("time", [], [["style", { kind: "Constant", value: 0 }]]),
      ),
      new Map([[0, css]]),
    );
    renderer.registerTemplate(
      key(2),
      template(
        element("progress", [], [["style", { kind: "Hole", hole: 0 }]]),
        [{ kind: "Style" }],
      ),
    );
    expect(renderer.apply([mount(1, 1), mount(2, 2), setHole(2, 0, css)]))
      .toEqual([]);
    expect(root.elements("time")[0].getAttribute("style")).toBe(css);
    const bar = root.elements("progress")[0];
    expect(bar.getAttribute("style")).toBe(css);
    const changed = "width: 65%; background-color: #22c55e";
    expect(renderer.apply([setHole(2, 0, changed)])).toEqual([]);
    expect(bar.getAttribute("style")).toBe(changed);
  });

  it("clears the full style when any declaration is unsafe", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(element("div", [], [["style", { kind: "Hole", hole: 0 }]]), [{
        kind: "Style",
      }]),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    for (
      const [bad, declaration] of [
        ["background: url(https://example.test)", "background"],
        ["cursor: URL(/x),auto", "cursor"],
        ["width: expression(alert(1))", "width"],
        ["@import 'remote'", undefined],
        ["position: fixed", "position"],
        ["z-index: 999999", "z-index"],
        ["z-index: 2.2", "z-index"],
        ["transition: all 1s", "transition"],
        ["transition: width 1s url(x)", "transition"],
        ["font-family: 'open", "font-family"],
        ["font-family: javascript:alert(1)", "font-family"],
        ["font-family: Avenir, url(x)", "font-family"],
        ["font-family: 'A; color:red'", "font-family"],
        ["--bad: url(x); color: var(--bad)", undefined],
        ["--bad: eXpression(x)", undefined],
        ["--bad: @import", undefined],
        ["--x: fixed; position: var(--x)", "position"],
        ["width: calc(100% - url(x))", "width"],
        ["width: calc(1px + )", "width"],
        ["width: calc(1px * color)", "width"],
        ["width: var(--x, url(x))", "width"],
        ["color: red !important", "color"],
        ["color: u\\72l(x)", "color"],
        ["color: e/**/xpression(x)", "color"],
      ]
    ) {
      const errors = renderer.apply([
        setHole(1, 0, "width: 20%"),
        setHole(1, 0, "width: 25%; " + bad),
      ]);
      expect(errors).toEqual([{
        kind: "sink-violation",
        templateKey: key(1),
        changeIndex: 1,
        hole: 0,
        declaration,
      }]);
      expect(root.elements("div")[0].getAttribute("style")).toBeNull();
    }
  });

  it("resolves a checked custom property with its original case", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("div", [], [
          ["--Size", { kind: "Hole", hole: 0 }],
          ["width", { kind: "Hole", hole: 1 }],
        ]),
        [{ kind: "Style" }, { kind: "Style" }],
      ),
    );
    expect(
      renderer.apply([
        mount(1, 1),
        setHole(1, 0, "8px"),
        setHole(1, 1, "calc(100% - var(--Size))"),
      ]),
    ).toEqual([]);
    expect(root.elements("div")[0].properties.get("--Size")).toBe("8px");
    expect(renderer.apply([setHole(1, 0, "url(/x)")])[0].kind).toBe(
      "sink-violation",
    );
    expect(root.elements("div")[0].properties.has("--Size")).toBe(false);
  });

  it("creates SVG geometry in the SVG namespace", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(element("svg", [
        element("g", [
          element("path", [], [["d", { kind: "Constant", value: 1 }], [
            "stroke",
            { kind: "Constant", value: 2 },
          ]]),
          ...["circle", "rect", "line", "polyline", "polygon", "ellipse"].map(
            (tag) => element(tag),
          ),
        ]),
      ], [["viewBox", { kind: "Constant", value: 0 }]])),
      new Map([[0, "0 0 24 24"], [1, "M0 1L2 3Z"], [2, "currentColor"]]),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    expect(root.elements("svg")[0].getAttribute("viewBox")).toBe("0 0 24 24");
    const path = root.descendants("path")[0];
    expect(path.namespaceURI).toBe("http://www.w3.org/2000/svg");
    expect(path.getAttribute("d")).toBe("M0 1L2 3Z");
  });

  it("names or hides an SVG for assistive technology", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(element("div", [
        element("svg", [], [
          ["role", { kind: "Constant", value: 0 }],
          ["aria-label", { kind: "Constant", value: 1 }],
        ]),
        element("svg", [], [["aria-hidden", { kind: "Constant", value: 2 }]]),
      ])),
      new Map<number, unknown>([[0, "img"], [1, "Full moon"], [2, true]]),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [named, hidden] = root.descendants("svg");
    expect(named.getAttribute("role")).toBe("img");
    expect(named.getAttribute("aria-label")).toBe("Full moon");
    expect(hidden.getAttribute("aria-hidden")).toBe("true");
  });

  it("writes changing ARIA values on native elements", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("p", [], [
          ["aria-expanded", { kind: "Hole", hole: 0 }],
          ["aria-level", { kind: "Constant", value: 0 }],
        ]),
        [{ kind: "Attribute" }],
      ),
      new Map([[0, 2]]),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [paragraph] = root.descendants("p");
    expect(paragraph.getAttribute("aria-level")).toBe("2");
    for (
      const [value, written] of [
        [false, "false"],
        [true, "true"],
        [3, "3"],
        ["mixed", "mixed"],
        [undefined, null],
      ] as const
    ) {
      expect(renderer.apply([setHole(1, 0, value)])).toEqual([]);
      expect(paragraph.getAttribute("aria-expanded")).toBe(written);
    }
  });

  it("rejects ARIA attributes that change elements outside their own", () => {
    for (
      const name of [
        "aria-activedescendant",
        "aria-flowto",
        "aria-modal",
        "aria-owns",
      ]
    ) {
      const { root, renderer } = fixture();
      renderer.registerTemplate(
        key(1),
        template(
          element("p", [], [[name, { kind: "Hole", hole: 0 }]]),
          [{ kind: "Attribute" }],
        ),
      );
      renderer.apply([mount(1, 1)]);
      expect(renderer.apply([setHole(1, 0, "true")])).toEqual([{
        kind: "sink-violation",
        changeIndex: 0,
        templateKey: key(1),
        hole: 0,
      }]);
      expect(root.descendants("p")[0].getAttribute(name)).toBeNull();
    }
  });

  it("rejects an interactive role on an SVG", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(element("svg", [], [["role", { kind: "Constant", value: 0 }]])),
      new Map([[0, "button"]]),
    );
    expect(renderer.apply([mount(1, 1)])[0].kind).toBe("invalid-template");
    expect(root.childNodes).toEqual([]);
  });

  it("writes the computed values of an SVG and leaves out a refused one", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("svg", [
          element("circle", [], [
            ["cx", { kind: "Hole", hole: 0 }],
            ["fill", { kind: "Hole", hole: 1 }],
          ]),
        ]),
        [{ kind: "Attribute" }, { kind: "Attribute" }],
      ),
    );
    expect(renderer.apply([
      mount(1, 1),
      setHole(1, 0, 4),
      setHole(1, 1, "#27476b"),
    ])).toEqual([]);
    const [circle] = root.descendants("circle");
    expect(circle.getAttribute("cx")).toBe("4");
    expect(circle.getAttribute("fill")).toBe("#27476b");
    expect(renderer.apply([setHole(1, 1, "url(#private)")])).toEqual([{
      kind: "sink-violation",
      changeIndex: 0,
      templateKey: key(1),
      hole: 1,
      declaration: "fill",
    }]);
    expect(root.descendants("circle")).toEqual([circle]);
    expect(circle.getAttribute("cx")).toBe("4");
    expect(circle.getAttribute("fill")).toBeNull();
    expect(renderer.apply([setHole(1, 1, "red")])).toEqual([]);
    expect(circle.getAttribute("fill")).toBe("red");
  });

  it("puts the shapes of a region and of a list into the SVG namespace", () => {
    const { root, renderer } = fixture();
    const shape = (tag: string) =>
      template(
        element(tag, [], [["stroke", { kind: "Hole", hole: 0 }]]),
        [{ kind: "Attribute" }],
      );
    renderer.registerTemplate(
      key(1),
      template(
        element("svg", [element("g", [
          listNode,
          { kind: "Region", selector: 0, arms: new Map([[1, 3]]) },
        ])]),
        [{ kind: "Text" }],
      ),
    );
    renderer.registerTemplate(
      key(2),
      template({
        kind: "Fragment",
        children: [
          element("line"),
          { kind: "Region", selector: 0, arms: new Map([[1, 3]]) },
        ],
      }, [{ kind: "Text" }]),
    );
    renderer.registerTemplate(key(3), shape("ellipse"));
    const list = { instance: 1, list: 0 };
    expect(renderer.apply([
      mount(1, 1),
      { kind: "SetRegion", instance: 1, region: 0, arm: 1 },
      setHole({ instance: 1, region: 0 }, 0, "red"),
      // This region is filled before its row is inserted into the drawing.
      mount(2, 2, { kind: "list-item", list }),
      { kind: "SetRegion", instance: 2, region: 0, arm: 1 },
      setHole({ instance: 2, region: 0 }, 0, "blue"),
      { kind: "ListInsert", list, key: "a", item: 2 },
    ])).toEqual([]);
    const namespaces = ["line", "ellipse"].flatMap((tag) =>
      root.descendants(tag).map((node) => node.namespaceURI)
    );
    expect(namespaces).toEqual(Array(3).fill("http://www.w3.org/2000/svg"));
    expect(
      root.descendants("ellipse").map((node) => node.getAttribute("stroke")),
    ).toEqual(["blue", "red"]);
  });

  it("refuses HTML in a region of an SVG, and a shape outside of one", () => {
    for (
      const [outer, inner] of [["svg", "p"], ["svg", "cf-card"], [
        "div",
        "path",
      ]]
    ) {
      const { root, renderer } = fixture();
      renderer.registerTemplate(
        key(1),
        template(
          element(outer, [
            { kind: "Region", selector: 0, arms: new Map([[1, 2]]) },
          ]),
          [{ kind: "Text" }],
        ),
      );
      renderer.registerTemplate(key(2), template(element(inner)));
      const issues = renderer.apply([
        mount(1, 1),
        { kind: "SetRegion", instance: 1, region: 0, arm: 1 },
      ]);
      expect(issues.map((issue) => issue.kind)).toEqual(["invalid-template"]);
      expect(root.descendants(inner)).toEqual([]);
    }
  });

  it("rejects executable and resource-bearing SVG nodes", () => {
    for (
      const child of [
        element("foreignObject"),
        element("script"),
        element("use"),
        element("a"),
        ...["onclick", "href", "xlink:href", "fill", "style"].map((name) =>
          element("path", [], [[name, { kind: "Constant", value: 0 }]])
        ),
        ...["href", "style", "onclick", "role", "fill-rule", "class"].map((
          name,
        ) => element("path", [], [[name, { kind: "Hole", hole: 0 }]])),
        ...[1, 2, 3].map((hole) =>
          element("path", [], [["fill", { kind: "Hole", hole }]])
        ),
        { kind: "Text", value: "words" } as const,
        { kind: "Hole", hole: 4 } as const,
      ]
    ) {
      const { root, renderer } = fixture();
      renderer.registerTemplate(
        key(1),
        template(element("svg", [child]), [
          { kind: "Attribute" },
          { kind: "Style" },
          { kind: "Url" },
          { kind: "ComponentProperty", property: "fill" },
          { kind: "Text" },
        ]),
        new Map([[0, "url(/x)"]]),
      );
      expect(renderer.apply([mount(1, 1)])[0].kind).toBe("invalid-template");
      expect(root.childNodes).toEqual([]);
    }
  });

  it("shares one attribute list with the plan verifier (T-CLIENT-39)", async () => {
    const list = await Deno.readTextFile(
      new URL(
        "../../core/verify/src/plan/element-attributes.txt",
        import.meta.url,
      ),
    );
    expect(list.trimEnd().split("\n").map((line) => line.split(" "))).toEqual(
      [...elementAttributes].map(([tag, names]) => [tag, ...names]),
    );
  });

  for (
    const [tag, name, accepted] of [
      ["button", "popover", false],
      ["button", "popoverTarget", false],
      ["button", "command", false],
      ["button", "commandfor", false],
      ["button", "autofocus", false],
      ["area", "href", false],
      ["area", "target", false],
      ["img", "referrerpolicy", false],
      ["img", "usemap", false],
      ["video", "poster", false],
      ["div", "inert", false],
      ["div", "value", false],
      ["cf-button", "popover", false],
      ["cf-button", "commandfor", false],
      ["cf-button", "lang", false],
      ["cf-button", "aria-owns", false],
      ["div", "class", true],
      ["div", "aria-label", true],
      ["div", "lang", true],
      ["input", "dir", true],
      ["img", "alt", true],
      ["button", "type", true],
      ["time", "dateTime", true],
      ["cf-button", "class", true],
    ] as const
  ) {
    it(`${accepted ? "writes" : "refuses"} \`${name}\` on <${tag}>`, () => {
      const { root, renderer } = fixture();
      const attributes = [[name, { kind: "Hole", hole: 0 }]] as const;
      renderer.registerTemplate(
        key(1),
        template(
          tag.includes("-")
            ? {
              kind: "Component",
              component: tag,
              properties: new Map(attributes),
              children: [],
              events: new Map(),
            }
            : element(tag, [], attributes),
          [{ kind: "Attribute" }],
        ),
      );
      const issues = renderer.apply([mount(1, 1), setHole(1, 0, "x")]);
      expect(issues.length).toBe(accepted ? 0 : 1);
      expect([...root.elements(tag)[0].attributes.values()]).toEqual(
        accepted ? ["x"] : [],
      );
    });
  }

  it("clears an attribute whose presence turns it on when it is false", () => {
    const input = fixture().document.createElement("input");
    expect(writeAttribute(input, "readonly", true)).toBe(true);
    expect(input.attributes.has("readonly")).toBe(true);
    expect(writeAttribute(input, "readonly", false)).toBe(true);
    expect(input.attributes.has("readonly")).toBe(false);
    expect(writeAttribute(input, "aria-hidden", false)).toBe(true);
    expect(input.getAttribute("aria-hidden")).toBe("false");
  });

  it("rejects pattern control over link browsing contexts", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("a", [], [
          ["target", { kind: "Constant", value: 0 }],
          ["rel", { kind: "Hole", hole: 0 }],
        ]),
        [{ kind: "Attribute" }],
      ),
      new Map([[0, "_blank"]]),
    );
    expect(renderer.apply([mount(1, 1)])[0].kind).toBe("sink-violation");
    const link = root.elements("a")[0];
    expect(link.getAttribute("target")).toBeNull();
    for (const rel of ["opener", undefined]) {
      expect(renderer.apply([setHole(1, 0, rel)])[0].kind).toBe(
        "sink-violation",
      );
      expect(link.getAttribute("rel")).toBeNull();
    }
  });

  it("gives a component its fields and cases by name", () => {
    const { root, renderer } = fixture();
    const scalar = (name: string, kind = "string") => ({
      name,
      kind,
      fields: [],
    });
    renderer.registerTemplate(
      key(1),
      template(
        {
          kind: "Component",
          component: "cf-theme",
          properties: new Map([["theme", {
            kind: "Hole",
            hole: 0,
            shape: {
              name: "",
              kind: "record",
              fields: [
                scalar("accentColor"),
                {
                  name: "colorScheme",
                  kind: "literal",
                  fields: [scalar("auto"), scalar("dark")],
                },
                {
                  name: "colors",
                  kind: "optional",
                  fields: [{
                    name: "",
                    kind: "record",
                    fields: [scalar("text")],
                  }],
                },
              ],
            },
          }]]),
          children: [],
          events: new Map(),
        },
        [{ kind: "ComponentProperty", property: "theme" }],
      ),
    );
    expect(
      renderer.apply([
        mount(1, 1),
        setHole(1, 0, { 0: "#ff0000", 1: 1, 2: { 0: "#00ff00" } }),
      ]),
    ).toEqual([]);
    const [element] = root.elements("cf-theme");
    expect(Reflect.get(element, "theme")).toEqual({
      accentColor: "#ff0000",
      colorScheme: "dark",
      colors: { text: "#00ff00" },
    });
    expect(renderer.apply([setHole(1, 0, { 0: "#0000ff", 1: 0 })])).toEqual([]);
    expect(Reflect.get(element, "theme")).toEqual({
      accentColor: "#0000ff",
      colorScheme: "auto",
    });
    // A value that does not match its shape leaves the property alone.
    expect(renderer.apply([setHole(1, 0, "red")])[0].kind).toBe(
      "sink-violation",
    );
    expect(Reflect.get(element, "theme")).toHaveProperty("colorScheme", "auto");
  });

  it("restores map positions and pin titles from structural columns", () => {
    const { root, renderer } = fixture();
    const properties = ["center", "markers", "selection", "zoom"];
    renderer.registerTemplate(
      key(1),
      template(
        {
          kind: "Component",
          component: "cf-map",
          properties: new Map(
            properties.map((name, hole) => [name, { kind: "Hole", hole }]),
          ),
          children: [],
          events: new Map(),
        },
        properties.map((property) => ({ kind: "ComponentProperty", property })),
      ),
    );
    const point = { 0: 42, 1: -71 };
    expect(
      renderer.apply([
        mount(1, 1),
        setHole(1, 0, point),
        setHole(1, 1, [{ 0: point, 1: "Park" }, { 0: point }]),
        setHole(1, 2, 1),
        setHole(1, 3, 12),
      ]),
    ).toEqual([]);
    const [element] = root.elements("cf-map");
    const position = { lat: 42, lng: -71 };
    expect(Reflect.get(element, "center")).toEqual(position);
    expect(Reflect.get(element, "markers")).toEqual([{
      position,
      title: "Park",
    }, { position, title: undefined }]);
    expect(Reflect.get(element, "selection")).toBe(1);
    expect(Reflect.get(element, "zoom")).toBe(12);
    expect(renderer.apply([setHole(1, 1, [{ 0: "bad" }])])[0].kind).toBe(
      "sink-violation",
    );
  });

  it("sets map positions and pin titles that arrive with their names", () => {
    const { root, renderer } = fixture();
    const scalar = (name: string, kind: string) => ({ name, kind, fields: [] });
    const position = (name: string) => ({
      name,
      kind: "record",
      fields: [scalar("lat", "number"), scalar("lng", "number")],
    });
    const markers = {
      name: "",
      kind: "array",
      fields: [{
        name: "",
        kind: "record",
        fields: [position("position"), {
          name: "title",
          kind: "optional",
          fields: [scalar("", "string")],
        }],
      }],
    };
    renderer.registerTemplate(
      key(1),
      template(
        {
          kind: "Component",
          component: "cf-map",
          properties: new Map([
            ["center", { kind: "Hole", hole: 0, shape: position("") }],
            ["markers", { kind: "Hole", hole: 1, shape: markers }],
          ]),
          children: [],
          events: new Map(),
        },
        ["center", "markers"].map((property) => ({
          kind: "ComponentProperty",
          property,
        })),
      ),
    );
    const point = { 0: 0, 1: -71 };
    expect(
      renderer.apply([
        mount(1, 1),
        setHole(1, 0, point),
        setHole(1, 1, [{ 0: point, 1: "Park" }, { 0: point }]),
      ]),
    ).toEqual([]);
    const [element] = root.elements("cf-map");
    expect(Reflect.get(element, "center")).toEqual({ lat: 0, lng: -71 });
    expect(Reflect.get(element, "markers")).toEqual([
      { position: { lat: 0, lng: -71 }, title: "Park" },
      { position: { lat: 0, lng: -71 }, title: undefined },
    ]);
  });

  it("passes Markdown to the component without constructing light DOM", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template({
        kind: "Component",
        component: "cf-markdown",
        properties: new Map([["content", { kind: "Hole", hole: 0 }]]),
        children: [],
        events: new Map(),
      }, [{ kind: "ComponentProperty", property: "content" }]),
    );
    const content = [
      "# Title",
      "**Bold** *italic* `code`",
      "- one",
      "- two",
      "1. first",
      "> quote",
      "```",
      "<script>alert(1)</script>",
      "```",
      "<img src=x onerror=alert(1)>",
      "[web](https://example.test) [bad](javascript:alert) [local](/path)",
    ].join("\n");
    expect(renderer.apply([mount(1, 1), setHole(1, 0, content)])).toEqual([]);
    const markdown = root.elements("cf-markdown")[0];
    expect(markdown.getAttribute("content")).toBe(content);
    expect(markdown.descendants("script")).toEqual([]);
    expect(markdown.descendants("img")).toEqual([]);
    expect(renderer.apply([setHole(1, 0, "## New")])).toEqual([]);
    expect(markdown.getAttribute("content")).toBe("## New");
    expect(markdown.descendants("a")).toEqual([]);
    expect(renderer.apply([setHole(1, 0, 42)])).toHaveLength(1);
    expect(markdown.getAttribute("content")).toBeNull();
  });

  it("decodes CRAB tag 3 after debug and rejects inconsistent succession", () => {
    const planHash = "ab".repeat(32);
    const bundleHash = "12".repeat(32);
    const result = {
      kind: "found",
      planHash,
      bundleHash,
      compilerVersion: "v1",
      entry: "a.ts",
      modules: new Map([["a.ts", Uint8Array.of(97)]]),
      debug: Uint8Array.of(42),
      history: [
        { planHash: "cd".repeat(32), bundleHash, sameBundle: false },
        { planHash, bundleHash, sameBundle: true },
      ],
    } as const;
    const reply = { kind: "bundle", seq: 1n, requestId: 2, result } as const;
    const bytes = encodeMessage(reply);
    expect(bytes[5 + 1 + 4 + 8 + 4 + 32]).toBe(3);
    expect(decodeServerMessage(bytes)).toEqual(reply);
    expect(() => decodeServerMessage(bytes.slice(0, -1))).toThrow();
    bytes[bytes.length - 5] = 0;
    expect(() => decodeServerMessage(bytes)).toThrow(
      "Invalid installation history",
    );
  });

  it("says that a text is withheld and leaves an attribute at its default", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("p", [{ kind: "Hole", hole: 0 }], [["title", {
          kind: "Hole",
          hole: 1,
        }]]),
        [{ kind: "Text" }, { kind: "Attribute" }],
      ),
    );
    renderer.apply([mount(1, 1)]);
    const [paragraph] = root.elements("p");
    const cases: [unknown, string][] = [
      ["refused", "refused"],
      [new UnavailableValue("refused"), "Not shown to you"],
      [new UnavailableValue("error"), ""],
      ["9 euros", "9 euros"],
      [undefined, ""],
    ];
    for (const [value, text] of cases) {
      expect(renderer.apply([setHole(1, 0, value)])).toEqual([]);
      expect(paragraph.textContent).toBe(text);
      expect(paragraph.attributes.has("title")).toBe(false);
    }
  });

  it("requires an actual trusted marker for the policy named by the sink", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("p", [{ kind: "Hole", hole: 0 }], [["title", {
          kind: "Hole",
          hole: 0,
        }]]),
        [{ kind: "Trusted", policy: 5 }],
      ),
    );
    expect(
      renderer.apply([
        mount(1, 1),
        setHole(1, 0, new TrustedValue(5, "<b>trusted</b>")),
      ]),
    ).toEqual([]);
    const [paragraph] = root.elements("p");
    expect(paragraph.textContent).toBe("<b>trusted</b>");
    expect(paragraph.attributes.get("title")).toBe("<b>trusted</b>");
    for (
      const value of [
        "untrusted",
        { policy: 5, value: "untrusted" },
        new TrustedValue(2, "different"),
      ]
    ) {
      expect(renderer.apply([setHole(1, 0, value)])).toEqual([
        {
          kind: "sink-violation",
          changeIndex: 0,
          templateKey: key(1),
          hole: 0,
        },
      ]);
      expect(paragraph.textContent).toBe("");
      expect(paragraph.attributes.has("title")).toBe(false);
    }
    expect(renderer.apply([setHole(1, 0, undefined)])).toEqual([]);
  });

  it("reflects constant and changing ARIA names on component elements", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template({
        kind: "Component",
        component: "test-field",
        properties: new Map([
          ["aria-label", { kind: "Constant", value: 0 }],
          ["aria-description", { kind: "Hole", hole: 0 }],
        ]),
        children: [],
        events: new Map(),
      }, [{ kind: "ComponentProperty", property: "aria-description" }]),
      new Map([[0, "Title"]]),
    );
    expect(renderer.apply([mount(1, 1), setHole(1, 0, "Required")])).toEqual(
      [],
    );
    const [field] = root.elements("test-field");
    expect(field.attributes.get("aria-label")).toBe("Title");
    expect(field.attributes.get("aria-description")).toBe("Required");
    expect(renderer.apply([setHole(1, 0, undefined)])).toEqual([]);
    expect(field.attributes.has("aria-description")).toBe(false);
  });

  it("rejects guest capabilities, unknown elements and properties of other controls", () => {
    for (const tag of ["cf-iframe", "unknown-control", "cf-button"]) {
      for (
        const property of [
          "script",
          "assets",
          "bridge",
          "context",
          "innerHTML",
          "srcdoc",
          "value",
          "items",
        ]
      ) {
        const { renderer } = fixture();
        renderer.registerTemplate(
          key(1),
          template({
            kind: "Component",
            component: tag,
            properties: new Map([[property, { kind: "Hole", hole: 0 }]]),
            children: [],
            events: new Map(),
          }, [{ kind: "ComponentProperty", property }]),
        );
        expect(renderer.apply([mount(1, 1), setHole(1, 0, "ignored")])).toEqual(
          tag === "cf-iframe"
            ? [
              {
                kind: "invalid-template",
                changeIndex: 0,
                templateKey: key(1),
                message: "Template guest frames require a guest declaration",
              },
              {
                kind: "unknown-target",
                changeIndex: 1,
              },
            ]
            : [
              {
                kind: "sink-violation",
                changeIndex: 1,
                templateKey: key(1),
                hole: 0,
              },
            ],
        );
      }
    }
  });

  it("sets and resets a named component property and supports a registered binding", () => {
    const writes: unknown[] = [];
    const { root, renderer } = fixture({
      components: {
        bindProperty: (_element, name) =>
          name === "name"
            ? (value) => {
              writes.push(value);
            }
            : undefined,
      },
    });
    renderer.registerTemplate(
      key(1),
      template({
        kind: "Component",
        component: "cf-input",
        properties: new Map([
          ["value", { kind: "Hole", hole: 0 }],
          ["name", { kind: "Hole", hole: 1 }],
          ["placeholder", { kind: "Constant", value: 0 }],
        ]),
        children: [],
        events: new Map(),
      }, [
        { kind: "ComponentProperty", property: "value" },
        { kind: "ComponentProperty", property: "name" },
      ]),
      new Map([[0, "constant"]]),
    );
    expect(renderer.apply([
      mount(1, 1),
      setHole(1, 0, "\ud800edit"),
      setHole(1, 1, "name"),
    ])).toEqual([]);
    const [field] = root.elements("cf-input");
    expect(field.value).toBe("\ud800edit");
    expect(Reflect.get(field, "placeholder")).toBe("constant");
    expect(renderer.apply([setHole(1, 0, undefined), setHole(1, 1, undefined)]))
      .toEqual([]);
    expect(field.value).toBe("");
    expect(writes).toEqual(["name", undefined]);
  });
});
