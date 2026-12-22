/** Styles native elements from the variables of the themes around them. */

import { registerComponents } from "../src/boot/components.ts";
import { Renderer } from "../src/render/mod.ts";
import { element, key, mount, setHole, template } from "../test/fixtures.ts";

registerComponents();
const styles = [
  "--accent:var(--cf-theme-color-primary);" +
  "background-color:var(--cf-theme-color-surface);" +
  "color:var(--cf-theme-color-text)",
  "border:1px solid var(--cf-theme-color-text);" +
  "border-radius:var(--cf-theme-border-radius-full);" +
  "font-family:var(--cf-theme-font-family)",
  "color:var(--accent)",
  "color:var(--cf-theme-color-primary)",
  "padding:8px;color:var(--cf-theme-colour-text)",
];
const ids = ["constant", "chained", "tinted", "typo", "hole"];
const paragraph = (name: string, value: number) =>
  element("p", [{ kind: "Text", value: name }], [
    ["id", { kind: "Constant", value: 10 + ids.indexOf(name) }],
    ["style", { kind: "Constant", value }],
  ]);
const renderer = new Renderer(document, document.body);
renderer.registerTemplate(
  key(1),
  template(
    element("cf-theme", [
      element("section", [
        paragraph("constant", 1),
        paragraph("chained", 2),
        element("p", [{ kind: "Text", value: "hole" }], [
          ["id", { kind: "Constant", value: 14 }],
          ["style", { kind: "Hole", hole: 0 }],
        ]),
        {
          kind: "Component",
          component: "cf-theme",
          properties: new Map([["theme", { kind: "Hole", hole: 1 }]]),
          events: new Map(),
          children: [paragraph("tinted", 3), element("cf-card")],
        },
        paragraph("typo", 4),
      ], [["style", { kind: "Constant", value: 0 }]]),
    ]),
    [{ kind: "Style" }, { kind: "ComponentProperty", property: "theme" }],
  ),
  new Map<number, unknown>([
    ...styles.map((style, index) => [index, style] as const),
    ...ids.map((id, index) => [10 + index, id] as const),
  ]),
);

/** Records the declarations refused by a batch for the test to read. */
function apply(...changes: Parameters<Renderer["apply"]>[0]) {
  document.body.dataset.refused = JSON.stringify(
    renderer.apply(changes).map((issue) =>
      issue.kind === "sink-violation" ? issue.declaration : issue
    ),
  );
}

/** Settles every theme on the page. */
async function settled() {
  for (const theme of document.querySelectorAll("cf-theme")) {
    if ("updateComplete" in theme) await theme.updateComplete;
  }
}

apply(
  mount(1, 1),
  setHole(1, 0, "background-color:var(--cf-theme-color-primary)"),
  setHole(1, 1, { accentColor: "#ff0000" }),
);
await settled();
document.addEventListener("unsafe-theme", async () => {
  const load = "url(" + location.origin + "/load)";
  apply(setHole(1, 1, {
    accentColor: load,
    colors: { surface: load, text: "#00ff00" },
  }));
  await settled();
  document.body.dataset.state = "unsafe";
});
document.body.dataset.state = "ready";
