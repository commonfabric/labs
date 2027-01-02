import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  componentBindings,
  type EventArgument,
  type RenderEvent,
} from "../../src/mod.ts";
import type { TemplateNode } from "../../src/render/ir.ts";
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
    field,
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

/**
 * Mounts a field whose reviewed `submits` event names its own value. A handler
 * receives its edits too if it is `reported`.
 */
function ownText(reported: boolean, submits = "cf-submit") {
  let target: ReviewTarget | undefined;
  const { root, renderer } = fixture({
    components: componentBindings,
    onReview(next) {
      target = next;
      return undefined;
    },
  });
  renderer.registerTemplate(
    key(1),
    template(
      {
        kind: "Component",
        component: "cf-input",
        properties: new Map([
          ["value", { kind: "Hole", hole: 0 }],
          ["data-ui-pattern", { kind: "Constant", value: 0 }],
          ["data-ui-event-integrity", { kind: "Constant", value: 0 }],
          ["data-ui-action", { kind: "Constant", value: 1 }],
        ]),
        events: new Map([
          ...reported ? [["cf-input", binding()] as const] : [],
          [submits, {
            ...binding(),
            target: {
              kind: "Reviewed",
              handler: 1,
              node: 1,
              templateHash: "review",
              discloses: [0],
            },
          }],
        ]),
        children: [],
      },
      [{ kind: "ComponentProperty", property: "value" }],
    ),
    new Map([[0, "Letter"], [1, "Rename"]]),
  );
  expect(renderer.apply([mount(1, 1), setHole(1, 0, "Old title")])).toEqual([]);
  const [field] = root.elements("cf-input");
  const editor = { value: "" };
  Object.assign(field, { shadowRoot: { querySelector: () => editor } });
  const enter = (text: string) => {
    editor.value = text;
    const input = new Event("input");
    input.composedPath = () => [new EventTarget()];
    field.dispatch(input);
  };
  enter("New title");
  const press = () => {
    field.dispatch(new Event("focusin"));
    if (!target) throw new Error("The control has no target");
    return target;
  };
  return { target: press(), field, editor, enter, press, renderer };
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

    it("forgets the text of a field that is gone", () => {
      const { type, renderer, field } = draft("input", "input");
      type("Hello");
      expect(renderer.pendingEdits.entered(field)).toBe(true);
      renderer.apply([{ kind: "Unmount", instance: 1 }]);
      expect(renderer.pendingEdits.entered(field)).toBe(false);
    });

    it("is the text that a field shows without having reported it", () => {
      const { enter, press } = draft("input", "change");
      enter("Do not pay");
      expect(press().disclosed).toEqual({ 0: "Do not pay" });
    });
  });

  describe("of a field that submits its own text", () => {
    for (const submits of ["cf-submit", "cf-change"]) {
      it(`discloses the value that the text of \`${submits}\` replaces`, () => {
        const { target, editor } = ownText(false, submits);
        expect(target.disclosed).toEqual({ 0: "Old title" });
        expect(target.settled("0")).toBe(false);
        target.showCurrent();
        expect(editor.value).toBe("New title");
      });

      it(`shows another person's value at once before \`${submits}\``, () => {
        const { press, editor, renderer } = ownText(false, submits);
        expect(renderer.apply([setHole(1, 0, "Their title")])).toEqual([]);
        expect(editor.value).toBe("Their title");
        expect(press().disclosed).toEqual({ 0: "Their title" });
      });

      it(`discloses the text of \`${submits}\` if a handler receives the edits too`, () => {
        const { target } = ownText(true, submits);
        expect(target.disclosed).toEqual({ 0: "New title" });
      });
    }

    it("shows the result of another button at once before `cf-submit`", () => {
      const { press, field, editor, enter, renderer } = ownText(false);
      const button = {
        instance: 1,
        subId: 1,
        bindingIndex: 9,
        eventType: "click",
        handles: {},
      };
      renderer.pendingEdits.capture(button, field);
      enter("New title");
      renderer.apply([setHole(1, 0, "Suggested")], button);
      expect(editor.value).toBe("Suggested");
      expect(press().disclosed).toEqual({ 0: "Suggested" });
    });

    it("keeps letters typed after `cf-change` when its answer arrives", () => {
      const { field, editor, enter, renderer } = ownText(false, "cf-change");
      const edits = renderer.pendingEdits;
      const change = {
        instance: 1,
        subId: 1,
        bindingIndex: 0,
        eventType: "cf-change",
        handles: {},
      };
      edits.capture(change, field);
      edits.start(change);
      edits.sent(change, "change");
      enter("New titles");
      renderer.apply([setHole(1, 0, "New title")]);
      edits.settle(() => false);
      expect(editor.value).toBe("New titles");
    });
  });

  describe("beside a field without a handler", () => {
    it("cannot be confirmed until it shows the core's value", () => {
      const { show, enter, press, editor } = draft("input", "none");
      show("Pay 10");
      enter("Do not pay");
      const target = press();
      expect(target.disclosed).toEqual({ 0: "Do not pay" });
      expect(target.settled("0")).toBe(true);
      target.showCurrent();
      expect(editor.value).toBe("Pay 10");
      expect(press().disclosed).toEqual({ 0: "Pay 10" });
      expect(press().settled("0")).toBe(false);
    });
  });

  describe(".settled()", () => {
    for (const [tag, eventType] of fields) {
      it(`tells when the edits of a \`${tag}\` have their answers`, () => {
        const { type, show, answer, press } = draft(tag, eventType);
        expect(press().settled("0")).toBe(false);
        const { id } = type("Hello");
        expect(press().settled("0")).toBe(false);
        answer(id);
        expect(press().settled("0")).toBe(true);
        show("Hello, all");
        expect(press().settled("0")).toBe(false);
      });
    }

    it("is false while the field has yet to report its text", () => {
      const { enter, press } = draft("input", "change");
      enter("Hello");
      expect(press().settled("0")).toBe(false);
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

  describe(".path", () => {
    it("follows each row to the identifier that replaces its own", () => {
      const targets: ReviewTarget[] = [];
      const { root, renderer } = fixture({
        onReview(target) {
          targets.push(target);
          return undefined;
        },
      });
      const part: TemplateNode = {
        kind: "Application",
        sub_plan: 0,
        bindings: new Map(),
      };
      const constant = { kind: "Constant", value: 0 } as const;
      const button = element("button", [], [
        ["data-ui-pattern", constant],
        ["data-ui-event-integrity", constant],
        ["data-ui-action", constant],
      ], [["click", {
        ...binding(),
        target: {
          kind: "Reviewed",
          handler: 1,
          node: 1,
          templateHash: "review",
          discloses: [],
        },
      }]]);
      const nodes: TemplateNode[] = [
        listNode,
        part,
        { kind: "Fragment", children: [button, part] },
      ];
      for (const [index, node] of nodes.entries()) {
        const constants = new Map([[0, "Letter"]]);
        renderer.registerTemplate(key(index + 1), template(node), constants);
      }
      const list = { instance: 1, list: 0 };
      const slot = (instance: number, row: string) =>
        ({
          kind: "slot",
          instance,
          slot: 0,
          step: { template: instance, row, slot: 0 },
        }) as const;
      expect(renderer.apply([
        mount(1, 1),
        ...insert(list, 2, "draft"),
        mount(3, 3, slot(2, "draft")),
        mount(4, 3, slot(3, "inner")),
        ...insert(list, 5, "other"),
        mount(6, 3, slot(5, "other")),
      ])).toEqual([]);
      for (const button of root.elements("button")) {
        button.dispatch(new Event("focusin"));
      }
      const rows = () => targets.map(({ path }) => path.map(({ row }) => row));
      expect(rows()).toEqual([["draft"], ["draft", "inner"], ["other"]]);
      renderer.apply([{ kind: "Rekey", list, from: "draft", to: "stored" }]);
      expect(rows()).toEqual([["stored"], ["stored", "inner"], ["other"]]);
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
