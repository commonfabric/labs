/** Checks the lifetime and placement of provisional display values. */

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import {
  binding,
  element,
  fixture,
  insert,
  key,
  listNode,
  mount,
  template,
} from "../../test/fixtures.ts";
import type { RenderEvent } from "./change.ts";
import type { Attribute, TemplateNode } from "./ir.ts";

function recording() {
  const events: RenderEvent[] = [];
  return { events, ...fixture({ onEvent: (event) => events.push(event) }) };
}

function setup(wrap: (node: TemplateNode) => TemplateNode = (node) => node) {
  const { events, root, renderer } = recording();
  const group = { kind: "Constant", value: 0 } as const;
  const button = element("button", [], [
    ["data-pending-group", group],
    ["data-pending-text", { kind: "Hole", hole: 0 }],
  ], [["click", binding()]]);
  const output = element("span", [], [["data-pending-output", group]]);
  renderer.registerTemplate(
    key(1),
    template(element("div", [button, wrap(output)]), [{ kind: "Attribute" }]),
    new Map([[0, "entry"], [1, "button"], [2, "group"]]),
  );
  const change = (
    value: string,
  ) => ({ kind: "SetHole", instance: 1, hole: 0, value } as const);
  expect(renderer.apply([mount(1, 1), change("first")])).toEqual([]);
  const [control] = root.descendants("button");
  const [target] = root.descendants("span");
  const capture = () => {
    control.dispatch(new Event("click"));
    const event = events.pop()!;
    expect(event).toBeDefined();
    return event;
  };
  return {
    renderer,
    target,
    capture,
    edit: (value: string) => renderer.apply([change(value)]),
    pending: renderer.pendingDisplays,
  };
}

const itemConstants = new Map([[0, "value"], [1, "item"], [2, "six"]]);

function scopedPair(scope: Attribute = { kind: "Constant", value: 1 }) {
  const group = { kind: "Constant", value: 0 } as const;
  return template(
    element("li", [
      element("button", [], [
        ["data-pending-group", group],
        ["data-pending-scope", scope],
        ["data-pending-text", { kind: "Constant", value: 2 }],
      ], [["click", binding()]]),
      element("span", [], [
        ["data-pending-output", group],
        ["data-pending-scope", scope],
      ]),
    ]),
    scope.kind === "Hole" ? [{ kind: "Attribute" }] : [],
  );
}

