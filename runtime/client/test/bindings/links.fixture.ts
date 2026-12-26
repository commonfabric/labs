/** Draws the same instance as an ordinary link and as a cell link in Chrome. */

import { componentBindings } from "../../src/bindings/mod.ts";
import { Renderer } from "../../src/render/mod.ts";
import { element, key, mount, setHole, template } from "../fixtures.ts";

const root = document.createElement("main");
const opened = document.createElement("output");
document.body.append(root, opened);
const renderer = new Renderer(document, root, {
  components: componentBindings,
  onOpenAddress(address, newTab) {
    opened.textContent += JSON.stringify([address, newTab]) + "\n";
  },
});
renderer.registerTemplate(
  key(1),
  template(
    element("div", [
      element("a", [{ kind: "Hole", hole: 1 }], [
        ["href", { kind: "Hole", hole: 0 }],
      ]),
      {
        kind: "Component",
        component: "cf-cell-link",
        properties: new Map([["$cell", { kind: "Hole", hole: 2 }]]),
        children: [],
        events: new Map(),
      },
    ]),
    [
      { kind: "InsideLink" },
      { kind: "Text" },
      { kind: "ComponentProperty", property: "$cell" },
    ],
  ),
);
const address = new URL(location.href).searchParams.get("target");
const issues = renderer.apply([
  mount(1, 1),
  setHole(1, 0, address),
  setHole(1, 1, "Ordinary"),
  setHole(1, 2, { address, name: "Cell" }),
]);
if (issues.length) throw new Error(JSON.stringify(issues));
