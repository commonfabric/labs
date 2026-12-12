import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { TrustedValue } from "../src/mod.ts";
import { element, fixture, key, mount, setHole, template } from "./fixtures.ts";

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

    it("requires guest frames to use a Component node", () => {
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
      expect(renderer.apply([mount(1, 1), mount(2, 2)])).toEqual([{
        kind: "invalid-template",
        changeIndex: 0,
        templateKey: key(1),
        message: "Template guest frames require a Component",
      }]);
      expect(root.elements("cf-iframe").length).toBe(1);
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

  it("allows only checked URL schemes and paths and clears rejected updates", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("a", [], [["href", { kind: "Hole", hole: 0 }]]),
        [{ kind: "Url" }],
      ),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [link] = root.elements("a");
    const allowed = [
      "http://example.test",
      "https://example.test",
      "mailto:a@example.test",
      "/relative",
      "./child",
      "../parent",
      "#target",
      "",
    ];
    for (const value of allowed) {
      expect(renderer.apply([setHole(1, 0, value)])).toEqual([]);
      expect(link.attributes.get("href")).toBe(value);
    }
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
        {},
        null,
      ]
    ) {
      expect(renderer.apply([setHole(1, 0, "/valid"), setHole(1, 0, value)]))
        .toEqual([
          {
            kind: "sink-violation",
            changeIndex: 1,
            templateKey: key(1),
            hole: 0,
          },
        ]);
      expect(link.attributes.has("href")).toBe(false);
    }
    expect(renderer.apply([setHole(1, 0, "/valid"), setHole(1, 0, undefined)]))
      .toEqual([]);
    expect(link.attributes.has("href")).toBe(false);
  });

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
      { kind: "sink-violation", changeIndex: 1, templateKey: key(1), hole: 1 },
    ]);
    expect(paragraph.attributes.has("style")).toBe(false);
    expect(paragraph.properties.has("color")).toBe(false);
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

  it("sets and resets a named component property and supports a registered binding", () => {
    const writes: unknown[] = [];
    const { root, renderer } = fixture({
      components: {
        bindProperty: (_element, name) =>
          name === "label"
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
        component: "test-field",
        properties: new Map([
          ["value", { kind: "Hole", hole: 0 }],
          ["label", { kind: "Hole", hole: 1 }],
          ["caption", { kind: "Constant", value: 0 }],
        ]),
        children: [],
        events: new Map(),
      }, [
        { kind: "ComponentProperty", property: "value" },
        { kind: "ComponentProperty", property: "label" },
      ]),
      new Map([[0, "constant"]]),
    );
    expect(renderer.apply([
      mount(1, 1),
      setHole(1, 0, "\ud800edit"),
      setHole(1, 1, "label"),
    ])).toEqual([]);
    const [field] = root.elements("test-field");
    expect(field.value).toBe("\ud800edit");
    expect(Reflect.get(field, "caption")).toBe("constant");
    expect(renderer.apply([setHole(1, 0, undefined), setHole(1, 1, undefined)]))
      .toEqual([]);
    expect(field.value).toBe("");
    expect(writes).toEqual(["label", undefined]);
  });
});
