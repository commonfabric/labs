/** Draws reviewed controls in Chrome with the renderer alone. */

import type { DomElement } from "../src/render/dom.ts";
import type { Attribute, TemplateNode } from "../src/render/ir.ts";
import {
  type Change,
  changedReview,
  isUnseenReview,
  Renderer,
  type RenderEvent,
} from "../src/render/mod.ts";
import { activation, type ReviewTarget } from "../src/render/renderer.ts";
import { registerComponents } from "../src/boot/components.ts";
import { didFromDigest } from "@commonfabric/identity/peer";
import { componentBindings, providePeople } from "../src/bindings/mod.ts";
import { binding, element, key, listNode, template } from "../test/fixtures.ts";

registerComponents();

const constants = new Map([
  [0, "Card"],
  [1, "Share"],
  [2, "margin: 0; padding: 20px; background-color: #ffffff; color: #000000"],
  [3, "Say hello"],
]);

const surface = [
  ["data-ui-pattern", { kind: "Constant", value: 0 }],
  ["data-ui-event-integrity", { kind: "Constant", value: 0 }],
  ["data-ui-action", { kind: "Constant", value: 1 }],
] as const;

const text = (hole: number): TemplateNode => ({ kind: "Hole", hole });

function reviewed(node: number, discloses: number[]) {
  return ["click", {
    ...binding(),
    target: {
      kind: "Reviewed" as const,
      handler: 1,
      node,
      templateHash: "review",
      discloses,
    },
  }] as const;
}

/** A component that asks for a review, as the compiler declares it. */
function component(
  name: string,
  type: string,
  node: number,
  children: TemplateNode[] = [],
): TemplateNode {
  return {
    kind: "Component",
    component: name,
    properties: new Map<string, Attribute>(surface),
    events: new Map([[type, reviewed(node, [0])[1]]]),
    children,
  };
}

const root = document.querySelector("main")!;
const pressed: string[] = [];
const refused: string[] = [];
const hidden: (string | undefined)[] = [];
let latest: ReviewTarget | undefined;
let edit: RenderEvent | undefined;
const renderer = new Renderer(document, root, {
  components: componentBindings,
  onReviewPress: (target) => {
    latest = target;
    return () => true;
  },
  onReview: (target) =>
    target.onFocus ? undefined : (event) => {
      if (!activation(event)?.()) return;
      pressed.push(
        [target.owningRow, ...Object.values(target.disclosed)].filter(Boolean)
          .join(" "),
      );
    },
  onEvent: (event) => {
    edit = event;
    renderer.pendingEdits.start(event);
    renderer.pendingEdits.sent(event, "edit");
  },
  onRefused: ({ reason }) => {
    if (isUnseenReview(reason)) {
      refused.push(reason.unseen);
      hidden.push(reason.value);
    } else refused.push(reason === changedReview ? "changed" : "unknown");
  },
});

// The amount is outside of the first button, and the name is in it. The label
// of the second button hides what it shows from a screen reader.
renderer.registerTemplate(
  key(1),
  template(
    element("section", [
      element("p", [text(0)]),
      element(
        "button",
        [
          element("span", [text(1)]),
          element("small", [text(2)]),
        ],
        [...surface],
        [reviewed(1, [0, 1])],
      ),
      element("button", [text(1)], [
        ...surface,
        ["aria-label", { kind: "Constant", value: 3 }],
      ], [reviewed(2, [1])]),
      listNode,
    ], [["style", { kind: "Constant", value: 2 }]]),
    [{ kind: "Text" }, { kind: "Text" }, { kind: "Text" }],
  ),
  constants,
);
renderer.registerTemplate(
  key(2),
  template(
    element("button", [text(0), element("small", [text(1)])], [...surface], [
      reviewed(1, [0]),
    ]),
    [{ kind: "Text" }, { kind: "Text" }],
  ),
  constants,
);
renderer.registerTemplate(
  key(3),
  template(
    element("article", [
      element("p", [text(0)]),
      component("cf-button", "click", 1, [text(0)]),
      component("cf-message-input", "cf-send", 2),
    ]),
    [{ kind: "Text" }],
  ),
  constants,
);
// The amount is shown twice.
renderer.registerTemplate(
  key(4),
  template(
    element("form", [
      element("h1", [text(0)]),
      element("h2", [text(0)]),
      element("button", [{ kind: "Text", value: "Pay" }], [
        ...surface,
        ["type", { kind: "Constant", value: 5 }],
      ], [reviewed(1, [0])]),
    ]),
    [{ kind: "Text" }],
  ),
  new Map([...constants, [5, "button"]]),
);

