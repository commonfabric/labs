import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type Attribute,
  componentBindings,
  type RenderEvent,
  type TemplateNode,
} from "../../src/mod.ts";
import type { ValueShape } from "../../src/render/ir.ts";
import { UnavailableValue } from "../../src/render/sinks.ts";
import {
  binding,
  element,
  fixture,
  insert,
  key,
  listNode,
  mount,
  setHole,
  template,
} from "../fixtures.ts";

const withheld = new UnavailableValue("refused");
const property = (name: string) => ({
  kind: "ComponentProperty" as const,
  property: name,
});

/** Mounts one control whose first hole is `name`, and counts its events. */
function control(
  tag: string,
  name = "value",
  eventType = "input",
  disabled?: "hole",
) {
  const events: RenderEvent[] = [];
  const { root, renderer } = fixture({
    components: componentBindings,
    onEvent: (event) => events.push(event),
  });
  const attributes = new Map<string, Attribute>([
    [name, { kind: "Hole", hole: 0 }],
    ["slot", { kind: "Constant", value: 0 }],
  ]);
  if (disabled) attributes.set("disabled", { kind: "Hole", hole: 1 });
  const bound = new Map([[eventType, binding("value")]]);
  const child: TemplateNode = tag.includes("-")
    ? {
      kind: "Component",
      component: tag,
      properties: attributes,
      events: bound,
      children: [],
    }
    : element(tag, [], [...attributes], [...bound]);
  renderer.registerTemplate(
    key(1),
    template(
      element("main", [child]),
      [property(name), property("disabled")],
    ),
    new Map([[0, "end"]]),
  );
  expect(renderer.apply([mount(1, 1)])).toEqual([]);
  const [main] = root.elements("main");
  const [node] = main.elements(tag);
  return {
    renderer,
    main,
    node,
    events,
    /** Applies values to the first hole and, if given, to `disabled`. */
    set: (value: unknown, disabled?: unknown) =>
      expect(renderer.apply([
        setHole(1, 0, value),
        ...disabled === undefined ? [] : [setHole(1, 1, disabled)],
      ])).toEqual([]),
    disable: (value: unknown) =>
      expect(renderer.apply([setHole(1, 1, value)])).toEqual([]),
    notes: () => main.elements("span").map((note) => note.textContent),
    disabled: () => Reflect.get(node, "disabled"),
    edit: () =>
      node.dispatch(
        new CustomEvent(eventType, { detail: { value: "typed" } }),
      ),
  };
}

