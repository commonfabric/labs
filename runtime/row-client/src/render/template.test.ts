import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { element, fixture, key, mount, template } from "../../test/fixtures.ts";

describe("template action names", () => {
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