// The button confirms what a person enters into a field and a list of choices.
// The amount also stands in a second field.
renderer.registerTemplate(
  key(5),
  template(
    element("form", [
      element("input", [], [["value", { kind: "Hole", hole: 0 }]]),
      element(
        "select",
        ["Ana", "Ben"].map((name) =>
          element("option", [{ kind: "Text", value: name }])
        ),
        [["value", { kind: "Hole", hole: 1 }]],
      ),
      element("label", [
        element("input", [], [["value", { kind: "Hole", hole: 0 }]]),
      ]),
      element("button", [{ kind: "Text", value: "Pay" }], [
        ...surface,
        ["type", { kind: "Constant", value: 5 }],
      ], [reviewed(1, [0, 1])]),
    ]),
    [
      { kind: "ComponentProperty", property: "value" },
      { kind: "ComponentProperty", property: "value" },
    ],
  ),
  new Map([...constants, [5, "button"]]),
);

// A handler saves the amount when the person leaves the field.
renderer.registerTemplate(
  key(6),
  template(
    element("form", [
      element(
        "input",
        [],
        [["value", { kind: "Hole", hole: 0 }]],
        [["change", binding()]],
      ),
      element("button", [{ kind: "Text", value: "Pay" }], [
        ...surface,
        ["type", { kind: "Constant", value: 5 }],
      ], [reviewed(1, [0])]),
    ]),
    [{ kind: "ComponentProperty", property: "value" }],
  ),
  new Map([...constants, [5, "button"]]),
);

// A drawing shows the value as the size of a circle.
renderer.registerTemplate(
  key(7),
  template(
    element("form", [
      element("svg", [
        element("circle", [], [
          ["cx", { kind: "Constant", value: 6 }],
          ["cy", { kind: "Constant", value: 6 }],
          ["r", { kind: "Hole", hole: 0 }],
        ]),
      ], [["viewBox", { kind: "Constant", value: 7 }]]),
      element("button", [{ kind: "Text", value: "Pay" }], [
        ...surface,
        ["type", { kind: "Constant", value: 5 }],
      ], [reviewed(1, [0])]),
    ]),
    [{ kind: "Attribute" }],
  ),
  new Map([...constants, [5, "button"], [6, "50"], [7, "0 0 100 100"]]),
);

// Two fields that submit their text confirm the name beside them.
renderer.registerTemplate(
  key(8),
  template(
    element("article", [
      element("p", [text(0)]),
      component("cf-input", "cf-submit", 4),
      component("cf-textarea", "cf-submit", 5),
    ]),
    [{ kind: "Text" }],
  ),
  constants,
);

const access = ["accessAct", "accessSubject", "accessRole", "accessSpace"];
renderer.registerTemplate(
  key(9),
  template(
    element(
      "button",
      [
        { kind: "Text", value: "Mallory" },
        {
          kind: "Component",
          component: "cf-access",
          properties: new Map(
            access.map((name, hole) => [name, { kind: "Hole", hole }]),
          ),
          events: new Map(),
          children: [],
        },
      ],
      [...surface, ["aria-label", { kind: "Constant", value: 1 }]],
      [reviewed(1, [0, 1, 2, 3])],
    ),
    access.map((property) => ({ kind: "ComponentProperty", property })),
  ),
  constants,
);

