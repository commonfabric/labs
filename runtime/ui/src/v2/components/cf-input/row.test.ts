// Install the document before Lit loads.
import { mount } from "../../test-utils/dom.ts";
import { afterEach, describe, it } from "@commonfabric/test-support/test";
import { takeActivation } from "@commonfabric/ui-handles";
import { expect } from "@std/expect";
import { RowCFTextarea } from "../cf-textarea/row.ts";
import { RowCFInput } from "./row.ts";

customElements.define("cf-input", RowCFInput);
customElements.define("cf-textarea", RowCFTextarea);

describe("row text controls", () => {
  afterEach(() => document.body.replaceChildren());

  for (
    const [tag, control] of [
      ["input", RowCFInput],
      ["textarea", RowCFTextarea],
    ] as const
  ) {
    it(
      "submits the " + tag +
        " value without granting a scripted key any authority",
      async () => {
        const host = await mount(Object.assign(new control(), {
          name: "draft",
          value: "Garden",
        }));
        const field = host.shadowRoot!.querySelector(tag)!;
        const submitted: unknown[] = [];
        host.addEventListener("cf-submit", (event) => {
          if (event instanceof CustomEvent) {
            submitted.push([event.detail, takeActivation(event)]);
          }
        });
        function press(key: string, ctrlKey = false) {
          field.dispatchEvent(
            new KeyboardEvent("keydown", {
              key,
              ctrlKey,
              bubbles: true,
              composed: true,
              cancelable: true,
            }),
          );
        }
        press("a");
        if (tag === "textarea") press("Enter");
        expect(submitted).toEqual([]);
        press("Enter", tag === "textarea");
        expect(submitted).toEqual([[
          { value: "Garden", name: "draft" },
          false,
        ]]);
      },
    );
  }
});
