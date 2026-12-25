// First, so that the document it installs is there when Lit loads.
import "../../test-utils/dom.ts";

import { expect } from "@std/expect";
import { render } from "lit";

import { describe, it } from "@commonfabric/test-support/test";

import { markdownTemplate } from "./render.ts";

/** The document that the renderer makes of some Markdown. */
function rendered(markdown: string): HTMLElement {
  const host = document.createElement("div");
  render(markdownTemplate(markdown, { checkboxToggled: () => {} }), host);
  return host;
}

describe("the Markdown renderer", () => {
  for (
    const [markdown, shown] of [
      ["a &amp; b &#60;i&#62;", "a & b <i>"],
      // Markdown knows only references that end in a semicolon.
      ["?a=1&copy=2", "?a=1&copy=2"],
      ["&nosuch;", "&nosuch;"],
    ]
  ) {
    it(`shows ${markdown} as ${shown}`, () => {
      expect(rendered(markdown).querySelector("p")?.textContent).toBe(shown);
      expect(rendered(markdown).querySelector("i")).toBeNull();
    });
  }

  it("resolves references and escapes in the label of an image", () => {
    const page = rendered(
      '![5\\*6 \\[a\\] C:\\dir &amp;](https://example.test/i "b &amp; c")',
    );
    const image = page.querySelector("img");
    expect(image?.getAttribute("alt")).toBe("5*6 [a] C:\\dir &");
    expect(image?.getAttribute("title")).toBe("b & c");
  });

  it("keeps the marks in the text of a link", () => {
    const link = rendered("[a **b** &amp; c](https://example.test/)")
      .querySelector("a");
    expect(link?.textContent).toBe("a b & c");
    expect(link?.querySelector("strong")?.textContent).toBe("b");
  });

  for (
    const [address, target] of [
      ["https://example.test/", "_blank"],
      ["//example.test/", "_blank"],
      ["mailto:a@example.test", "_blank"],
      ["#part", null],
      ["/part", null],
    ] as const
  ) {
    it(`opens ${address} ${target ? "in a new tab" : "in the page"}`, () => {
      const link = rendered(`[Text](${address} "another.test")`)
        .querySelector("a");
      expect(link?.getAttribute("href")).toBe(address);
      expect(link?.getAttribute("rel")).toBe("noopener noreferrer");
      expect(link?.getAttribute("target")).toBe(target);
      expect(link?.hasAttribute("title")).toBe(false);
    });
  }

  it("opens links in a new tab inside headings, lists and quotes", () => {
    const link = "[a](https://example.test/)";
    const page = rendered(`# ${link}\n\n- *${link}*\n\n> ~~${link}~~`);
    const links = page.querySelectorAll(
      'h1 > a[target="_blank"], li a[target="_blank"], blockquote a[target="_blank"]',
    );
    expect(links.length).toBe(3);
  });
});
