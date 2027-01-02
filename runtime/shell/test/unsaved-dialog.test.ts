import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { testDom } from "../../client/test/dom.ts";
import { showUnsaved, unsavedShown } from "../src/row/update-controller.ts";
import { installGlobals } from "./browser-globals.ts";

describe("showUnsaved()", () => {
  it("shows the text over the page until the person closes the dialog", () => {
    const { document, root: html } = testDom();
    const create = document.createElement.bind(document);
    const restore = installGlobals({
      document: Object.assign(document, {
        documentElement: html,
        // The test DOM finds elements by their tag only.
        querySelector: () =>
          html.elements("dialog").find((dialog) =>
            "unsaved" in dialog.dataset && dialog.attributes.has("open")
          ) ?? null,
        createElement: (tag: string) => {
          const element = create(tag);
          return tag !== "dialog" ? element : Object.assign(element, {
            showModal: () => element.setAttribute("open", ""),
            close(this: { onclose(): void }) {
              element.removeAttribute("open");
              this.onclose();
            },
          });
        },
      }),
    });
    try {
      const body = html.dom.createElement("body");
      html.append(body);
      const notice = create("div");
      notice.textContent = "Water the basil";
      expect(unsavedShown()).toBe(false);

      showUnsaved(notice as unknown as HTMLElement);
      // The page can replace its body without closing the dialog.
      body.replaceChildren();
      expect(unsavedShown()).toBe(true);
      expect(html.textContent).toContain("Water the basil");

      const button = html.querySelector("button") as unknown as {
        onclick(): void;
      };
      button.onclick();
      expect(unsavedShown()).toBe(false);
      expect(html.textContent).toBe("");
    } finally {
      restore();
    }
  });
});
