import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type Change,
  componentBindings,
  type EventArgument,
  type RenderEvent,
  type RenderIssue,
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

/** Mounts a compiled event binding with separate host and editor values. */
function textField(
  tag: string,
  edit?: "cf-input" | "cf-change",
  properties: readonly string[] = edit ? ["value"] : [],
) {
  const events: RenderEvent[] = [];
  const { document, root, renderer } = fixture({
    components: componentBindings,
    onEvent: (event) => events.push(event),
  });
  const gesture = {
    ...binding(),
    arguments: new Map<number, EventArgument>([
      [0, { kind: "Payload", name: "detail" }],
      [1, { kind: "Payload", name: "value" }],
    ]),
  };
  const bindings = new Map([["cf-submit", gesture]]);
  if (edit) bindings.set(edit, gesture);
  renderer.registerTemplate(
    key(1),
    template({
      kind: "Component",
      component: tag,
      children: [],
      properties: new Map(
        properties.map((name, hole) => [name, { kind: "Hole", hole }]),
      ),
      events: bindings,
    }, properties.map((property) => ({ kind: "ComponentProperty", property }))),
  );
  expect(renderer.apply([mount(1, 1)])).toEqual([]);
  const [host] = root.elements(tag);
  const inner = document.createElement(
    tag === "cf-input" ? "input" : "textarea",
  );
  Object.assign(host, { shadowRoot: { querySelector: () => inner } });
  const submit = (buffered: string) => {
    const event = new CustomEvent("cf-submit", {
      detail: Object.freeze({ value: buffered }),
      cancelable: true,
    });
    host.dispatch(event);
    return event;
  };
  return { renderer, root, host, inner, events, submit };
}

/** Mounts a native field that reports its edits as `types`. */
function nativeField(
  tag: string,
  types: readonly ("input" | "change")[],
  type?: string,
) {
  const events: RenderEvent[] = [];
  const { document, root, renderer } = fixture({
    onEvent: (event) => events.push(event),
  });
  renderer.registerTemplate(
    key(1),
    template(
      element(
        tag,
        [],
        [
          ["value", { kind: "Hole", hole: 0 }],
          ...(type ? [["type", { kind: "Constant", value: 0 }]] as const : []),
        ],
        [...types, "keydown"].map((type) => [type, binding("value")]),
      ),
      [{ kind: "ComponentProperty", property: "value" }],
    ),
    new Map([[0, type]]),
  );
  expect(renderer.apply([mount(1, 1)])).toEqual([]);
  const [field] = root.elements(tag);
  const edits = renderer.pendingEdits;
  return {
    document,
    renderer,
    field,
    events,
    edits,
    /** Edits the field without leaving it. */
    type(value: string) {
      field.value = value;
      field.dispatch(new Event("input", { bubbles: true }));
    },
    /** Reports the text as the browser does when the person leaves the field. */
    change() {
      field.dispatch(new Event("change", { bubbles: true }));
      const gesture = events.at(-1)!;
      edits.start(gesture);
      return gesture;
    },
    leave: () => field.dispatch(new Event("focusout", { bubbles: true })),
    show(value: string, gesture?: RenderEvent) {
      expect(renderer.apply([setHole(1, 0, value)], gesture)).toEqual([]);
    },
  };
}

