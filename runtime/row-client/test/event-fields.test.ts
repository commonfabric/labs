/** What a bound handler's event fields carry out of a rendered element. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type {
  EventBinding,
  RenderEvent,
  SinkClass,
  TemplateNode,
} from "../src/mod.ts";
import { fixture, key, mount, setHole, template } from "./fixtures.ts";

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

/** A native input whose title holds the secret. */
function input(type: string, names: string[]): TemplateNode {
  return {
    kind: "Element",
    tag: "input",
    attributes: new Map([["title", { kind: "Constant", value: 0 }]]),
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

  it("carry the value a person typed and the box they checked", () => {
    expect(
      payloads(input("input", ["value", "type", "title"]), "input", (e) => {
        Reflect.set(e, "value", "typed");
        e.dispatch(new Event("input", { bubbles: true }));
      }),
    ).toEqual([{ value: "typed", type: "input" }]);
    expect(payloads(input("change", ["checked"]), "input", (e) => {
      Reflect.set(e, "checked", true);
      e.dispatch(new Event("change", { bubbles: true }));
    })).toEqual([{ checked: true }]);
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
