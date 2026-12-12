import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type {
  Change,
  EventArgument,
  RenderEvent,
  RenderIssue,
} from "../src/mod.ts";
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

  it("sends only declared scalar detail values separately from reference handles", () => {
    const events: RenderEvent[] = [];
    const card = { id: "card" };
    const { root, renderer } = fixture({
      onEvent: (event) => events.push(event),
      components: {
        readHandle: (_element, _event, name) =>
          name === "card" ? { handled: true, value: card } : { handled: false },
      },
    });
    const gesture = binding("card");
    const args = new Map<number, EventArgument>(gesture.arguments);
    args.set(2, { kind: "Payload", name: "value" });
    args.set(3, { kind: "Payload", name: "invalid" });
    renderer.registerTemplate(
      key(1),
      template({
        kind: "Component",
        component: "cf-input",
        properties: new Map(),
        children: [],
        events: new Map([["cf-submit", { ...gesture, arguments: args }]]),
      }),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [input] = root.elements("cf-input");
    input.value = "old";
    const detail = {
      value: "renamed",
      invalid: card,
      get ignored(): never {
        throw new Error("Undeclared payload field");
      },
    };
    input.dispatch(new CustomEvent("cf-submit", { detail }));
    expect(events).toEqual([{
      instance: 1,
      bindingIndex: 0,
      eventType: "cf-submit",
      handles: { card },
      payload: { value: "renamed" },
    }]);
  });

  it("suppresses editing and submit events during IME composition even without a value handle", () => {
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
              ["keypress", binding("key")],
              ["beforeinput", binding()],
              ["change", binding()],
              ["cf-input", binding()],
              ["cf-change", binding()],
              ["cf-keydown", binding("key")],
              ["cf-keypress", binding("key")],
            ]),
          ],
          [],
          [["submit", binding()], ["cf-submit", binding()]],
        ),
        [{ kind: "ComponentProperty", property: "value" }],
      ),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [form] = root.elements("form");
    const [input] = form.elements("input");
    input.value = "編";
    input.dispatch(new Event("compositionstart", { bubbles: true }));
    for (
      const type of [
        "input",
        "change",
        "beforeinput",
        "cf-input",
        "cf-change",
        "cf-keydown",
        "cf-keypress",
        "keydown",
        "keypress",
      ]
    ) {
      const event = new Event(type, { bubbles: true });
      Object.defineProperty(event, "key", { value: "Enter" });
      input.dispatch(event);
    }
    for (const type of ["submit", "cf-submit"]) {
      const event = new Event(type, { cancelable: true });
      form.dispatch(event);
      expect(event.defaultPrevented).toBe(true);
    }
    expect(renderer.apply([
      setHole(1, 0, "old core value"),
      setHole(1, 0, ""),
    ])).toEqual([]);
    expect(input.value).toBe("編");
    expect(events).toEqual([]);
    input.dispatch(new Event("compositionend", { bubbles: true }));
    expect(input.value).toBe("");
    const composing = new Event("keydown");
    Object.defineProperty(composing, "isComposing", { value: true });
    input.dispatch(composing);
    expect(events).toEqual([]);

    input.value = "編集";
    input.dispatch(new Event("input"));
    const keydown = new Event("keydown");
    Object.defineProperty(keydown, "key", { value: "Enter" });
    input.dispatch(keydown);
    for (const type of ["cf-keydown", "cf-keypress"]) {
      const event = new Event(type);
      Object.defineProperty(event, "key", { value: "Enter" });
      input.dispatch(event);
    }
    form.dispatch(new Event("cf-submit"));
    expect(events).toEqual([
      {
        instance: 1,
        bindingIndex: 2,
        eventType: "input",
        handles: { value: "編集" },
      },
      {
        instance: 1,
        bindingIndex: 3,
        eventType: "keydown",
        handles: { key: "Enter" },
      },
      {
        instance: 1,
        bindingIndex: 9,
        eventType: "cf-keydown",
        handles: { key: "Enter" },
      },
      {
        instance: 1,
        bindingIndex: 10,
        eventType: "cf-keypress",
        handles: { key: "Enter" },
      },
      { instance: 1, bindingIndex: 1, eventType: "cf-submit", handles: {} },
    ]);
  });

  it("uses a registered absent handle value and falls back for an unhandled name", () => {
    const events: RenderEvent[] = [];
    const { root, renderer } = fixture({
      onEvent: (event) => events.push(event),
      components: {
        readHandle: (_element, _event, name) =>
          name === "value"
            ? { handled: true, value: undefined }
            : { handled: false },
      },
    });
    renderer.registerTemplate(
      key(1),
      template(
        element("input", [], [], [["input", binding("value", "checked")]]),
      ),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [input] = root.elements("input");
    input.value = "stale";
    input.checked = true;
    input.dispatch(new Event("input"));
    expect(events.length).toBe(1);
    expect(Object.entries(events[0].handles)).toEqual([
      ["value", undefined],
      ["checked", true],
    ]);
  });

  it("reports a rejected deferred write when composition ends", () => {
    const issues: RenderIssue[] = [];
    const { root, renderer } = fixture({
      onDeferredIssue: (issue) => issues.push(issue),
      components: {
        bindProperty: () => ({
          write(value) {
            if (value === "invalid") throw new Error("rejected value");
          },
        }),
      },
    });
    renderer.registerTemplate(
      key(1),
      template(element("input", [], [["value", { kind: "Hole", hole: 0 }]]), [
        { kind: "ComponentProperty", property: "value" },
      ]),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [input] = root.elements("input");
    input.dispatch(new Event("compositionstart", { bubbles: true }));
    expect(renderer.apply([setHole(1, 0, "invalid")])).toEqual([]);
    expect(issues).toEqual([]);
    input.dispatch(new Event("compositionend", { bubbles: true }));
    expect(issues).toEqual([{
      kind: "sink-violation",
      changeIndex: 0,
      templateKey: key(1),
      hole: 0,
    }]);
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
