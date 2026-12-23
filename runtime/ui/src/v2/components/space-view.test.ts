// First, so that the document it installs is there when Lit loads.
import { mount } from "../test-utils/dom.ts";

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { CFSpaceView } from "./space-view.ts";

describe("CFSpaceView", () => {
  it("draws what the shell puts in it, and nothing of its own", async () => {
    customElements.define("cf-space-view-under-test", CFSpaceView);
    const element = await mount(new CFSpaceView());
    try {
      const { children, textContent } = element.shadowRoot!;
      expect(Array.from(children, ({ localName }) => localName))
        .toEqual(["slot"]);
      expect(textContent?.trim()).toBe("");
    } finally {
      element.remove();
    }
  });
});
