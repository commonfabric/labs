// First, so that the document it installs is there when Lit loads.
import "./v2/test-utils/dom.ts";

import { expect } from "@std/expect";

import * as ui from "./index.ts";
import { describe, it } from "@commonfabric/test-support/test";

describe("row component entry point", () => {
  it("registers the shell controls on demand and keeps existing definitions", () => {
    class HostButton extends HTMLElement {}
    customElements.define("cf-button", HostButton);
    expect(customElements.get("cf-input")).toBeUndefined();
    ui.registerRowComponents();
    expect(customElements.get("cf-button")).toBe(HostButton);
    expect(customElements.get("cf-input")).toBeDefined();
    expect(customElements.get("cf-iframe")).toBeDefined();
    expect(customElements.get("cf-cfc-render-boundary")).toBeUndefined();
  });
});