// A stored Access chooses a case at run time. Each varying column carries
// its scalar or false, together with the case tag that the renderer unwraps.
const fields = [
  ["accessAct", ""],
  ["accessSpace", ""],
  ["accessSubject", "principal"],
  ["accessRole", "string"],
  ["accessLimit", "number"],
  ["accessUntil", "number"],
  ["accessMembers", "number"],
];
renderer.registerTemplate(
  key(10),
  template(
    element(
      "button",
      [{
        kind: "Component",
        component: "cf-access",
        properties: new Map<string, Attribute>(
          fields.map(([name, type], hole) => [name, {
            kind: "Hole",
            hole,
            shape: type
              ? {
                kind: "union",
                name: "",
                fields: [type, "boolean"].map((kind) => ({
                  kind,
                  name: "",
                  fields: [],
                })),
              }
              : undefined,
          }]),
        ),
        events: new Map(),
        children: [],
      }],
      [...surface],
      [reviewed(1, fields.map((_, hole) => hole))],
    ),
    fields.map(([property]) => ({ kind: "ComponentProperty", property })),
  ),
  constants,
);

let name = "Ben";
let refresh: (() => void) | undefined;
const api = {
  rename(next: string) {
    name = next;
    refresh?.();
  },
  /** The viewer's name for one person and one space. */
  people() {
    const did = (byte: number) => didFromDigest(new Uint8Array(32).fill(byte));
    providePeople(root, {
      subscribe(_, onChange) {
        refresh = onChange;
        return () => {
          refresh = undefined;
        };
      },
      resolve(references) {
        return Promise.resolve(
          references.map((ref) =>
            "principal" in ref && ref.principal === did(1)
              ? { state: "yours", name }
              : "principal" in ref && ref.principal === did(4)
              ? { state: "proved", principal: did(4), name: "Ana" }
              : "principal" in ref && ref.principal === did(5)
              ? { state: "proved", principal: did(1), name: "False name" }
              : { state: "unknown" }
          ),
        );
      },
      space(id) {
        return Promise.resolve(id === did(2) ? "Family" : undefined);
      },
    });
    return [did(1), did(2), did(3), did(4), did(5)];
  },
  /** Shows that a control waits for the server, at the palest moment. */
  async wait(selector: string) {
    const control = document.querySelector(selector)!;
    const gesture = {
      instance: 0,
      subId: 1,
      bindingIndex: 0,
      eventType: "click",
      handles: {},
    } as unknown as RenderEvent;
    const signs = renderer.pendingSigns;
    signs.capture(gesture, control as unknown as DomElement, { type: "click" });
    await new Promise<void>((resolve) =>
      signs.start(gesture, (show) => {
        queueMicrotask(() => {
          show();
          resolve();
        });
        return () => {};
      })
    );
    for (const pulse of control.getAnimations()) {
      pulse.pause();
      pulse.currentTime = 600;
    }
    return getComputedStyle(control).opacity;
  },

  pressed,
  refused,

  /** What each press could not confirm, or `undefined` for the control. */
  hidden,

  apply(changes: readonly Change[]) {
    const issues = renderer.apply(changes);
    if (issues.length) throw new Error(JSON.stringify(issues));
  },

  /** Applies the answer to the latest edit that a handler received. */
  answer(changes: readonly Change[]) {
    if (!edit) throw new Error("No handler received an edit");
    renderer.apply(changes, edit);
    renderer.pendingEdits.settle(() => false);
    edit = undefined;
  },

  /** Shows the core's values again, as after a refusal by the host. */
  showCurrent: () => latest?.showCurrent(),

  /** Lays an element over another, with the given style. */
  cover(target: Element, style: string, content = "") {
    const { left, top, width, height } = target.getBoundingClientRect();
    const cover = document.createElement("div");
    cover.id = "cover";
    cover.style.cssText =
      `position:absolute;left:${left}px;top:${top}px;width:${width}px;height:${height}px;${style}`;
    cover.textContent = content;
    document.body.append(cover);
  },
};

declare global {
  interface Document {
    /** The page as the test drives it. */
    pressApi: typeof api;
  }
}
document.pressApi = api;
document.body.dataset.ready = "true";
