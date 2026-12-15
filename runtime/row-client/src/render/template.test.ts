import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { element, fixture, key, mount, template } from "../../test/fixtures.ts";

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
