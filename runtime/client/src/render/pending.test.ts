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

function setup(wrap: (node: TemplateNode) => TemplateNode = (node) => node) {
  const events: RenderEvent[] = [];
  const { root, renderer } = fixture({
    onEvent: (event) => events.push(event),
  });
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
