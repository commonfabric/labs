import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  componentBindings,
  type EventArgument,
  type RenderEvent,
} from "../../src/mod.ts";
import type { ReviewTarget } from "../../src/render/renderer.ts";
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

/** Mounts a field and a reviewed button that discloses the field's value. */
function draft(tag: string, eventType: string, inList = false) {
  const events: RenderEvent[] = [];
  const targets: ReviewTarget[] = [];
  const { root, renderer } = fixture({
    components: componentBindings,
    onEvent: (event) => events.push(event),
    onReview(target) {
      targets.push(target);
      return undefined;
    },
  });
  const edit = {
    ...binding(),
    arguments: new Map<number, EventArgument>([
      [0, { kind: "Payload", name: "value" }],
    ]),
  };
  const value = new Map([["value", { kind: "Hole", hole: 0 } as const]]);
  const edits = new Map([[eventType, edit]]);
  const component = tag.startsWith("cf-");
  const letter = template(
    {
      kind: "Fragment",
      children: [
        component
          ? {
            kind: "Component",
            component: tag,
            properties: value,
            events: edits,
            children: [],
          }
          : element(tag, [], [...value], [...edits]),
        element("button", [], [
          ["data-ui-pattern", { kind: "Constant", value: 0 }],
          ["data-ui-event-integrity", { kind: "Constant", value: 0 }],
          ["data-ui-action", { kind: "Constant", value: 1 }],
        ], [["click", {
          ...binding(),
          target: {
            kind: "Reviewed",
            handler: 1,
            node: 1,
            templateHash: "review",
            discloses: [0],
          },
        }]]),
      ],
    },
    [{ kind: "ComponentProperty", property: "value" }],
  );
  const constants = new Map([[0, "Letter"], [1, "Send"]]);
  renderer.registerTemplate(
    key(1),
    inList ? template(listNode) : letter,
    constants,
  );
  renderer.registerTemplate(key(2), letter, constants);
  const instance = inList ? 2 : 1;
  expect(renderer.apply([
    mount(1, 1),
    ...inList ? insert({ instance: 1, list: 0 }, 2, "draft") : [],
    setHole(instance, 0, ""),
  ])).toEqual([]);
  const [field] = root.elements(tag);
  const pendingEdits = renderer.pendingEdits;
  const unanswered = new Set<string>();

  /** What a component shows, which its own value does not follow. */
  const editor = component ? { value: "" } : field;
  if (component) {
    Object.assign(field, { shadowRoot: { querySelector: () => editor } });
  }

  /** An event of the editor passes through the component that holds it. */
  const entered = () => {
    const event = new Event("input");
    if (component) event.composedPath = () => [new EventTarget()];
    field.dispatch(event);
  };

  return {
    renderer,
    editor,

    /** Changes what the field shows, without a report. */
    enter(text: string) {
      editor.value = text;
      entered();
    },

    /** Types into the field, and returns the gesture that reports it. */
    type(text: string) {
      editor.value = text;
      entered();
      if (eventType !== "input") {
        field.dispatch(
          component
            ? new CustomEvent(eventType, { detail: { value: text } })
            : new Event(eventType),
        );
      }
      const event = events.at(-1)!;
      const id = String(events.length);
      pendingEdits.start(event);
      pendingEdits.sent(event, id);
      unanswered.add(id);
      return { event, id };
    },

    /** Applies a value of the core, as its own result for `event` if given. */
    show(text: string, event?: RenderEvent) {
      expect(renderer.apply([setHole(instance, 0, text)], event)).toEqual([]);
    },

    /** Ends the wait for the answer to a gesture. */
    answer(id: string) {
      unanswered.delete(id);
      pendingEdits.settle((id) => unanswered.has(id));
    },

    /** Presses the button, and returns what it discloses. */
    press() {
      root.elements("button")[0].dispatch(new Event("focusin"));
      return targets.at(-1)!;
    },

    /** Repeats the native event, as a component does for composed text. */
    repeat() {
      const event = new Event("input");
      Object.defineProperty(event, "composedPath", { value: () => [field] });
      field.dispatch(event);
    },

    /** Starts a composition in the field. */
    compose: () =>
      field.dispatch(new Event("compositionstart", { bubbles: true })),
  };
}

const fields = [
  ["cf-textarea", "cf-input"],
  ["cf-input", "cf-change"],
  ["input", "input"],
  ["textarea", "change"],
  ["select", "change"],
] as const;

