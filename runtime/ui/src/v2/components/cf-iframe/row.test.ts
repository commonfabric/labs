// Install the test document before Lit loads.
import { mount } from "../../test-utils/dom.ts";

import { expect } from "@std/expect";

import { afterEach, describe, it } from "@commonfabric/test-support/test";

import { RowCFIframe } from "./row.ts";

customElements.define("test-row-iframe", RowCFIframe);

describe("RowCFIframe", () => {
  afterEach(() => document.body.replaceChildren());

  it("mounts either permitted sandbox inside the shadow tree", async () => {
    const host = await mount(new RowCFIframe());
    for (
      const sandbox of ["allow-scripts", "allow-scripts allow-pointer-lock"]
    ) {
      const frame = document.createElement("iframe");
      frame.setAttribute("sandbox", sandbox);
      const detach = host.mountGuest(frame);
      await host.updateComplete;
      expect(frame.getRootNode()).toBe(host.shadowRoot);
      expect(host.children.length).toBe(0);
      expect(() => host.mountGuest(frame)).toThrow();
      detach();
      await host.updateComplete;
      expect(frame.isConnected).toBe(false);
    }
  });

  it("refuses missing, incomplete and expanded sandboxes", () => {
    const host = new RowCFIframe();
    const frame = document.createElement("iframe");
    expect(() => host.mountGuest(frame)).toThrow();
    for (
      const sandbox of [
        "",
        "allow-pointer-lock",
        "allow-scripts allow-same-origin",
        "allow-scripts allow-forms",
        "allow-scripts allow-popups",
        "allow-scripts allow-top-navigation",
        "allow-scripts allow-pointer-lock allow-modals",
        "allow-scripts unknown",
      ]
    ) {
      frame.setAttribute("sandbox", sandbox);
      expect(() => host.mountGuest(frame)).toThrow();
    }
  });

  it("styles the mounted iframe to fill its host without a browser border", () => {
    const css = RowCFIframe.styles
      .map((sheet) => sheet.cssText)
      .join("\n");
    expect(css).toMatch(/iframe\s*\{[^}]*width:\s*100%/);
    expect(css).toMatch(/iframe\s*\{[^}]*height:\s*100%/);
    expect(css).toMatch(/iframe\s*\{[^}]*border:\s*0/);
  });
});
