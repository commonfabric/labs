/** Exercises static and live transitions on a button and its children. */

import { adoptFirst, firstScreen } from "../src/boot/mod.ts";
import { encodeMessage, FrameWriter } from "../src/protocol/mod.ts";
import { Renderer } from "../src/render/mod.ts";
import { element, key, mount, setHole, template } from "../test/fixtures.ts";

/** Starts with an empty screen so live mounts use the adopted document. */
async function start() {
  const empty = new Uint8Array();
  const subscription = { subId: 1, requestId: 1 };
  const request = encodeMessage({
    ...subscription,
    kind: "subscribe",
    space: "01",
    instance: "02",
    view: 0,
    parameters: empty,
    window: { cursor: empty, count: 1 },
    heldPlanHashes: [],
    includeChanges: true,
  });
  const identifiers = new FrameWriter("payload");
  identifiers.identifier("01");
  const changes = new FrameWriter("payload");
  changes.u32(0); // No templates.
  changes.u32(0); // No changes.
  const first = encodeMessage({
    ...subscription,
    kind: "first",
    seq: 1n,
    positions: { space: 0n, user: 0n },
    plans: empty,
    identifiers: identifiers.finish(),
    labels: empty,
    rows: empty,
    supportRows: empty,
    changes: changes.finish(),
  });
  const generation = "motion";
  const screen = await firstScreen(document, generation, request, first);
  const html = new DOMParser().parseFromString(screen.html, "text/html");
  document.body.replaceChildren(...html.body.childNodes);
  const root = document.querySelector("main")!;
  const host = await adoptFirst(root, { ...screen, generation });
  return new Renderer(host.document, root);
}

const renderer = await start();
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
