/** Shows pairs of fields that report what a person types, each in its way. */

import { registerComponents } from "../../src/boot/components.ts";
import { componentBindings, Renderer } from "../../src/mod.ts";
import {
  binding,
  element,
  key,
  mount,
  setHole,
  template,
} from "../fixtures.ts";

registerComponents();

/** The texts that each field has sent, by the number of its value. */
export const sent: Record<number, unknown[]> = {};

const kinds = [
  ["input", "input"],
  ["input", "change"],
  ["cf-input", "cf-input"],
  ["cf-input", "cf-change"],
  ["cf-textarea", "cf-input"],
  ["cf-textarea", "cf-change"],
] as const;

const renderer = new Renderer(document, document.body, {
  components: componentBindings,
  onEvent: (event) => {
    (sent[event.bindingIndex] ??= []).push(event.handles.value);
  },
});
const fields = kinds.flatMap((kind) => [kind, kind]);
renderer.registerTemplate(
  key(1),
  template(
    element(
      "main",
      fields.map(([tag, type], hole) =>
        tag === "input"
          ? element(tag, [], [["value", { kind: "Hole", hole }]], [
            [type, binding("value")],
          ])
          : {
            kind: "Component",
            component: tag,
            properties: new Map([["value", { kind: "Hole", hole }]]),
            children: [],
            events: new Map([[type, binding("value")]]),
          }
      ),
    ),
    fields.map(() => ({ kind: "ComponentProperty", property: "value" })),
  ),
);
renderer.apply([
  mount(1, 1),
  ...fields.map((_, hole) => setHole(1, hole, "")),
]);

/** Shows the text that the core has for a field. */
export const show = (field: number, text: string) =>
  renderer.apply([setHole(1, field, text)]);