describe("ReviewTarget", () => {
  describe(".disclosed", () => {
    for (const [tag, eventType] of fields) {
      describe(`with a \`${tag}\` that reports \`${eventType}\``, () => {
        it("is the core's value while nobody has typed", () => {
          const { show, press, editor } = draft(tag, eventType);
          show("a\r\nb");
          // A control can change what it is given.
          editor.value = "a\nb";
          expect(press().disclosed).toEqual({ 0: "a\r\nb" });
        });

        it("is the text that a person has typed", () => {
          const { type, press } = draft(tag, eventType);
          type("Hello");
          expect(press().disclosed).toEqual({ 0: "Hello" });
        });

        it("is the text at the press when the person types more", () => {
          const { type, press } = draft(tag, eventType);
          type("Hello");
          const { disclosed } = press();
          type("Hello!");
          expect(disclosed).toEqual({ 0: "Hello" });
        });

        it("is the typed text while the answer to an earlier letter waits", () => {
          const { type, show, press } = draft(tag, eventType);
          type("H");
          type("Hi");
          show("H");
          expect(press().disclosed).toEqual({ 0: "Hi" });
        });

        it("is the shown text while another person's value waits", () => {
          const { type, show, answer, press, editor } = draft(tag, eventType);
          const { event, id } = type("Hello");
          show("HELLO", event);
          show("Goodbye");
          expect(press().disclosed).toEqual({ 0: editor.value });
          expect(editor.value).not.toBe("Goodbye");
          answer(id);
          expect(editor.value).toBe("Goodbye");
          expect(press().disclosed).toEqual({ 0: "Goodbye" });
        });

        it("is the core's value once that replaces the typed text", () => {
          const { type, show, press, editor } = draft(tag, eventType);
          show("a\r\nb", type("a").event);
          editor.value = "a\nb";
          expect(press().disclosed).toEqual({ 0: "a\r\nb" });
        });

        it("stays the typed text when the core does not take it", () => {
          const { type, answer, press } = draft(tag, eventType);
          answer(type("Hello").id);
          expect(press().disclosed).toEqual({ 0: "Hello" });
        });
      });
    }

    it("is the text that a field shows without having reported it", () => {
      const { enter, press } = draft("input", "change");
      enter("Do not pay");
      expect(press().disclosed).toEqual({ 0: "Do not pay" });
    });
  });

  describe(".owningRow", () => {
    it("follows the row to the key that replaces its own", () => {
      const { press, renderer } = draft("cf-textarea", "cf-input", true);
      const target = press();
      expect(target.owningRow).toBe("draft");
      renderer.apply([
        {
          kind: "Rekey",
          list: { instance: 1, list: 0 },
          from: "draft",
          to: "stored",
        },
      ]);
      expect(target.owningRow).toBe("stored");
    });
  });

  describe(".showCurrent()", () => {
    for (const [tag, eventType] of fields) {
      describe(`with a \`${tag}\` that reports \`${eventType}\``, () => {
        it("shows what the core made of the typed text", () => {
          const { type, show, answer, press, editor } = draft(tag, eventType);
          show("a\r\nb");
          answer(type("a\nb ").id);
          press().showCurrent();
          expect(editor.value).toBe("a\r\nb");
          editor.value = "a\nb";
          expect(press().disclosed).toEqual({ 0: "a\r\nb" });
        });

        it("keeps a text whose answer is outstanding", () => {
          const { type, press, editor } = draft(tag, eventType);
          type("Hello");
          press().showCurrent();
          expect(editor.value).toBe("Hello");
        });

        it("keeps a text whose event took no effect", () => {
          const { type, answer, press, editor, renderer } = draft(
            tag,
            eventType,
          );
          const { id } = type("Hello");
          renderer.pendingEdits.failed(id);
          answer(id);
          press().showCurrent();
          expect(editor.value).toBe("Hello");
        });

        it("keeps a text that a person composes", () => {
          const { type, answer, press, editor, compose } = draft(
            tag,
            eventType,
          );
          answer(type("Hello").id);
          const target = press();
          compose();
          target.showCurrent();
          expect(editor.value).toBe("Hello");
        });
      });
    }

    it("shows what the core made of a composed text", () => {
      const { type, show, answer, press, editor, repeat } = draft(
        "cf-textarea",
        "cf-input",
      );
      show("Hello");
      const { id } = type("Hello ");
      repeat();
      answer(id);
      press().showCurrent();
      expect(editor.value).toBe("Hello");
    });

    it("keeps a text that the field has not reported", () => {
      const { type, enter, answer, press, editor } = draft("input", "change");
      answer(type("Hello").id);
      enter("Hello!");
      press().showCurrent();
      expect(editor.value).toBe("Hello!");
    });
  });
});
