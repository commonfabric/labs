import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  element,
  fixture,
  key,
  mount,
  setHole,
  template,
} from "../../test/fixtures.ts";

describe("template styles", () => {
  it("mounts numeric typography and solid backgrounds and rejects unsafe replacements", () => {
    const { renderer, root } = fixture();
    const initial =
      "font-size:3rem;font-weight:bold;font-variant-numeric:tabular-nums";
    const editor = "padding:0.5rem;background:#f5f5f5;white-space:pre-wrap";
    renderer.registerTemplate(
      key(1),
      template(
        element("div", [
          element("p", [], [["style", { kind: "Hole", hole: 0 }]]),
        ], [["style", { kind: "Constant", value: 0 }]]),
        [{ kind: "Style" }],
      ),
      new Map([[0, initial]]),
    );
    expect(renderer.apply([mount(1, 1), setHole(1, 0, editor)])).toEqual([]);
    expect(root.elements("div")[0].attributes.get("style")).toBe(initial);
    const paragraph = root.elements("div")[0].elements("p")[0];
    expect(paragraph.attributes.get("style")).toBe(editor);
    for (
      const value of [
        "background:url(/image)",
        "background:image-set('image' 1x)",
        "--paint:red;background:var(--paint)",
        "font-variant-numeric:tabular-nums;position:fixed",
      ]
    ) {
      expect(renderer.apply([setHole(1, 0, value)])).toEqual([
        {
          kind: "sink-violation",
          templateKey: key(1),
          changeIndex: 0,
          hole: 0,
        },
      ]);
      expect(paragraph.attributes.has("style")).toBe(false);
    }
  });
});
