// First, so that the document it installs is there when Lit loads.
import { mount } from "../../test-utils/dom.ts";

import { expect } from "@std/expect";

import { afterEach, describe, it } from "@commonfabric/test-support/test";

import { RowCFEmptyState } from "./row.ts";

customElements.define("test-row-empty-state", RowCFEmptyState);

describe("RowCFEmptyState", () => {
  afterEach(() => document.body.replaceChildren());

  it("shows its message and follows a change", async () => {
    const element = new RowCFEmptyState();
    element.message = "Nothing yet";
    await mount(element);
    const text = () => element.shadowRoot!.textContent.trim();
    expect(text()).toBe("Nothing yet");

    element.message = "Nothing left";
    await element.updateComplete;
    expect(text()).toBe("Nothing left");
  });

  it("offers a slot for an icon, for other content and for an action", async () => {
    const element = new RowCFEmptyState();
    await mount(element);
    const slots = [...element.shadowRoot!.querySelectorAll("slot")];
    expect(slots.map((slot) => slot.name)).toEqual(["icon", "", "action"]);
  });
});
