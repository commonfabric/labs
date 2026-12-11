import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type { Change, RenderEvent } from "../src/mod.ts";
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
} from "./fixtures.ts";

describe("events", () => {
  it("sends only declared handles from each instance of a shared template", () => {
    const events: RenderEvent[] = [];
    const { root, renderer } = fixture({
      onEvent: (event) => events.push(event),
    });
    const list = { instance: 1, list: 0 };
    renderer.registerTemplate(key(1), template(listNode));
    renderer.registerTemplate(
      key(2),
      template(element(
        "form",
        [
          element("input", [], [], [["click", binding("checked")], [
            "input",
            binding("value"),
          ]]),
        ],
        [],
        [["submit", binding()]],
      )),
    );
    expect(
      renderer.apply([
        mount(1, 1),
        ...insert(list, 2, "a"),
        ...insert(list, 3, "b"),
      ]),
    ).toEqual([]);
    const [first, second] = root.elements("form");
    for (const [index, form] of [first, second].entries()) {
      const [input] = form.elements("input");
      input.value = index === 0 ? "one\ud800" : "two";
      input.checked = index === 1;
      input.dispatch(new Event("click"));
      const event = new Event("input");
      Object.defineProperty(event, "ignored", {
        get: () => {
          throw new Error("Undeclared handle");
        },
      });
      input.dispatch(event);
      const submit = new Event("submit", { cancelable: true });
      form.dispatch(submit);
      expect(submit.defaultPrevented).toBe(true);
    }
    expect(events).toEqual([
      {
        instance: 2,
        bindingIndex: 1,
        eventType: "click",
        handles: { checked: false },
      },
      {
        instance: 2,
        bindingIndex: 2,
        eventType: "input",
        handles: { value: "one\ud800" },
      },
      { instance: 2, bindingIndex: 0, eventType: "submit", handles: {} },
      {
        instance: 3,
        bindingIndex: 1,
        eventType: "click",
        handles: { checked: true },
      },
      {
        instance: 3,
        bindingIndex: 2,
        eventType: "input",
        handles: { value: "two" },
      },
      { instance: 3, bindingIndex: 0, eventType: "submit", handles: {} },
    ]);
  });

  it("retains composed text and suppresses input and submit during IME composition", () => {
    const events: RenderEvent[] = [];
    const { root, renderer } = fixture({
      onEvent: (event) => events.push(event),
    });
    renderer.registerTemplate(
      key(1),
      template(
        element(
          "form",
          [
            element("input", [], [["value", { kind: "Hole", hole: 0 }]], [
              ["input", binding("value")],
              ["keydown", binding("key")],
            ]),
          ],
          [],
          [["submit", binding()]],
        ),
        [{ kind: "ComponentProperty", property: "value" }],
      ),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [form] = root.elements("form");
    const [input] = form.elements("input");
    input.value = "編";
    input.dispatch(new Event("compositionstart", { bubbles: true }));
    input.dispatch(new Event("input", { bubbles: true }));
    form.dispatch(new Event("submit"));
    expect(renderer.apply([setHole(1, 0, "old core value")])).toEqual([]);
    expect(input.value).toBe("編");
    expect(events).toEqual([]);
    input.dispatch(new Event("compositionend", { bubbles: true }));
    const composing = new Event("keydown");
    Object.defineProperty(composing, "isComposing", { value: true });
    input.dispatch(composing);
    expect(events).toEqual([]);

    input.value = "編集";
    input.dispatch(new Event("input"));
    const keydown = new Event("keydown");
    Object.defineProperty(keydown, "key", { value: "Enter" });
    input.dispatch(keydown);
    expect(renderer.apply([setHole(1, 0, "")])).toEqual([]);
    expect(input.value).toBe("");
    expect(events).toEqual([
      {
        instance: 1,
        bindingIndex: 1,
        eventType: "input",
        handles: { value: "編集" },
      },
      {
        instance: 1,
        bindingIndex: 2,
        eventType: "keydown",
        handles: { key: "Enter" },
      },
    ]);
  });

  it("forwards refusals in order while continuing a batch with an unknown target", () => {
    const refusals: Change[] = [];
    const { root, renderer } = fixture({
      onRefused: (refusal) => refusals.push(refusal),
    });
    renderer.registerTemplate(
      key(1),
      template(element("p", [{ kind: "Hole", hole: 0 }]), [
        { kind: "Text" },
      ]),
    );
    const refused = { kind: "Refused", event: 42, reason: "denied" } as const;
    expect(
      renderer.apply([
        setHole(1, 0, "unmounted"),
        refused,
        mount(1, 1),
        setHole(1, 0, "shown"),
      ]),
    )
      .toEqual([{ kind: "unknown-target", changeIndex: 0 }]);
    expect(refusals).toEqual([refused]);
    expect(root.textContent).toBe("shown");
  });
});