describe("a control with a withheld value", () => {
  const cases = [
    ["cf-input", "value", "cf-input", "Pear"],
    ["cf-textarea", "value", "cf-input", "Pear"],
    ["cf-select", "value", "cf-change", "Pear"],
    ["cf-message-input", "value", "cf-send", "Pear"],
    ["cf-checkbox", "checked", "cf-change", true],
    ["input", "value", "input", "Pear"],
    ["input", "checked", "change", true],
    ["select", "value", "change", "Pear"],
    ["textarea", "value", "input", "Pear"],
  ] as const;
  for (const [tag, name, eventType, value] of cases) {
    it(`closes \`${tag}\` for \`${name}\` and opens it with the next value`, () => {
      const field = control(tag, name, eventType);
      field.set(value);
      field.edit();
      expect(field.events.length).toBe(1);
      expect(field.notes()).toEqual([]);

      field.set(withheld);
      expect(field.notes()).toEqual(["Not shown to you"]);
      expect(field.disabled()).toBe(true);
      expect(Reflect.get(field.node, name) || "").toBe("");
      field.edit();
      expect(field.events.length).toBe(1);

      field.set(value);
      expect(field.notes()).toEqual([]);
      expect(field.disabled()).toBe(false);
      expect(Reflect.get(field.node, name)).toBe(value);
      field.edit();
      expect(field.events.length).toBe(2);
    });
  }

  it("leaves a control with an empty text open", () => {
    const field = control("cf-input", "value", "cf-input");
    for (const empty of ["", undefined]) {
      field.set(empty);
      expect(field.notes()).toEqual([]);
      expect(field.disabled()).not.toBe(true);
      field.edit();
    }
    expect(field.events.length).toBe(2);
  });

  it("gives other properties and other elements their default", () => {
    for (
      const [tag, name] of [["cf-input", "placeholder"], ["cf-tabs", "value"]]
    ) {
      const field = control(tag, name, "cf-change");
      field.set("Pear");
      field.set(withheld);
      expect(Reflect.get(field.node, name) || "").toBe("");
      expect(field.notes()).toEqual([]);
      expect(field.disabled()).not.toBe(true);
    }
  });

  it("follows the template's `disabled` once it is open again", () => {
    const field = control("cf-input", "value", "cf-input", "hole");
    // A page can set `disabled` before, with or after the withheld value.
    field.set("Pear", true);
    field.set(withheld);
    field.set("Pear");
    expect(field.disabled()).toBe(true);
    field.set(withheld, false);
    expect(field.disabled()).toBe(true);
    field.set("Pear");
    expect(field.disabled()).toBe(false);
    field.set(withheld);
    field.disable(true);
    field.disable(withheld);
    expect(field.disabled()).toBe(true);
    field.set("Pear");
    expect(field.disabled()).not.toBe(true);
  });

  it("puts its words into the slot of the control", () => {
    const field = control("cf-input");
    field.set(withheld);
    const [note] = field.main.elements("span");
    expect(note.getAttribute("slot")).toBe("end");
    expect(field.main.elements().indexOf(note)).toBe(1);
  });

  it("stays closed until each of its values is there", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("input", [], [
          ["value", { kind: "Hole", hole: 0 }],
          ["checked", { kind: "Hole", hole: 1 }],
        ]),
        [property("value"), property("checked")],
      ),
    );
    renderer.apply([
      mount(1, 1),
      setHole(1, 0, withheld),
      setHole(1, 1, withheld),
    ]);
    const open = () => root.elements("span").length === 0;
    expect(root.elements("span").length).toBe(1);
    renderer.apply([setHole(1, 0, "Pear")]);
    expect(open()).toBe(false);
    renderer.apply([setHole(1, 1, true)]);
    expect(open()).toBe(true);
  });

  it("closes without waiting for the report of a typed text", () => {
    const field = control("input", "value", "change");
    field.set("Pear");
    Reflect.set(field.node, "value", "Pearl");
    field.node.dispatch(
      Object.assign(new Event("input"), { composedPath: () => [field.node] }),
    );
    field.set("Plum");
    expect(Reflect.get(field.node, "value")).toBe("Pearl");
    field.set(withheld);
    expect(Reflect.get(field.node, "value") || "").toBe("");
    expect(field.disabled()).toBe(true);
    field.edit();
    expect(field.events).toEqual([]);
    field.set("Fig");
    expect(Reflect.get(field.node, "value")).toBe("Fig");
  });

  it("stays closed if the control refuses the next value", () => {
    const { root, renderer } = fixture();
    const choice: ValueShape = {
      kind: "literal",
      name: "",
      fields: [{ kind: "string", name: "pear", fields: [] }],
    };
    renderer.registerTemplate(
      key(1),
      template(
        element("input", [], [
          ["value", { kind: "Hole", hole: 0, shape: choice }],
        ]),
        [property("value")],
      ),
    );
    renderer.apply([mount(1, 1), setHole(1, 0, withheld)]);
    expect(renderer.apply([setHole(1, 0, 7)]))
      .toMatchObject([{ kind: "sink-violation" }]);
    expect(root.elements("span").length).toBe(1);
    expect(renderer.apply([setHole(1, 0, 0)])).toEqual([]);
    expect(root.elements("span").length).toBe(0);
  });

  it("applies the rest of an update after a withheld record", () => {
    const { root, renderer } = fixture({ components: componentBindings });
    renderer.registerTemplate(
      key(1),
      template(
        element("main", [
          {
            kind: "Component",
            component: "cf-theme",
            properties: new Map([["theme", {
              kind: "Hole",
              hole: 0,
              shape: {
                kind: "record",
                name: "",
                fields: [{ kind: "string", name: "accentColor", fields: [] }],
              },
            }]]),
            events: new Map(),
            children: [],
          },
          element("p", [], [["title", { kind: "Hole", hole: 1 }]]),
        ]),
        [property("theme"), { kind: "Attribute" }],
      ),
    );
    const show = (theme: unknown, title: string) =>
      renderer.apply([setHole(1, 0, theme), setHole(1, 1, title)]);
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [main] = root.elements("main");
    const [theme] = main.elements("cf-theme");
    expect(show({ 0: "red" }, "Pear")).toEqual([]);
    expect(Reflect.get(theme, "theme")).toEqual({ accentColor: "red" });
    expect(show(withheld, "Plum")).toEqual([]);
    expect(Reflect.get(theme, "theme")).toBeUndefined();
    expect(main.elements("p")[0].getAttribute("title")).toBe("Plum");
  });

  it("takes its words along when its row moves or goes", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(key(1), template(element("ul", [listNode])));
    renderer.registerTemplate(
      key(2),
      template(
        element("input", [], [["value", { kind: "Hole", hole: 0 }]]),
        [property("value")],
      ),
    );
    const list = { instance: 1, list: 0 };
    renderer.apply([
      mount(1, 1),
      ...insert(list, 2, "a"),
      ...insert(list, 3, "b"),
      setHole(2, 0, withheld),
      setHole(3, 0, "Pear"),
    ]);
    const [items] = root.elements("ul");
    const tags = () => items.elements().map(({ localName }) => localName);
    expect(tags()).toEqual(["input", "span", "input"]);
    renderer.apply([{ kind: "ListMove", list, key: "a" }]);
    expect(tags()).toEqual(["input", "input", "span"]);
    renderer.apply([{ kind: "ListRemove", list, key: "a" }]);
    expect(tags()).toEqual(["input"]);
  });
});