describe("pending", () => {
  it("keeps repeated group names in the same list item across moves", () => {
    const { root, renderer, events } = recording();
    const list = { instance: 1, list: 0 };
    renderer.registerTemplate(key(1), template(element("ul", [listNode])));
    renderer.registerTemplate(key(2), scopedPair(), itemConstants);
    expect(renderer.apply([
      mount(1, 1),
      ...insert(list, 2, "a"),
      ...insert(list, 3, "b"),
    ])).toEqual([]);
    const values = () => root.descendants("span").map((s) => s.textContent);
    root.descendants("button")[1].dispatch(new Event("click"));
    expect(renderer.pendingDisplays.start(events[0], "one")).toBe(true);
    expect(values()).toEqual(["", "six"]);
    expect(renderer.apply([
      { kind: "ListMove", list, key: "b", before: "a" },
    ])).toEqual([]);
    expect(values()).toEqual(["six", ""]);
    renderer.pendingDisplays.clear();
    expect(values()).toEqual(["", ""]);
  });

  it("cannot match a missing item or an unknown scope to a pattern", () => {
    for (const value of ["item", "other"]) {
      const { root, renderer, events } = recording();
      renderer.registerTemplate(
        key(1),
        scopedPair(),
        new Map(itemConstants).set(1, value),
      );
      expect(renderer.apply([mount(1, 1)])).toEqual([]);
      root.descendants("button")[0].dispatch(new Event("click"));
      expect(renderer.pendingDisplays.start(events[0], "one")).toBe(false);
      expect(root.descendants("span")[0].textContent).toBe("");
    }
  });

  it("cannot inherit a containing list item through a pattern slot", () => {
    const { root, renderer, events } = recording();
    const list = { instance: 1, list: 0 };
    renderer.registerTemplate(key(1), template(element("ul", [listNode])));
    renderer.registerTemplate(
      key(2),
      template({ kind: "Application", sub_plan: 1, bindings: new Map() }),
    );
    renderer.registerTemplate(key(3), scopedPair(), itemConstants);
    expect(renderer.apply([
      mount(1, 1),
      ...insert(list, 2, "a"),
      mount(3, 3, { kind: "slot", instance: 2, slot: 0 }),
    ])).toEqual([]);
    root.descendants("button")[0].dispatch(new Event("click"));
    expect(renderer.pendingDisplays.start(events[0], "one")).toBe(false);
    expect(root.descendants("span")[0].textContent).toBe("");
  });

  it("does not choose a scope from a hole in an item", () => {
    const { root, renderer, events } = recording();
    const list = { instance: 1, list: 0 };
    renderer.registerTemplate(key(1), template(element("ul", [listNode])));
    renderer.registerTemplate(
      key(2),
      scopedPair({ kind: "Hole", hole: 0 }),
      itemConstants,
    );
    expect(renderer.apply([
      mount(1, 1),
      ...insert(list, 2, "a"),
      { kind: "SetHole", instance: 2, hole: 0, value: "item" },
    ])).toEqual([]);
    root.descendants("button")[0].dispatch(new Event("click"));
    expect(renderer.pendingDisplays.start(events[0], "one")).toBe(false);
    expect(root.descendants("span")[0].textContent).toBe("");
  });

  it("keeps the first preview until a second gesture gets an event ID", () => {
    const { target, pending, capture } = setup();
    const first = capture();
    pending.start(first);
    pending.start(first, "one");
    const declined = capture();
    pending.start(declined);
    pending.discard(declined);
    expect(target.textContent).toBe("first");
    const second = capture();
    pending.start(second);
    expect(target.textContent).toBe("first");
    pending.start(second, "two");
    expect(target.textContent).toBe("");
    pending.clear((id) => id === "one" || id === "two");
    pending.start(capture(), "three");
    expect(target.textContent).toBe("first");
  });

  it("reads a component's enum values by their names", () => {
    const { root, renderer, events } = recording();
    const literal = (...names: string[]) => ({
      kind: "literal",
      name: "",
      fields: names.map((name) => ({ kind: "string", name, fields: [] })),
    });
    renderer.registerTemplate(
      key(1),
      template(
        element("div", [
          {
            kind: "Component",
            component: "cf-textarea",
            properties: new Map([
              ["data-pending-group", {
                kind: "Hole",
                hole: 0,
                shape: literal("vote", "entry"),
              }],
              ["data-pending-text", {
                kind: "Hole",
                hole: 1,
                shape: literal("Saving", "Sending"),
              }],
            ]),
            events: new Map([["click", binding()]]),
            children: [],
          },
          element("span", [], [[
            "data-pending-output",
            { kind: "Constant", value: 0 },
          ]]),
        ]),
        ["data-pending-group", "data-pending-text"].map((property) => ({
          kind: "ComponentProperty",
          property,
        })),
      ),
      new Map([[0, "entry"]]),
    );
    expect(renderer.apply([
      mount(1, 1),
      { kind: "SetHole", instance: 1, hole: 0, value: 1 },
      { kind: "SetHole", instance: 1, hole: 1, value: 1 },
    ])).toEqual([]);
    root.descendants("cf-textarea")[0].dispatch(new Event("click"));
    renderer.pendingDisplays.start(events.pop()!, "one");
    expect(root.descendants("span")[0].textContent).toBe("Sending");
  });

  it("keeps a submitted value while typing and releases it on refusal", () => {
    const { target, pending, capture, edit } = setup();
    const event = capture();
    expect(target.textContent).toBe("");
    pending.start(event, "post");
    expect(target.textContent).toBe("first");
    edit("second");
    expect(target.textContent).toBe("first");
    pending.clear((id) => id === "post");
    expect(target.textContent).toBe("");
    pending.start(capture(), "next");
    expect(target.textContent).toBe("second");
  });

  it("marks an explicitly empty value as pending", () => {
    const { target, pending, capture, edit } = setup();
    edit("");
    pending.start(capture(), "clear");
    expect(target.textContent).toBe("");
    expect(target.getAttribute("aria-busy")).toBe("true");
    pending.clear();
    expect(target.getAttribute("aria-busy")).toBeNull();
  });

  it("removes a captured value when the core withdraws its source", () => {
    const { target, pending, capture, renderer } = setup();
    pending.start(capture(), "post");
    expect(target.textContent).toBe("first");
    renderer.apply([{
      kind: "SetHole",
      instance: 1,
      hole: 0,
      value: undefined,
    }]);
    expect(target.textContent).toBe("");
    expect(target.getAttribute("aria-busy")).toBeNull();
  });

  it("drops a gesture whose display was rebound before confirmation", () => {
    const { target, pending, capture, edit } = setup();
    const event = capture();
    edit("later");
    pending.start(event, "post");
    expect(target.textContent).toBe("");
  });

  it("shows the values at the turn of a gesture that waited", () => {
    const { target, pending, capture, edit } = setup();
    const event = capture();
    edit("later");
    pending.renew(event);
    expect(pending.start(event, "post")).toBe(true);
    expect(target.textContent).toBe("later");
  });

  it("waits for all conflicting receipts before accepting another preview", () => {
    const { target, pending, capture } = setup();
    for (const id of ["a", "b", "c"]) pending.start(capture(), id);
    expect(target.textContent).toBe("");
    pending.clear((id) => id !== "c");
    pending.start(capture(), "d");
    expect(target.textContent).toBe("");
    pending.clear();
    pending.start(capture(), "e");
    expect(target.textContent).toBe("first");
  });

  it("shows the selected choice in a screen group until refusal", () => {
    const { root, renderer, events } = recording();
    const constant = (value: number) => ({ kind: "Constant", value } as const);
    const choice = (text: number, pressed: boolean) =>
      element("button", [], [
        ["aria-pressed", constant(pressed ? 3 : 4)],
        ["data-pending-group", constant(0)],
        ["data-pending-text", constant(text)],
        ["data-pending-pressed", constant(3)],
        ["data-pending-rest", constant(4)],
      ], [["click", binding()]]);
    const output = element("span", [{ kind: "Hole", hole: 0 }], [
      ["data-pending-output", constant(0)],
    ]);
    const group = element("div", [choice(1, true), choice(2, false), output], [
      ["role", constant(5)],
    ]);
    renderer.registerTemplate(
      key(1),
      template({
        kind: "Component",
        component: "cf-screen",
        properties: new Map(),
        children: [group],
        events: new Map(),
      }, [{ kind: "Text" }]),
      new Map([
        [0, "color"],
        [1, "Red"],
        [2, "Blue"],
        [3, "true"],
        [4, "false"],
        [5, "group"],
      ]),
    );
    expect(renderer.apply([
      mount(1, 1),
      { kind: "SetHole", instance: 1, hole: 0, value: "Red" },
    ])).toEqual([]);
    const buttons = root.descendants("button");
    const selected = () => buttons.map((b) => b.getAttribute("aria-pressed"));
    const [name] = root.descendants("span");
    buttons[1].dispatch(new Event("click"));
    expect(renderer.pendingDisplays.start(events.pop()!, "one")).toBe(true);
    expect(name.textContent).toBe("Blue");
    expect(selected()).toEqual(["false", "true"]);
    renderer.pendingDisplays.clear();
    expect(name.textContent).toBe("Red");
    expect(selected()).toEqual(["true", "false"]);
  });

  it("keeps a group inside an interactive role out of previews", () => {
    const { target, pending, capture } = setup((node) =>
      element("div", [
        element("div", [node], [["role", { kind: "Constant", value: 2 }]]),
      ], [["role", { kind: "Constant", value: 1 }]])
    );
    expect(pending.start(capture(), "one")).toBe(false);
    expect(target.textContent).toBe("");
  });

  it("keeps a trusted group out of previews", () => {
    const { target, pending, capture } = setup((node) =>
      element("div", [node], [
        ["role", { kind: "Constant", value: 2 }],
        ["data-ui-pattern", { kind: "Constant", value: 0 }],
        ["data-ui-event-integrity", { kind: "Constant", value: 0 }],
      ])
    );
    expect(pending.start(capture(), "one")).toBe(false);
    expect(target.textContent).toBe("");
  });

  it("keeps ordinary values outside a public render boundary", () => {
    const { target, pending, capture } = setup((node) => ({
      kind: "Component",
      component: "cf-cfc-render-boundary",
      properties: new Map(),
      children: [node],
      events: new Map(),
    }));
    pending.start(capture(), "post");
    expect(target.textContent).toBe("");
    expect(target.getAttribute("aria-busy")).toBeNull();
  });
});
