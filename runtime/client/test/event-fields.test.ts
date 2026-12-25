/** What a bound handler's event fields carry out of a rendered element. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type {
  EventBinding,
  RenderEvent,
  SinkClass,
  TemplateNode,
} from "../src/mod.ts";
import {
  binding,
  element,
  fixture,
  key,
  mount,
  setHole,
  template,
} from "./fixtures.ts";

/** A binding whose handler declares the given event fields. */
function fields(...names: string[]): EventBinding {
  return {
    target: { kind: "Handler", handler: 3 },
    argument_row_type: 1,
    arguments: new Map(
      names.map((name, i) => [i, { kind: "Payload", name }] as const),
    ),
    lookups: [],
    session_reads: new Set(),
    prediction: { kind: "ConfirmedOnly" },
  };
}

const secret = "only-ada-reads-this";
const text: SinkClass = { kind: "Text" };

type Root = ReturnType<typeof fixture>["root"];
type Mounted = ReturnType<Root["elements"]>[number];

/**
 * Mounts `root` with its only hole and its only constant set to `secret`,
 * lets `act` change the element of `tag` and dispatch an event on it, and
 * returns the payloads.
 */
function payloads(
  root: TemplateNode,
  tag: string,
  act: (element: Mounted) => void,
) {
  const events: RenderEvent[] = [];
  const f = fixture({ onEvent: (e) => events.push(e) });
  f.renderer.registerTemplate(
    key(1),
    template(root, [text]),
    new Map([[0, secret]]),
  );
  expect(f.renderer.apply([mount(1, 1), setHole(1, 0, secret)])).toEqual([]);
  act(f.root.elements(tag)[0]);
  return events.map((e) => e.payload);
}

/** Dispatches a component event with `detail`. */
function send(type: string, detail: object) {
  return (element: Mounted) =>
    element.dispatch(new CustomEvent(type, { detail }));
}

/** A component whose child text is the only hole. */
function component(tag: string, type: string, names: string[]): TemplateNode {
  return {
    kind: "Component",
    component: tag,
    properties: new Map(),
    events: new Map([[type, fields(...names)]]),
    children: [{ kind: "Hole", hole: 0 }],
  };
}

/** A native input whose value and title hold the secret. */
function input(type: string, names: string[]): TemplateNode {
  return {
    kind: "Element",
    tag: "input",
    attributes: new Map([
      ["value", { kind: "Constant", value: 0 }],
      ["title", { kind: "Constant", value: 0 }],
    ]),
    events: new Map([[type, fields(...names)]]),
    children: [{ kind: "Hole", hole: 0 }],
  };
}

