/** Mounts a decoded style hole in Chrome independently of JSX lowering. */

import { registerComponents } from "../src/boot/components.ts";
import { Renderer } from "../src/render/mod.ts";
import { element, key, mount, setHole, template } from "../test/fixtures.ts";

registerComponents();
const renderer = new Renderer(document, document.body);
renderer.registerTemplate(
  key(1),
  template(
    element("cf-theme", [
      element("cf-screen", [
        element("cf-card", [
          element("cf-badge", [{ kind: "Text", value: "Scale" }], [["slot", {
            kind: "Constant",
            value: 0,
          }]]),
          element("cf-profile-badge", [element("cf-avatar")]),
          element("div", [], [["style", { kind: "Hole", hole: 0 }]]),
          element("svg", [
            element("path", [], [["d", { kind: "Constant", value: 1 }]]),
          ]),
        ]),
      ]),
    ]),
    [{ kind: "Style" }],
  ),
  new Map([[0, "header"], [1, "M0 1L2 3Z"]]),
);
const issues = renderer.apply([mount(1, 1), setHole(1, 0, "width: 15%")]);
if (issues.length) throw new Error(JSON.stringify(issues));
document.addEventListener("resize-meter", () => {
  const issues = renderer.apply([
    setHole(1, 0, "width: 65%; background-color: #22c55e"),
  ]);
  if (issues.length) throw new Error(JSON.stringify(issues));
});
