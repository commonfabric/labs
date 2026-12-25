/** Checks the lifetime and placement of provisional display values. */

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import {
  binding,
  element,
  fixture,
  key,
  mount,
  template,
} from "../../test/fixtures.ts";
import type { RenderEvent } from "./change.ts";
import type { TemplateNode } from "./ir.ts";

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
    new Map([[0, "entry"]]),
  );
  const change = (
    value: string | undefined,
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
    edit: (value: string | undefined) => renderer.apply([change(value)]),
    pending: renderer.pendingDisplays,
  };
}

describe("pending", () => {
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
    pending.start(event, "post");
    expect(pending.shows("post")).toBe(true);
    expect(target.textContent).toBe("later");
  });

  it("shows nothing for a gesture that had no text at its turn", () => {
    const { target, pending, capture, edit } = setup();
    const event = capture();
    edit(undefined);
    pending.renew(event);
    edit("first");
    pending.start(event, "post");
    expect(target.textContent).toBe("");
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
