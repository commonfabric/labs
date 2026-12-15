import { didFromDigest } from "@commonfabric/identity/peer";
import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { componentBindings, type RenderEvent } from "../mod.ts";
import {
  binding,
  element,
  fixture,
  key,
  mount,
  template,
} from "../../test/fixtures.ts";

describe("template properties", () => {
  for (
    const [tag, name] of [
      ["cf-button", "variant"],
      ["cf-checkbox", "checked"],
      ["cf-input", "placeholder"],
      ["cf-select", "items"],
      ["cf-tabs", "$value"],
      ["cf-textarea", "rows"],
      ["cf-copy-button", "text"],
      ["cf-code-editor", "highlights"],
      ["cf-badge", "color"],
      ["cf-message-input", "buttonText"],
      ["cf-image-input", "maxImages"],
      ["cf-vstack", "gap"],
    ]
  ) {
    it(`accepts the declared ${name} property on ${tag}`, () => {
      const { renderer, root } = fixture();
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Component",
          component: tag,
          children: [],
          events: new Map(),
          properties: new Map([[name, { kind: "Constant", value: 0 }]]),
        }),
        new Map([[0, "example"]]),
      );
      expect(renderer.apply([mount(1, 1)])).toEqual([]);
      expect(
        Reflect.get(root.elements(tag)[0], name === "$value" ? "value" : name),
      ).toBe("example");
    });
  }

  for (const tag of ["button", "cf-button", "cf-submit-input"]) {
    it(`mounts the action as a DOM attribute on ${tag}`, () => {
      const { renderer, root } = fixture();
      const action = { kind: "Constant", value: 0 } as const;
      renderer.registerTemplate(
        key(1),
        template(
          tag === "button" ? element(tag, [], [["data-ui-action", action]]) : {
            kind: "Component",
            component: tag,
            properties: new Map([["data-ui-action", action]]),
            children: [],
            events: new Map(),
          },
        ),
        new Map([[0, "CreateProfile"]]),
      );
      expect(renderer.apply([mount(1, 1)])).toEqual([]);
      expect(root.elements(tag)[0].getAttribute("data-ui-action")).toBe(
        "CreateProfile",
      );
    });
  }
});

describe("T-CLIENT-25", () => {
  it("passes only canonical principal input to the event binding", () => {
    const events: RenderEvent[] = [];
    const { root, renderer } = fixture({
      components: componentBindings,
      onEvent: (e) => events.push(e),
    });
    renderer.registerTemplate(
      key(1),
      template({
        kind: "Component",
        component: "cf-principal-input",
        children: [],
        properties: new Map(),
        events: new Map([["cf-change", {
          ...binding(),
          arguments: new Map([[0, { kind: "Payload", name: "value" }]]),
        }]]),
      }),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [input] = root.elements("cf-principal-input");
    const did = didFromDigest(new Uint8Array(32));
    for (const value of ["", "not a DID", did + " ", did]) {
      input.dispatch(new CustomEvent("cf-change", { detail: { value } }));
    }
    expect(events.map((e) => e.payload)).toEqual([{ value: did }]);
  });
});
