/** Exercises the two component entry points in one custom element registry. */

import {
  assertEquals,
  assertInstanceOf,
  assertStrictEquals,
} from "@std/assert";
import { test } from "@commonfabric/test-support/test";

import {
  createMockCellHandle,
  pushUpdate,
} from "./test-utils/mock-cell-handle.ts";
import { RowCFAvatar } from "./components/cf-avatar/row.ts";
import { CFBadge } from "./components/cf-badge/cf-badge.ts";
import { CFCard } from "./components/cf-card/cf-card.ts";
import { CFCheckbox } from "./components/cf-checkbox/cf-checkbox.ts";
import { RowCFCheckbox } from "./components/cf-checkbox/row.ts";
import { RowCFMarkdown } from "./components/cf-markdown/row.ts";
import { CFScreen } from "./components/cf-screen/cf-screen.ts";
import { RowCFThemeProvider } from "./components/cf-theme/row.ts";
import { registerRowComponents } from "./row-components.ts";

/** Exposes the binding factory chosen by a direct cell component import. */
class DirectCheckbox extends CFCheckbox {
  get factory() {
    return this.createField;
  }
}

/** Exposes the factory used when a row host constructs a checkbox. */
class RowCheckbox extends RowCFCheckbox {
  get factory() {
    return this.createField;
  }
}

test("registering row controls preserves direct cell components and their binding factories", async () => {
  customElements.define("test-cell-checkbox", DirectCheckbox);
  customElements.define("test-row-checkbox", RowCheckbox);
  const direct = new DirectCheckbox();
  const factory = direct.factory;
  const cell = createMockCellHandle(false);
  direct.checked = cell;
  document.body.append(direct);
  try {
    await direct.updateComplete;
    assertEquals(direct.getAttribute("aria-checked"), "false");
    registerRowComponents();
    registerRowComponents();
    pushUpdate(cell, true);
    await direct.updateComplete;
    assertEquals(direct.getAttribute("aria-checked"), "true");
  } finally {
    direct.remove();
  }
  assertStrictEquals(new DirectCheckbox().factory, factory);
  assertEquals(new RowCheckbox().factory === factory, false);

  for (
    const [name, type] of Object.entries({
      "cf-avatar": RowCFAvatar,
      "cf-theme": RowCFThemeProvider,
      "cf-screen": CFScreen,
      "cf-card": CFCard,
      "cf-badge": CFBadge,
      "cf-checkbox": RowCFCheckbox,
      "cf-markdown": RowCFMarkdown,
    })
  ) {
    assertStrictEquals(customElements.get(name), type);
  }
});

test("the row Markdown component renders once and restricts links and images", async () => {
  registerRowComponents();
  const host = document.createElement("cf-markdown");
  assertInstanceOf(host, RowCFMarkdown);
  host.setAttribute(
    "content",
    "# Title\n\n**Bold** [web](https://example.test) [bad](javascript:alert) [local](/path) ![image](https://example.test/img) <script>unsafe</script>",
  );
  document.body.append(host);
  try {
    await host.updateComplete;
    assertEquals(host.childElementCount, 0);
    const shadow = host.shadowRoot!;
    assertEquals(shadow.querySelector("h1")?.textContent, "Title");
    assertEquals(shadow.querySelector("strong")?.textContent, "Bold");
    assertEquals(shadow.querySelectorAll("script,img").length, 0);
    assertEquals(
      Array.from(shadow.querySelectorAll("a"), (a) => a.getAttribute("href")),
      ["https://example.test"],
    );
    host.setAttribute("content", "## New");
    await host.updateComplete;
    assertEquals(shadow.querySelector("h2")?.textContent, "New");
    assertEquals(shadow.querySelectorAll("h1,a").length, 0);
  } finally {
    host.remove();
  }
});
