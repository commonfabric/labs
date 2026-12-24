import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  componentBindings,
  type EventArgument,
  type Prediction,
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

/** The core shows the effect of an edit before the server answers. */
const predicted: Prediction = { kind: "Predict", holes: new Set([0]) };

/** Only the server applies an edit. */
const confirmed: Prediction = { kind: "ConfirmedOnly" };

/** Mounts a field and a reviewed button that discloses the field's value. */
function draft(
  tag: string,
  eventType: string,
  prediction: Prediction,
  inList = false,
) {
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
    prediction,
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

  return {
    renderer,
    field,

    /** Types into the field, and returns the gesture that reports it. */
    type(text: string) {
      field.value = text;
      field.dispatch(
        component
          ? new CustomEvent(eventType, { detail: { value: text } })
          : new Event(eventType),
      );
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
  };
}

/** The disclosed text that a person had seen at the press, if it still holds. */
const seen = (target: ReviewTarget) => target.current()?.disclosed[0];

describe("ReviewTarget", () => {
  describe(".current()", () => {
    it("returns what the control showed while nothing changes", () => {
      const { show, press } = draft("cf-textarea", "cf-input", predicted);
      show("Hello");
      expect(seen(press())).toBe("Hello");
    });

    it("counts typed text as seen when the core shows it only later", () => {
      const f = draft("cf-textarea", "cf-input", predicted);
      const { event } = f.type("Hello");
      const target = f.press();
      f.show("Hello", event);
      expect(seen(target)).toBe("Hello");
    });

    it("returns nothing once the page shows a text typed after the press", () => {
      const f = draft("cf-textarea", "cf-input", predicted);
      f.show("Hello", f.type("Hello").event);
      const target = f.press();
      f.show("Hello!", f.type("Hello!").event);
      expect(target.current()).toBeUndefined();
    });

    it("shows what the core made of the typed text", () => {
      const f = draft("cf-textarea", "cf-input", predicted);
      const { event } = f.type("Hello");
      const target = f.press();
      f.type("Hello!");
      f.show("HELLO", event);
      expect(seen(target)).toBe("HELLO");
    });

    it("returns nothing once another person's value shows", () => {
      const { show, press } = draft("cf-textarea", "cf-input", predicted);
      show("Hello");
      const target = press();
      show("Goodbye");
      expect(target.current()).toBeUndefined();
    });

    it("returns nothing when the value changed and changed back", () => {
      const { show, press } = draft("cf-textarea", "cf-input", predicted);
      show("Hello");
      const target = press();
      show("Goodbye");
      show("Hello");
      expect(target.current()).toBeUndefined();
    });

    it("counts text as typed before the press if the press made the field report it", () => {
      const f = draft("input", "change", predicted);
      f.field.value = "Hello";
      f.field.dispatch(new Event("input"));
      const target = f.press();
      f.show("Hello", f.type("Hello").event);
      expect(seen(target)).toBe("Hello");
    });

    it("returns nothing for a text that a field reports without an earlier edit", () => {
      const f = draft("input", "change", predicted);
      const target = f.press();
      f.show("Hello", f.type("Hello").event);
      expect(target.current()).toBeUndefined();
    });

    it("follows the owning row to the key that replaces its own", () => {
      const f = draft("cf-textarea", "cf-input", predicted, true);
      const target = f.press();
      expect(target.owningRow).toBe("draft");
      f.renderer.apply([
        {
          kind: "Rekey",
          list: { instance: 1, list: 0 },
          from: "draft",
          to: "stored",
        },
      ]);
      expect(target.owningRow).toBe("stored");
      expect(target.current()?.owningRow).toBe("stored");
    });

    for (
      const [tag, eventType] of [
        ["cf-textarea", "cf-input"],
        ["input", "input"],
        ["select", "change"],
      ]
    ) {
      describe(`with a \`${tag}\` whose edits only the server applies`, () => {
        it("discloses the text that the field shows", () => {
          const f = draft(tag, eventType, confirmed);
          f.type("Hello");
          expect(f.press().disclosed).toEqual({ 0: "Hello" });
        });

        it("keeps the text of the press while the person types more", () => {
          const f = draft(tag, eventType, confirmed);
          f.type("Hello");
          const target = f.press();
          f.type("Hello!");
          expect(seen(target)).toBe("Hello");
        });

        it("keeps the text of the press when its own answer comes", () => {
          const f = draft(tag, eventType, confirmed);
          const { id } = f.type("Hello");
          const target = f.press();
          f.show("Hello");
          f.answer(id);
          expect(seen(target)).toBe("Hello");
        });

        it("returns nothing once another person's value replaces the text", () => {
          const f = draft(tag, eventType, confirmed);
          const { id } = f.type("Hello");
          const target = f.press();
          f.show("Goodbye");
          f.answer(id);
          expect(target.current()).toBeUndefined();
        });

        it("discloses the value that replaced the text", () => {
          const f = draft(tag, eventType, confirmed);
          const { id } = f.type("Hello");
          f.show("Goodbye");
          f.answer(id);
          expect(f.press().disclosed).toEqual({ 0: "Goodbye" });
        });

        it("discloses the core's value once every letter has its answer", () => {
          const f = draft(tag, eventType, confirmed);
          f.show("Hello");
          const { id } = f.type("Hello ");
          expect(f.press().disclosed).toEqual({ 0: "Hello " });
          f.answer(id);
          expect(f.press().disclosed).toEqual({ 0: "Hello" });
        });

        it("keeps the text of the press while an earlier letter's answer waits", () => {
          const f = draft(tag, eventType, confirmed);
          const { id } = f.type("H");
          f.type("Hi");
          const target = f.press();
          f.show("H");
          f.answer(id);
          expect(f.field.value).toBe("Hi");
          expect(seen(target)).toBe("Hi");
        });

        it("returns nothing for a change that follows a text typed after the press", () => {
          const f = draft(tag, eventType, confirmed);
          const target = f.press();
          f.type("Hello");
          f.show("Goodbye");
          expect(target.current()).toBeUndefined();
        });
      });
    }
  });
});
