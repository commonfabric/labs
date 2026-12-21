/** Exercises static and live template transitions on one control and its children. */

import { Renderer } from "../src/render/mod.ts";
import { element, key, mount, setHole, template } from "../test/fixtures.ts";

const renderer = new Renderer(document, document.body);
renderer.registerTemplate(
  key(2),
  template(
    element("button", [
      element("span", [], [["style", { kind: "Hole", hole: 2 }]]),
      element("strong", [], [["transition", { kind: "Hole", hole: 3 }]]),
    ], [
      ["style", { kind: "Constant", value: 0 }],
      ["left", { kind: "Hole", hole: 0 }],
      ["opacity", { kind: "Hole", hole: 1 }],
    ]),
    [{ kind: "Style" }, { kind: "Style" }, { kind: "Style" }, {
      kind: "Style",
    }],
  ),
  new Map([[
    0,
    "position:relative;left:0px;opacity:1;transition:left 2s linear 1s, opacity .85s linear",
  ]]),
);
renderer.apply([
  mount(2, 2),
  setHole(2, 2, "transition:top 1s"),
  setHole(2, 3, "width 1s"),
]);
document.addEventListener("change-motion", () => {
  renderer.apply([
    setHole(2, 0, "80px"),
    setHole(2, 1, "0.5"),
    setHole(2, 2, "transition:height 2s, color 1s linear .3s"),
    setHole(2, 3, "left 2s"),
  ]);
});
document.addEventListener("replace-motion", () => {
  renderer.apply([
    mount(3, 2),
    setHole(2, 2, "transition:all 2s"),
    setHole(2, 3, undefined),
  ]);
});
document.addEventListener("dispose-motion", () => renderer.dispose());