describe("events", () => {
  describe("cf-tabs", () => {
    for (const property of ["value", "$value"]) {
      it(`applies ${property} silently and sends one selection per change`, () => {
        const events: RenderEvent[] = [];
        const { root, renderer } = fixture({
          components: componentBindings,
          onEvent: (event) => events.push(event),
        });
        renderer.registerTemplate(
          key(1),
          template({
            kind: "Component",
            component: "cf-tabs",
            properties: new Map([[property, { kind: "Hole", hole: 0 }]]),
            children: [],
            events: new Map([["cf-change", binding("value")]]),
          }, [{ kind: "ComponentProperty", property }]),
        );
        expect(renderer.apply([mount(1, 1), setHole(1, 0, "one")])).toEqual([]);
        const [tabs] = root.elements("cf-tabs");
        expect(tabs.value).toBe("one");
        const child = tabs.dom.createElement("cf-select");
        tabs.insertBefore(child, null);
        child.dispatch(
          new CustomEvent("cf-change", {
            bubbles: true,
            detail: { value: "nested" },
          }),
        );
        expect(events).toEqual([]);
        const change = () =>
          tabs.dispatch(
            new CustomEvent("cf-change", {
              detail: { oldValue: "one", value: "two" },
            }),
          );
        change();
        expect(renderer.apply([setHole(1, 0, "two")])).toEqual([]);
        expect(tabs.value).toBe("two");
        renderer.dispose();
        change();
        expect(events.map((event) => event.handles)).toEqual([{
          value: "two",
        }]);
      });
    }
  });

  // A chip in a list item's action slot, a list item in another's detail
  // slot, or a collapsible in another, sends the same event names as its
  // container.
  for (
    const [tag, type, nested] of [
      ["cf-list-item", "cf-click", "cf-chip"],
      ["cf-list-item", "cf-expand", "cf-list-item"],
      ["cf-chip", "cf-click", "cf-chip"],
      ["cf-chip", "cf-remove", "cf-chip"],
      ["cf-collapsible", "cf-toggle", "cf-collapsible"],
    ]
  ) {
    it(`takes ${type} on ${tag} only from the ${tag} itself`, () => {
      const events: RenderEvent[] = [];
      const { root, renderer } = fixture({
        components: componentBindings,
        onEvent: (event) => events.push(event),
      });
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Component",
          component: tag,
          properties: new Map(),
          children: [],
          events: new Map([[type, binding()]]),
        }),
      );
      expect(renderer.apply([mount(1, 1)])).toEqual([]);
      const [host] = root.elements(tag);
      const child = host.dom.createElement(nested);
      host.insertBefore(child, null);
      child.dispatch(new CustomEvent(type, { bubbles: true }));
      expect(events).toEqual([]);
      host.dispatch(new CustomEvent(type, { bubbles: true }));
      expect(events.map((event) => event.eventType)).toEqual([type]);
    });
  }

  for (const tag of ["cf-input", "cf-textarea"]) {
    describe(tag, () => {
      it("submits each live value once, including a cleared editor", () => {
        const { inner, events, submit } = textField(tag);
        inner.value = "  first π  ";
        submit("");
        inner.value = "second";
        submit("  first π  ");
        inner.value = "";
        submit("second");
        expect(events.map((event) => event.payload)).toEqual([
          { detail: "  first π  ", value: "  first π  " },
          { detail: "second", value: "second" },
          { detail: "", value: "" },
        ]);
      });

      it("ignores a submit bubbling from another control", () => {
        const { host, inner, events } = textField(tag);
        inner.value = "outer";
        const child = host.dom.createElement("cf-input");
        host.insertBefore(child, null);
        child.dispatch(
          new CustomEvent("cf-submit", {
            bubbles: true,
            detail: { value: "nested" },
          }),
        );
        expect(events).toEqual([]);
      });

      it("suppresses submit until composition ends and sends the final text once", () => {
        const { host, inner, events, submit } = textField(tag);
        host.dispatch(new Event("compositionstart", { bubbles: true }));
        inner.value = "に";
        expect(submit("").defaultPrevented).toBe(true);
        expect(events).toEqual([]);
        inner.value = "日本";
        host.dispatch(new Event("compositionend", { bubbles: true }));
        submit("に");
        expect(events.map((event) => event.payload)).toEqual([
          { detail: "日本", value: "日本" },
        ]);
      });

      it("keeps newer edits through delayed echoes and accepts a submit clear", () => {
        const { renderer, root, host, inner, events, submit } = textField(
          tag,
          "cf-input",
        );
        expect(renderer.apply([mount(2, 1)])).toEqual([]);
        const peer = root.elements(tag)[1];
        const edits = renderer.pendingEdits;
        const unanswered = new Set<string>();
        const type = (value: string) => {
          inner.value = value;
          host.dispatch(new CustomEvent("cf-input", { detail: { value } }));
          edits.start(events.at(-1)!);
        };
        const show = (value: string, gesture?: RenderEvent) => {
          const changes = [setHole(1, 0, value), setHole(2, 0, value)];
          expect(renderer.apply(changes, gesture)).toEqual([]);
        };
        const reply = (index: number, value: string) => {
          unanswered.add(String(index));
          edits.sent(events[index], String(index));
          show(value, events[index]);
          expect(peer.value).toBe(value);
        };
        const answer = (index: number, value: string) => {
          unanswered.delete(String(index));
          show(value);
          edits.settle((id) => unanswered.has(id));
        };
        type("ab");
        type("");
        type("ax");
        reply(0, "ab");
        expect(inner.value).toBe("ax");
        reply(1, "");
        expect(inner.value).toBe("ax");
        submit(host.value);
        expect(events[3].payload?.value).toBe("ax");
        reply(2, "ax");
        expect(host.value).toBe("ax");
        answer(0, "ab");
        expect([host.value, inner.value]).toEqual(["ax", "ax"]);
        reply(3, "");
        expect([host.value, inner.value]).toEqual(["", ""]);
        answer(1, "");
        answer(2, "ax");
        expect([host.value, inner.value]).toEqual(["", ""]);
        answer(3, "");
        expect([host.value, inner.value, peer.value]).toEqual(["", "", ""]);
        show("elsewhere");
        expect([host.value, inner.value]).toEqual(["elsewhere", "elsewhere"]);
        expect(peer.value).toBe("elsewhere");
      });

      it("keeps a buffered edit when the preceding change is answered", () => {
        const { renderer, host, inner, events } = textField(tag, "cf-change");
        const edits = renderer.pendingEdits;
        const show = (value: string, gesture?: RenderEvent) =>
          expect(renderer.apply([setHole(1, 0, value)], gesture)).toEqual([]);
        const change = (value: string) => {
          inner.value = value;
          host.dispatch(new CustomEvent("cf-change", { detail: { value } }));
          const gesture = events.at(-1)!;
          edits.start(gesture);
          return gesture;
        };
        const buffer = (value: string) => {
          inner.value = value;
          host.dispatch(new Event("input"));
        };
        const older = change("a");
        buffer("ab");
        edits.sent(older, "older");
        show("a", older);
        edits.settle(() => false);
        expect(inner.value).toBe("ab");
        const newer = change("ab");
        show("ab", newer);
        edits.finish(newer);
        show("elsewhere");
        expect(inner.value).toBe("elsewhere");

        // The person restores the text, so the component reports no change.
        const last = change("b");
        buffer("bc");
        show("b", last);
        edits.finish(last);
        expect(inner.value).toBe("bc");
        host.dispatch(new Event("focusout"));
        expect(inner.value).toBe("b");
      });

      for (const other of [false, true]) {
        const source = other ? "another field" : "Enter";
        it(`keeps a buffered edit when the reply to ${source} comes`, () => {
          const { renderer, root, host, inner, events, submit } = textField(
            tag,
            "cf-change",
          );
          const edits = renderer.pendingEdits;
          const change = (target: typeof host, value: string) => {
            const detail = { value };
            target.dispatch(new CustomEvent("cf-change", { detail }));
          };
          renderer.apply([mount(2, 1)]);
          inner.value = "Milk";
          if (other) change(root.elements(tag)[1], "2");
          else submit(inner.value);
          edits.start(events[0]);
          inner.value = "Milk, eggs";
          host.dispatch(new Event("input"));
          edits.sent(events[0], "first");
          renderer.apply([setHole(1, 0, "")], events[0]);
          expect(inner.value).toBe("Milk, eggs");
          change(host, inner.value);
          edits.start(events[1]);
          edits.sent(events[1], "second");
          renderer.apply([setHole(1, 0, "Milk, eggs")], events[1]);
          edits.settle(() => false);
          expect(inner.value).toBe("Milk, eggs");
        });
      }

      it("shows later values after Enter cleared a buffered edit", () => {
        const { renderer, host, inner, events, submit } = textField(
          tag,
          "cf-change",
        );
        const edits = renderer.pendingEdits;
        const show = (value: string, gesture?: RenderEvent) =>
          expect(renderer.apply([setHole(1, 0, value)], gesture)).toEqual([]);
        inner.value = "Milk";
        host.dispatch(new Event("input"));
        submit(host.value);
        edits.start(events[0]);
        edits.sent(events[0], "enter");
        show("", events[0]);
        expect(inner.value).toBe("");
        show("waiting");
        edits.settle(() => false);
        expect(inner.value).toBe("waiting");
        show("elsewhere");
        expect(inner.value).toBe("elsewhere");
      });

      it("keeps a buffered edit when somebody else changes the value", () => {
        const { renderer, host, inner, events } = textField(tag, "cf-change");
        const edits = renderer.pendingEdits;
        inner.value = "mine";
        host.dispatch(new Event("input"));
        expect(renderer.apply([setHole(1, 0, "theirs")])).toEqual([]);
        expect(inner.value).toBe("mine");
        host.dispatch(
          new CustomEvent("cf-change", { detail: { value: "mine" } }),
        );
        edits.start(events[0]);
        edits.sent(events[0], "change");
        host.dispatch(new Event("focusout"));
        expect(inner.value).toBe("mine");
        expect(renderer.apply([setHole(1, 0, "mine")])).toEqual([]);
        edits.settle(() => false);
        expect(inner.value).toBe("mine");
        expect(renderer.apply([setHole(1, 0, "later")])).toEqual([]);
        expect(inner.value).toBe("later");
      });

      describe("when the server did not keep the text", () => {
        /** Reports `text` and gets the answer that it is not kept. */
        function lost(text: string, focused = true) {
          const f = textField(tag, "cf-input");
          const edits = f.renderer.pendingEdits;
          const document = { activeElement: focused ? f.host : null };
          Object.assign(f.host, { getRootNode: () => document });
          const type = (value: string, id = value) => {
            f.inner.value = value;
            f.host.dispatch(new CustomEvent("cf-input", { detail: { value } }));
            const gesture = f.events.at(-1)!;
            edits.start(gesture);
            edits.sent(gesture, id);
          };
          const show = (value: string) =>
            expect(f.renderer.apply([setHole(1, 0, value)])).toEqual([]);
          const answer = (value: string, shown: string) => {
            edits.notKept(value);
            show(shown);
            edits.settle((id) => id !== value);
          };
          type(text);
          return { ...f, document, type, show, answer };
        }

        it("only keeps text in the field where the person typed it", () => {
          const f = lost("mine");
          expect(f.renderer.apply([mount(2, 1)])).toEqual([]);
          const other = f.root.elements(tag)[1];
          const event = f.events.at(-1)!;
          expect(f.renderer.apply([setHole(2, 0, "mine")], event)).toEqual([]);
          f.document.activeElement = other;
          Object.assign(other, { getRootNode: () => f.document });
          f.renderer.pendingEdits.notKept("mine");
          expect(f.renderer.apply([setHole(2, 0, "theirs")])).toEqual([]);
          f.renderer.pendingEdits.settle(() => false);
          expect(other.value).toBe("theirs");
        });

        it("keeps it until the person leaves the field", () => {
          const f = lost("mine");
          f.answer("mine", "default");
          expect(f.inner.value).toBe("mine");
          f.show("theirs");
          expect(f.inner.value).toBe("mine");
          // The person uses another window, for example to paste the text.
          f.host.dispatch(new Event("focusout"));
          expect(f.inner.value).toBe("mine");
          f.document.activeElement = null;
          f.host.dispatch(new Event("focusout"));
          expect(f.inner.value).toBe("theirs");
          f.show("later");
          expect(f.inner.value).toBe("later");
        });

        it("keeps it until the server keeps a later text", () => {
          const f = lost("mine");
          f.answer("mine", "default");
          f.type("mine too");
          f.show("mine too");
          f.renderer.pendingEdits.settle(() => false);
          f.show("later");
          expect(f.inner.value).toBe("later");
        });

        it("keeps what the handler made of it", () => {
          const f = lost("mine");
          expect(f.renderer.apply([setHole(1, 0, "MINE")], f.events[0]))
            .toEqual([]);
          f.answer("mine", "default");
          expect(f.inner.value).toBe("MINE");
        });

        it("shows what a later gesture of the person makes of the field", () => {
          const f = lost("mine");
          f.answer("mine", "default");
          f.submit("mine");
          expect(f.renderer.apply([setHole(1, 0, "")], f.events.at(-1)))
            .toEqual([]);
          expect(f.inner.value).toBe("");
          f.show("later");
          expect(f.inner.value).toBe("later");
        });

        it("keeps it when the person submits the text", () => {
          const f = lost("mine");
          f.answer("mine", "default");
          f.submit("mine");
          f.renderer.pendingEdits.settle(() => false);
          expect(f.inner.value).toBe("mine");
        });

        it("shows later values if only an earlier edit of the same text was lost", () => {
          const f = lost("mine");
          f.type("mine too");
          f.type("mine", "again");
          f.answer("mine", "mine");
          f.renderer.pendingEdits.settle(() => false);
          f.show("later");
          expect(f.inner.value).toBe("later");
        });

        it("shows later values if the field lost the focus without an event", () => {
          const f = lost("mine");
          f.answer("mine", "default");
          f.document.activeElement = null;
          f.show("later");
          expect(f.inner.value).toBe("later");
        });

        it("shows the stored value if the person has left the field", () => {
          const f = lost("mine", false);
          f.answer("mine", "default");
          expect(f.inner.value).toBe("default");
        });

        it("keeps a field the person cleared empty until they leave it", () => {
          const f = lost("mine");
          f.type("", "clear");
          f.answer("mine", "stored");
          f.answer("clear", "stored");
          expect(f.inner.value).toBe("");
          f.document.activeElement = null;
          f.host.dispatch(new Event("focusout"));
          expect(f.inner.value).toBe("stored");
        });

        it("shows later values if a handler cleared the field", () => {
          const f = lost("mine");
          expect(f.renderer.apply([setHole(1, 0, "")], f.events[0]))
            .toEqual([]);
          expect(f.inner.value).toBe("");
          f.answer("mine", "default");
          expect(f.inner.value).toBe("default");
        });
      });

      it("keeps text that only a submit reports until the person leaves", () => {
        const f = textField(tag, undefined, ["value"]);
        const edits = f.renderer.pendingEdits;
        const show = (value: string, gesture?: RenderEvent) =>
          expect(f.renderer.apply([setHole(1, 0, value)], gesture)).toEqual([]);
        f.inner.value = "Lunch";
        f.host.dispatch(new Event("input"));
        show("theirs");
        expect(f.inner.value).toBe("Lunch");
        f.submit(f.host.value);
        edits.start(f.events[0]);
        edits.sent(f.events[0], "enter");
        show("", f.events[0]);
        edits.settle(() => false);
        expect(f.inner.value).toBe("");
        f.inner.value = "Dinner";
        f.host.dispatch(new Event("input"));
        show("elsewhere");
        expect(f.inner.value).toBe("Dinner");
        f.host.dispatch(new Event("focusout"));
        expect(f.inner.value).toBe("elsewhere");
      });

      it("shows the waiting value when a submit changed nothing", () => {
        const f = textField(tag, undefined, ["value"]);
        const edits = f.renderer.pendingEdits;
        f.inner.value = "mine";
        f.host.dispatch(new Event("input"));
        f.renderer.apply([setHole(1, 0, "theirs")]);
        f.submit("mine");
        edits.start(f.events[0]);
        edits.sent(f.events[0], "enter");
        expect(edits.open).toBe(true);
        expect(f.inner.value).toBe("mine");
        edits.settle(() => false);
        expect(f.inner.value).toBe("theirs");
      });

      it("reports a change after a submit of the same text", () => {
        const { renderer, host, inner, events, submit } = textField(
          tag,
          "cf-change",
        );
        renderer.apply([setHole(1, 0, "Bread")]);
        inner.value = "Bread";
        host.dispatch(new Event("input"));
        submit("Bread");
        host.dispatch(
          new CustomEvent("cf-change", { detail: { value: "Bread" } }),
        );
        expect(events.map((event) => event.eventType)).toEqual([
          "cf-submit",
          "cf-change",
        ]);
      });

      it("reports no text that the person did not edit", () => {
        const { renderer, host, inner, events } = textField(tag, "cf-change");
        const show = (value: string, gesture?: RenderEvent) =>
          expect(renderer.apply([setHole(1, 0, value)], gesture)).toEqual([]);
        const change = () =>
          host.dispatch(
            new CustomEvent("cf-change", { detail: { value: inner.value } }),
          );
        const type = (value: string) => {
          inner.value = value;
          host.dispatch(new Event("input"));
          change();
        };
        type("mine");
        show("mine", events[0]);
        // The browser reports the change once more when the person leaves.
        change();
        show("theirs");
        change();
        expect(events).toHaveLength(1);
        type("mine");
        // The core has yet to show the last text.
        type("theirs");
        expect(events.map((event) => event.payload?.value)).toEqual([
          "mine",
          "mine",
          "theirs",
        ]);
      });

      it("reports the shown text if the person entered it again", () => {
        const { renderer, host, inner, events } = textField(tag, "cf-change");
        const show = (value: string, gesture?: RenderEvent) =>
          expect(renderer.apply([setHole(1, 0, value)], gesture)).toEqual([]);
        const type = (...values: string[]) => {
          for (const value of values) {
            inner.value = value;
            host.dispatch(new Event("input"));
          }
          host.dispatch(
            new CustomEvent("cf-change", { detail: { value: inner.value } }),
          );
        };
        type("Bread");
        show("Bread", events[0]);
        // The handler of a button clears the field only on the server.
        type("", "Bread");
        expect(events.map((event) => event.payload?.value)).toEqual([
          "Bread",
          "Bread",
        ]);
      });

      it("shows later values after the person restored the text", () => {
        const { renderer, host, inner, events } = textField(tag, "cf-change");
        const show = (value: string, gesture?: RenderEvent) =>
          expect(renderer.apply([setHole(1, 0, value)], gesture)).toEqual([]);
        const type = (...values: string[]) => {
          for (const value of values) {
            inner.value = value;
            host.dispatch(new Event("input"));
          }
          host.dispatch(
            new CustomEvent("cf-change", { detail: { value: inner.value } }),
          );
        };
        type("Bread");
        show("Bread", events[0]);
        type("Breads", "Bread");
        for (const value of ["theirs", "theirs too"]) {
          show(value);
          expect(inner.value).toBe(value);
        }
      });

      it("keeps a buffered edit when another property changes", () => {
        const { renderer, host, inner, events } = textField(tag, "cf-change", [
          "value",
          "placeholder",
        ]);
        const edits = renderer.pendingEdits;
        inner.value = "Mil";
        host.dispatch(
          new CustomEvent("cf-change", { detail: { value: "Mil" } }),
        );
        edits.start(events[0]);
        edits.sent(events[0], "first");
        inner.value = "Milk";
        host.dispatch(new Event("input"));
        renderer.apply([setHole(1, 0, "Mil"), setHole(1, 1, "Saved")]);
        edits.settle(() => false);
        expect(inner.value).toBe("Milk");
      });

      it("sends composed text when the previous word's reply comes meanwhile", () => {
        const { renderer, host, inner, events } = textField(tag, "cf-input");
        const edits = renderer.pendingEdits;
        const type = (value: string) => {
          inner.value = value;
          host.dispatch(new CustomEvent("cf-input", { detail: { value } }));
          if (events.length) edits.start(events.at(-1)!);
        };
        type("한");
        host.dispatch(new Event("compositionstart", { bubbles: true }));
        type("한글");
        edits.sent(events[0], "first");
        renderer.apply([setHole(1, 0, "한")], events[0]);
        host.addEventListener("compositionend", () => type(inner.value));
        host.dispatch(new Event("compositionend", { bubbles: true }));
        expect(events.map(({ payload }) => payload?.value))
          .toEqual(["한", "한글"]);
        expect(inner.value).toBe("한글");
      });

      it("shows later values after a composed change was reported", () => {
        const { renderer, host, inner, events } = textField(tag, "cf-change");
        const edits = renderer.pendingEdits;
        inner.value = "日本";
        host.dispatch(
          new CustomEvent("cf-change", { detail: { value: "日本" } }),
        );
        edits.start(events[0]);
        edits.sent(events[0], "first");
        // The binding repeats the input event on the component itself.
        const repeated = new Event("input", { bubbles: true, composed: true });
        repeated.composedPath = () => [host as unknown as EventTarget];
        host.dispatch(repeated);
        renderer.apply([setHole(1, 0, "日本")]);
        edits.settle(() => false);
        renderer.apply([setHole(1, 0, "elsewhere")]);
        expect(inner.value).toBe("elsewhere");
      });

      it("sends composed text when an earlier answer comes meanwhile", () => {
        const { renderer, host, inner, events } = textField(tag, "cf-input");
        const edits = renderer.pendingEdits;
        const show = (value: string) =>
          expect(renderer.apply([setHole(1, 0, value)])).toEqual([]);
        const type = (value: string) => {
          inner.value = value;
          host.dispatch(new CustomEvent("cf-input", { detail: { value } }));
        };
        const compose = (type: string) =>
          host.dispatch(new Event(type, { bubbles: true }));
        type("日本");
        edits.start(events[0]);
        edits.sent(events[0], "first");
        compose("compositionstart");
        type("日本語");
        show("日本");
        edits.settle(() => false);
        // The binding reports the composed text from its own listener.
        const report = () => {
          type(inner.value);
          edits.start(events[1]);
        };
        host.addEventListener("compositionend", report);
        compose("compositionend");
        host.removeEventListener("compositionend", report);
        expect(events.map(({ payload }) => payload?.value))
          .toEqual(["日本", "日本語"]);
        expect(inner.value).toBe("日本語");
        edits.sent(events[1], "second");
        show("日本語");
        edits.settle(() => false);
        expect(inner.value).toBe("日本語");

        // A value also waits when no earlier edit is unanswered.
        compose("compositionstart");
        type("日本語版");
        show("");
        host.addEventListener("compositionend", () => {
          type(inner.value);
          edits.start(events[2]);
        });
        compose("compositionend");
        expect(events[2].payload?.value).toBe("日本語版");
        expect(inner.value).toBe("日本語版");
      });

      it("shows a waiting value after a composition that changed nothing", () => {
        const { renderer, host, inner, events } = textField(tag, "cf-input");
        inner.value = "日本";
        host.dispatch(new Event("compositionstart", { bubbles: true }));
        renderer.apply([setHole(1, 0, "theirs")]);
        expect(inner.value).toBe("日本");
        host.dispatch(new Event("compositionend", { bubbles: true }));
        expect(inner.value).toBe("theirs");
        expect(events).toEqual([]);
      });

      it("sends composed text when the reply to Enter comes meanwhile", () => {
        const { renderer, host, inner, events, submit } = textField(
          tag,
          "cf-input",
        );
        const edits = renderer.pendingEdits;
        inner.value = "Milk";
        submit(host.value);
        edits.start(events[0]);
        host.dispatch(new Event("compositionstart", { bubbles: true }));
        inner.value = "Milk日";
        edits.sent(events[0], "enter");
        renderer.apply([setHole(1, 0, "")], events[0]);
        host.addEventListener("compositionend", () => {
          const detail = { value: inner.value };
          host.dispatch(new CustomEvent("cf-input", { detail }));
          edits.start(events[1]);
        });
        host.dispatch(new Event("compositionend", { bubbles: true }));
        expect(events.map(({ payload }) => payload?.value))
          .toEqual(["Milk", "Milk日"]);
        expect(inner.value).toBe("Milk日");
      });

      it("does not wait for a gesture whose answer was applied", () => {
        const { renderer, host, inner, events, submit } = textField(
          tag,
          "cf-input",
        );
        const edits = renderer.pendingEdits;
        const type = (value: string) => {
          inner.value = value;
          host.dispatch(new CustomEvent("cf-input", { detail: { value } }));
          edits.start(events.at(-1)!);
        };
        submit(host.value);
        edits.start(events[0]);
        edits.sent(events[0], "enter");
        type("Milk");
        edits.sent(events[1], "typed");
        renderer.apply([setHole(1, 0, "")], events[0]);
        expect(inner.value).toBe("Milk");
        edits.settle(() => false);
        expect(inner.value).toBe("");
        expect(edits.open).toBe(false);
      });

      for (const timing of ["immediate", "debounce"]) {
        it(
          "submits and clears a controlled editor with " + timing + " timing",
          () => {
            const { renderer, host, inner, events, submit } = textField(
              tag,
              "cf-input",
            );
            inner.value = "draft";
            host.dispatch(
              new CustomEvent("cf-input", { detail: { value: inner.value } }),
            );
            if (timing === "immediate") {
              expect(renderer.apply([setHole(1, 0, "draft")])).toEqual([]);
            }
            submit(host.value);
            expect(events.map(({ eventType, payload }) => [eventType, payload]))
              .toEqual([
                ["cf-input", { detail: "draft", value: "draft" }],
                ["cf-submit", { detail: "draft", value: "draft" }],
              ]);
            expect(renderer.apply([setHole(1, 0, "")])).toEqual([]);
            expect([host.value, inner.value]).toEqual(["", ""]);
          },
        );
      }
    });
  }

  for (const tag of ["input", "textarea"]) {
    describe(tag, () => {
      it("keeps text typed after a button was pressed, and reports it", () => {
        const f = nativeField(tag, ["change"]);
        f.type("Bread");
        const first = f.change();
        f.leave();
        f.edits.sent(first, "first");
        f.show("Bread", first);
        f.type("But");
        // The server answers the edit and the button in one message.
        f.show("");
        f.edits.settle(() => false);
        expect(f.field.value).toBe("But");
        f.type("Butter");
        f.show("elsewhere");
        expect(f.field.value).toBe("Butter");
        const second = f.change();
        f.leave();
        expect(second.handles).toEqual({ value: "Butter" });
        expect(f.field.value).toBe("Butter");
        f.edits.sent(second, "second");
        f.show("Butter", second);
        f.show("");
        f.edits.settle(() => false);
        expect(f.field.value).toBe("");
      });

      it("shows a value at once when the person typed nothing new", () => {
        const f = nativeField(tag, ["change"]);
        f.show("first");
        expect(f.field.value).toBe("first");
        f.type("Bread");
        const gesture = f.change();
        f.edits.sent(gesture, "change");
        f.show("Bread", gesture);
        f.edits.settle(() => false);
        // The field still has the focus, for example after Enter.
        f.show("");
        expect(f.field.value).toBe("");
      });

      it("shows the waiting value when the person restores the text", () => {
        const f = nativeField(tag, ["change"]);
        f.show("mine");
        f.type("mine!");
        f.type("mine");
        f.show("theirs");
        expect(f.field.value).toBe("mine");
        // The browser reports no change.
        f.leave();
        expect(f.field.value).toBe("theirs");
        expect(f.events).toEqual([]);
      });

      it("keeps the text while the person uses another window", () => {
        const f = nativeField(tag, ["change"]);
        f.type("Butter");
        f.show("theirs");
        f.document.activeElement = f.field;
        f.leave();
        expect(f.field.value).toBe("Butter");
        f.document.activeElement = null;
        f.change();
        f.leave();
        expect(f.field.value).toBe("Butter");
      });

      it("keeps the text when a key that does not report it is answered", () => {
        const f = nativeField(tag, ["change"]);
        f.type("Butter");
        f.field.dispatch(new Event("keydown", { bubbles: true }));
        const [key] = f.events;
        f.edits.start(key);
        f.edits.sent(key, "key");
        f.show("", key);
        f.edits.settle(() => false);
        expect(f.field.value).toBe("Butter");
      });

      it("reports composed text once, and only if it changed", () => {
        const f = nativeField(tag, ["input"]);
        const compose = (value: string) => {
          f.field.dispatch(new Event("compositionstart", { bubbles: true }));
          f.type(value);
          f.show("theirs");
          expect(f.field.value).toBe(value);
          f.field.dispatch(new Event("compositionend", { bubbles: true }));
        };
        compose("");
        expect(f.events).toEqual([]);
        expect(f.field.value).toBe("theirs");
        compose("日本");
        expect(f.events.map((event) => event.handles)).toEqual([
          { value: "日本" },
        ]);
      });

      it("reports no change to a text that the person did not edit", () => {
        const f = nativeField(tag, ["input", "change"]);
        const change = () => {
          f.field.dispatch(new Event("change", { bubbles: true }));
          return f.events.map((event) => event.eventType);
        };
        f.type("mine");
        f.show("theirs");
        expect(change()).toEqual(["input"]);
        f.type("mine");
        expect(change()).toEqual(["input", "input", "change"]);
      });

      it("reports a change to a text that the core made of an edit", () => {
        for (const made of ["mine", "Mine"]) {
          const f = nativeField(tag, ["input", "change"]);
          f.type("mine");
          f.show(made, f.events[0]);
          f.change();
          expect(f.events.map((event) => event.handles.value)).toEqual([
            "mine",
            made,
          ]);
        }
      });

      it("shows later values after a canceled composition", () => {
        const f = nativeField(tag, ["input", "change"]);
        f.field.dispatch(new Event("compositionstart", { bubbles: true }));
        f.type("に");
        f.type("");
        f.field.dispatch(new Event("compositionend", { bubbles: true }));
        f.show("theirs");
        expect(f.field.value).toBe("theirs");
      });

      it("keeps later letters when an answer shows an earlier text", () => {
        const f = nativeField(tag, ["input", "change"]);
        const type = (value: string) => {
          f.type(value);
          const gesture = f.events.at(-1)!;
          f.edits.start(gesture);
          f.edits.sent(gesture, value);
          f.show(value, gesture);
        };
        type("M");
        type("Mi");
        f.show("M");
        f.edits.settle((id) => id === "Mi");
        expect(f.field.value).toBe("Mi");
        f.show("Mi");
        f.edits.settle(() => false);
        f.show("elsewhere");
        expect(f.field.value).toBe("elsewhere");
      });
    });
  }

  // A slider can go back to its start without a `change` or the focus.
  for (const [tag, type] of [["input", "range"], ["select", undefined]]) {
    it(`shows a value at once in a ${type ?? tag} control`, () => {
      const f = nativeField(tag!, ["change"], type);
      f.show("3");
      f.type("4");
      f.type("3");
      f.show("5");
      expect(f.field.value).toBe("5");
    });
  }

  it("keeps newer text of a native field until its letters are answered", () => {
    const events: RenderEvent[] = [];
    const { root, renderer } = fixture({
      onEvent: (event) => events.push(event),
    });
    renderer.registerTemplate(
      key(1),
      template(
        element("input", [], [["value", { kind: "Hole", hole: 0 }]], [
          ["input", binding("value")],
        ]),
        [{ kind: "ComponentProperty", property: "value" }],
      ),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [field] = root.elements("input");
    const edits = renderer.pendingEdits;
    const unanswered = new Set<string>();
    for (const text of ["a", "ab"]) {
      field.value = text;
      field.dispatch(new Event("input"));
      edits.start(events.at(-1)!);
      edits.sent(events.at(-1)!, text);
      unanswered.add(text);
    }
    const answer = (id: string, value: string) => {
      unanswered.delete(id);
      expect(renderer.apply([setHole(1, 0, value)])).toEqual([]);
      edits.settle((id) => unanswered.has(id));
    };
    answer("a", "a");
    expect(field.value).toBe("ab");
    answer("ab", "AB");
    expect(field.value).toBe("AB");
  });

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
          element("input", [], [], [["change", binding("checked")]]),
          element("input", [], [], [["input", binding("value")]]),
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
      const [checkbox, input] = form.elements("input");
      checkbox.setAttribute("type", "checkbox");
      checkbox.checked = index === 1;
      checkbox.dispatch(new Event("change"));
      input.value = index === 0 ? "one\ud800" : "two";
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
        subId: 1,
        bindingIndex: 1,
        eventType: "change",
        handles: { checked: false },
      },
      {
        instance: 2,
        subId: 1,
        bindingIndex: 2,
        eventType: "input",
        handles: { value: "one\ud800" },
      },
      {
        instance: 2,
        subId: 1,
        bindingIndex: 0,
        eventType: "submit",
        handles: {},
      },
      {
        instance: 3,
        subId: 1,
        bindingIndex: 1,
        eventType: "change",
        handles: { checked: true },
      },
      {
        instance: 3,
        subId: 1,
        bindingIndex: 2,
        eventType: "input",
        handles: { value: "two" },
      },
      {
        instance: 3,
        subId: 1,
        bindingIndex: 0,
        eventType: "submit",
        handles: {},
      },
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
      subId: 1,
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
    input.dispatch(new Event("compositionstart", { bubbles: true }));
    input.value = "編";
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
    // The browser sends no event for the text that the composition left.
    expect(events.splice(0).map((event) => [event.eventType, event.handles]))
      .toEqual([["input", { value: "編" }]]);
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
        subId: 1,
        bindingIndex: 2,
        eventType: "input",
        handles: { value: "編集" },
      },
      {
        instance: 1,
        subId: 1,
        bindingIndex: 3,
        eventType: "keydown",
        handles: { key: "Enter" },
      },
      {
        instance: 1,
        subId: 1,
        bindingIndex: 9,
        eventType: "cf-keydown",
        handles: { key: "Enter" },
      },
      {
        instance: 1,
        subId: 1,
        bindingIndex: 10,
        eventType: "cf-keypress",
        handles: { key: "Enter" },
      },
      {
        instance: 1,
        subId: 1,
        bindingIndex: 1,
        eventType: "cf-submit",
        handles: {},
      },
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
        element("input", [], [], [["input", binding("value", "type")]]),
      ),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [input] = root.elements("input");
    input.value = "stale";
    input.dispatch(new Event("input"));
    expect(events.length).toBe(1);
    expect(Object.entries(events[0].handles)).toEqual([
      ["value", undefined],
      ["type", "input"],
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
    const refused = {
      kind: "Refused",
      event: 42,
      reason: { class: "policy" },
    } as const;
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