describe("event fields", () => {
  it("carry no rendered text, attribute or event field of a clicked element", () => {
    expect(payloads(
      {
        kind: "Element",
        tag: "button",
        attributes: new Map([["value", { kind: "Constant", value: 0 }]]),
        events: new Map([[
          "click",
          fields("textContent", "value", "title", "timeStamp", "detail"),
        ]]),
        children: [{ kind: "Hole", hole: 0 }],
      },
      "button",
      (button) => button.dispatch(new Event("click", { bubbles: true })),
    )).toEqual([{}]);
    expect(payloads(
      component("cf-card", "click", ["textContent"]),
      "cf-card",
      (card) => card.dispatch(new Event("click", { bubbles: true })),
    )).toEqual([{}]);
  });

  it("separate pin choices, background clicks and user moves from rendered map data", () => {
    const detail = {
      index: 2,
      lat: 3,
      lng: 4,
      zoom: 5,
      title: secret,
      marker: secret,
      selection: 6,
      center: secret,
      value: secret,
    };
    for (
      const [event, expected] of [
        ["cf-marker-click", { index: 2 }],
        ["cf-click", { lat: 3, lng: 4 }],
        ["cf-bounds-change", { lat: 3, lng: 4, zoom: 5 }],
      ] as const
    ) {
      expect(
        payloads(
          component("cf-map", event, Object.keys(detail)),
          "cf-map",
          send(event, detail),
        ),
      ).toEqual([expected]);
    }
  });

  it("carry the value a person typed and the box they checked", () => {
    expect(
      payloads(input("input", ["value", "type", "title"]), "input", (e) => {
        Reflect.set(e, "value", "typed");
        e.dispatch(new Event("input", { bubbles: true }));
      }),
    ).toEqual([{ value: "typed", type: "input" }]);
    expect(payloads(input("change", ["checked"]), "input", (e) => {
      e.setAttribute("type", "checkbox");
      e.checked = true;
      e.dispatch(new Event("change", { bubbles: true }));
    })).toEqual([{ checked: true }]);
  });

  for (
    const type of [
      "click",
      "focus",
      "blur",
      "submit",
      "keydown",
      "pointermove",
      "pointerdown",
      "pointerup",
    ]
  ) {
    it(`never read a native input's value or checked state on ${type}`, () => {
      expect(
        payloads(
          input(type, ["value", "checked", "type", "detail"]),
          "input",
          (e) => {
            e.value = secret;
            Object.defineProperties(e, {
              value: {
                get() {
                  throw new Error("Read value");
                },
              },
              checked: {
                get() {
                  throw new Error("Read checked");
                },
              },
            });
            e.dispatch(new Event(type));
            send(type, { value: secret, checked: true, type: secret })(e);
          },
        ),
      ).toEqual([{}, {}]);
    });
  }

  it("apply the edit boundary to scalar handle reads too", () => {
    const events: RenderEvent[] = [];
    const f = fixture({ onEvent: (event) => events.push(event) });
    f.renderer.registerTemplate(
      key(1),
      template(element("input", [], [], [
        ["click", binding("value", "checked")],
      ])),
    );
    expect(f.renderer.apply([mount(1, 1)])).toEqual([]);
    const [control] = f.root.elements("input");
    control.value = secret;
    control.checked = true;
    control.dispatch(new Event("click"));
    expect(events.map((event) => event.handles)).toEqual([{
      value: undefined,
      checked: undefined,
    }]);
  });

  for (const type of ["input", "change"]) {
    it(`omits a checkbox or radio value on ${type} as the input type changes`, () => {
      const events: RenderEvent[] = [];
      const { renderer, root } = fixture({ onEvent: (e) => events.push(e) });
      renderer.registerTemplate(
        key(1),
        template(
          element("input", [], [["type", { kind: "Hole", hole: 0 }]], [
            [type, fields("value", "checked", "type")],
          ]),
          [{ kind: "Attribute" }],
        ),
      );
      expect(renderer.apply([mount(1, 1)])).toEqual([]);
      const [control] = root.elements("input");
      for (const kind of ["checkbox", "RADIO", "text"]) {
        expect(renderer.apply([setHole(1, 0, kind)])).toEqual([]);
        control.value = kind === "text" ? "typed" : secret;
        control.checked = kind === "checkbox";
        control.dispatch(new Event(type));
      }
      expect(events.map((e) => e.payload)).toEqual([
        { checked: true, type },
        { checked: false, type },
        { value: "typed", type },
      ]);
    });

    it(`read ${type} from the control, ignoring custom detail and unrelated fields`, () => {
      for (const tag of ["input", "select", "textarea"]) {
        const node = element(tag, [{ kind: "Hole", hole: 0 }], [], [[
          type,
          fields("value", "type", "checked", "detail"),
        ]]);
        expect(payloads(node, tag, (e) => {
          e.value = "chosen";
          e.checked = true;
          send(type, { value: secret, type: secret, checked: true })(e);
        })).toEqual([{ value: "chosen", type }]);
      }
      expect(payloads(input(type, ["checked"]), "input", (e) => {
        e.setAttribute("type", "radio");
        e.checked = false;
        e.dispatch(new Event(type));
      })).toEqual([{ checked: false }]);
    });
  }

  for (const type of ["input", "change", "cf-change"]) {
    it(`ignore ${type} from a descendant even on another control`, () => {
      for (const tag of ["div", "input", "cf-card", "cf-select", "cf-input"]) {
        const root = tag.startsWith("cf-")
          ? component(tag, type, ["value"])
          : element(tag, [{ kind: "Hole", hole: 0 }], [], [[
            type,
            fields("value"),
          ]]);
        expect(payloads(root, tag, (parent) => {
          parent.value = secret;
          const child = parent.dom.createElement("input");
          parent.insertBefore(child, null);
          child.value = secret;
          child.dispatch(
            new CustomEvent(type, { bubbles: true, detail: { value: secret } }),
          );
        })).toEqual([]);
      }
    });
  }

  for (
    const [tag, type] of [
      ["cf-card", "cf-change"],
      ["cf-unknown", "change"],
      ["cf-input", "change"],
      ["cf-select", "unexpected"],
      ["cf-chip", "cf-click"],
      ["cf-chip", "cf-remove"],
      ["cf-input", "cf-focus"],
      ["cf-textarea", "cf-blur"],
      ["cf-copy-button", "cf-copy-error"],
      ["cf-button", "click"],
      ["cf-checkbox", "input"],
    ]
  ) {
    it(`send no detail for ${type} on ${tag}`, () => {
      const detail = {
        secret,
        value: secret,
        title: secret,
        label: secret,
        name: secret,
        text: secret,
        checked: true,
      };
      expect(
        payloads(
          component(tag, type, [...Object.keys(detail), "detail"]),
          tag,
          send(type, detail),
        ),
      ).toEqual([{}]);
    });
  }

  for (
    const [tag, type, entered] of [
      ["cf-select", "cf-change", { value: "chosen" }],
      ["cf-select", "change", { value: "chosen" }],
      ["cf-checkbox", "cf-change", { checked: false }],
      ["cf-textarea", "cf-input", { value: "typed" }],
      ["cf-input", "cf-submit", { value: "typed" }],
      ["cf-input", "cf-keydown", { key: "a", shiftKey: false }],
      ["cf-list-item", "cf-expand", { expanded: true }],
      ["cf-tabs", "cf-change", { value: "chosen" }],
      ["cf-collapsible", "cf-toggle", { open: true }],
      ["cf-code-editor", "cf-change", {
        from: 0,
        to: 3,
        version: 1,
        hasUnconfirmedBefore: false,
      }],
      ["cf-message-input", "cf-send", { message: "typed" }],
      ["cf-markdown", "cf-checkbox-change", { index: 0, checked: true }],
      ["cf-submit-input", "submit", { text: "typed", value: "typed" }],
    ] as const
  ) {
    it(`limit ${type} on ${tag} to the person's input`, () => {
      const detail = {
        value: secret,
        oldValue: secret,
        text: secret,
        name: secret,
        title: secret,
        label: secret,
        items: secret,
        indeterminate: true,
        ...entered,
      };
      expect(
        payloads(
          component(tag, type, Object.keys(detail)),
          tag,
          send(type, detail),
        ),
      ).toEqual([entered]);
    });
  }

  it("send the fields of a selection to a handler that takes it whole", () => {
    const selection = {
      from: 0,
      to: 3,
      version: 1,
      hasUnconfirmedBefore: false,
    };
    const type = "cf-selection-change";
    for (const taken of [["detail"], Object.keys(selection)]) {
      expect(payloads(
        component("cf-code-editor", type, taken),
        "cf-code-editor",
        send(type, { ...selection, text: secret, value: secret }),
      )).toEqual([selection]);
    }
  });

  it("read only own data properties of approved detail", () => {
    for (
      const detail of [Object.create({ value: secret }), {
        get value(): never {
          throw new Error("Read accessor");
        },
      }]
    ) {
      expect(
        payloads(
          component("cf-input", "cf-input", ["value", "detail"]),
          "cf-input",
          send("cf-input", detail),
        ),
      ).toEqual([{}]);
    }
  });

  it("carry only the data a control declares, not a property it echoes", () => {
    expect(payloads(
      component("cf-list-item", "cf-click", ["label"]),
      "cf-list-item",
      send("cf-click", { label: secret }),
    )).toEqual([{}]);
    expect(payloads(
      component("cf-list-item", "cf-expand", ["expanded", "label"]),
      "cf-list-item",
      send("cf-expand", { expanded: true, label: secret }),
    )).toEqual([{ expanded: true }]);
    expect(payloads(
      component("cf-keybind", "cf-keybind", ["code", "name"]),
      "cf-keybind",
      send("cf-keybind", { code: "KeyK", name: secret }),
    )).toEqual([{ code: "KeyK" }]);
    expect(payloads(
      component("cf-input", "cf-change", ["value", "oldValue", "name"]),
      "cf-input",
      send("cf-change", { value: "typed", oldValue: secret, name: secret }),
    )).toEqual([{ value: "typed" }]);
    expect(payloads(
      component("cf-tabs", "cf-change", ["value", "oldValue"]),
      "cf-tabs",
      send("cf-change", { value: "next", oldValue: secret }),
    )).toEqual([{ value: "next" }]);
    expect(payloads(
      component("cf-copy-button", "cf-copy-success", ["text", "length"]),
      "cf-copy-button",
      send("cf-copy-success", { text: secret, length: secret.length }),
    )).toEqual([{}]);
  });
});
