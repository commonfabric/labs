import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type { RendererOptions, TemplateNode } from "../mod.ts";
import {
  element,
  fixture,
  key,
  mount,
  setHole,
  template,
} from "../../test/fixtures.ts";

/** A space view whose attributes are bound to holes 0 upward. */
function spaceView(
  names: readonly string[] = ["address"],
  children: readonly TemplateNode[] = [],
): TemplateNode {
  return {
    kind: "Component",
    component: "cf-space-view",
    properties: new Map(names.map((name, hole) => [name, {
      kind: "Hole",
      hole,
    }])),
    children,
    events: new Map(),
  };
}

const property = (name: string) =>
  ({ kind: "ComponentProperty", property: name }) as const;

/** Records each call the renderer makes on behalf of a template. */
function recorder() {
  const calls: unknown[] = [];
  const onSpaceView: RendererOptions["onSpaceView"] = (element) => {
    calls.push(element.localName);
    return {
      write: (value) => calls.push(value),
      dispose: () => calls.push("disposed"),
    };
  };
  return { calls, onSpaceView };
}

describe("space views", () => {
  it("passes each address to the shell and releases the element on removal", () => {
    const { calls, onSpaceView } = recorder();
    const { root, renderer } = fixture({ onSpaceView });
    renderer.registerTemplate(
      key(1),
      template(element("section", [spaceView()]), [property("address")]),
    );
    expect(renderer.apply([
      mount(1, 1),
      setHole(1, 0, "cf://a.example/one"),
      setHole(1, 0, "cf://a.example/two"),
    ])).toEqual([]);
    expect(calls).toEqual([
      "cf-space-view",
      "cf://a.example/one",
      "cf://a.example/two",
    ]);
    const [host] = root.elements("section")[0].elements("cf-space-view");
    expect(host.attributes.size).toBe(0);
    renderer.apply([{ kind: "Unmount", instance: 1 }]);
    expect(calls.at(-1)).toBe("disposed");
  });

  it("reports an address the shell throws on and applies the next command", () => {
    const { root, renderer } = fixture({
      onSpaceView: () => ({
        write() {
          throw new Error("unavailable");
        },
      }),
    });
    renderer.registerTemplate(
      key(1),
      template(element("section", [spaceView()]), [property("address")]),
    );
    const issues = renderer.apply([
      mount(1, 1),
      setHole(1, 0, "cf://a.example/one"),
      { kind: "Unmount", instance: 1 },
    ]);
    expect(issues.map(({ kind }) => kind)).toEqual(["sink-violation"]);
    expect(root.elements("section")).toEqual([]);
  });

  it("accepts an address without a shell and keeps it off the element", () => {
    const { root, renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(spaceView(), [property("address")]),
    );
    expect(renderer.apply([mount(1, 1), setHole(1, 0, "cf://a.example/one")]))
      .toEqual([]);
    const [host] = root.elements("cf-space-view");
    expect(host.attributes.size).toBe(0);
    expect(Reflect.get(host, "address")).toBeUndefined();
  });

  it("ignores an element that only carries a class name and a label", () => {
    const { calls, onSpaceView } = recorder();
    const { renderer } = fixture({ onSpaceView });
    renderer.registerTemplate(
      key(1),
      template(
        element("div", [], [
          ["class", { kind: "Constant", value: 0 }],
          ["aria-label", { kind: "Constant", value: 1 }],
        ]),
      ),
      new Map([[0, "cf-inline-space"], [1, "cf://a.example/one"]]),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    expect(calls).toEqual([]);
  });

  for (
    const [name, node] of [
      ["an HTML element of that name", element("cf-space-view")],
      ["children", spaceView(["address"], [{ kind: "Text", value: "x" }])],
      ["a second attribute", spaceView(["address", "style"])],
      ["no address", spaceView([])],
    ] as const
  ) {
    it(`refuses a template with ${name}`, () => {
      const { calls, onSpaceView } = recorder();
      const { renderer } = fixture({ onSpaceView });
      renderer.registerTemplate(
        key(1),
        template(node, [property("address"), { kind: "Style" }]),
      );
      expect(renderer.apply([mount(1, 1)])[0].kind).toBe("invalid-template");
      expect(calls).toEqual([]);
    });
  }
});
