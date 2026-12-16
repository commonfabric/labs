/** Exercises the two component entry points in one custom element registry. */

import {
  assertEquals,
  assertInstanceOf,
  assertStrictEquals,
} from "@std/assert";
import { test } from "@commonfabric/test-support/test";

import { RowCFAvatar } from "./components/cf-avatar/row.ts";
import { CFBadge } from "./components/cf-badge/cf-badge.ts";
import { CFCard } from "./components/cf-card/cf-card.ts";
import { RowCFCheckbox } from "./components/cf-checkbox/row.ts";
import { CFChip } from "./components/cf-chip/cf-chip.ts";
import { CFHeading } from "./components/cf-heading/cf-heading.ts";
import { CFListItem } from "./components/cf-list-item/cf-list-item.ts";
import { RowCFMarkdown } from "./components/cf-markdown/row.ts";
import { CFScreen } from "./components/cf-screen/cf-screen.ts";
import { CFSeparator } from "./components/cf-separator/cf-separator.ts";
import { CFText } from "./components/cf-text/cf-text.ts";
import { RowCFThemeProvider } from "./components/cf-theme/row.ts";
import { registerRowComponents } from "./row-components.ts";

test("registering row controls twice preserves their constructors", () => {
  registerRowComponents();
  registerRowComponents();
  for (
    const [name, type] of Object.entries({
      "cf-avatar": RowCFAvatar,
      "cf-theme": RowCFThemeProvider,
      "cf-screen": CFScreen,
      "cf-card": CFCard,
      "cf-badge": CFBadge,
      "cf-checkbox": RowCFCheckbox,
      "cf-markdown": RowCFMarkdown,
      "cf-text": CFText,
      "cf-heading": CFHeading,
      "cf-separator": CFSeparator,
      "cf-chip": CFChip,
      "cf-list-item": CFListItem,
    })
  ) {
    assertStrictEquals(customElements.get(name), type);
  }
});

/**
 * Creates the element the registry gives `tag`, writes properties as the
 * renderer does, and mounts it until disposal.
 */
async function mounted<T extends HTMLElement & { updateComplete: unknown }>(
  type: abstract new () => T,
  tag: string,
  properties: Partial<T>,
  text = "",
) {
  registerRowComponents();
  const host = document.createElement(tag);
  if (!(host instanceof type)) throw new Error(`${tag} is not registered`);
  Object.assign(host, properties);
  host.textContent = text;
  document.body.append(host);
  await host.updateComplete;
  return Object.assign(host, { [Symbol.dispose]: () => host.remove() });
}

/** Collects the details of one event type the host sends. */
function details(host: HTMLElement, type: string) {
  const seen: unknown[] = [];
  host.addEventListener(type, (event) => {
    seen.push(event instanceof CustomEvent ? event.detail : event);
  });
  return seen;
}

test("the row display controls show the values the renderer writes", async () => {
  {
    using text = await mounted(CFText, "cf-text", {
      variant: "caption",
      tone: "muted",
      truncate: true,
    }, "Note");
    assertEquals(
      [text.getAttribute("variant"), text.getAttribute("tone")],
      ["caption", "muted"],
    );
    const style = getComputedStyle(text);
    assertEquals([style.display, style.textOverflow], ["block", "ellipsis"]);
  }
  {
    using heading = await mounted(CFHeading, "cf-heading", {
      level: 2,
      noMargin: true,
    }, "Title");
    const shadow = heading.shadowRoot!.querySelector("[role=heading]")!;
    assertEquals(shadow.getAttribute("aria-level"), "2");
    assertEquals(heading.hasAttribute("no-margin"), true);
  }
  {
    using separator = await mounted(CFSeparator, "cf-separator", {
      orientation: "vertical",
      decorative: true,
    });
    const line = separator.shadowRoot!.querySelector(".separator")!;
    assertEquals(line.getAttribute("role"), "none");
    assertEquals(separator.getAttribute("orientation"), "vertical");
  }
});

test("a chip sends a click only when interactive and a removal alone", async () => {
  using chip = await mounted(CFChip, "cf-chip", {
    label: "Alice",
    color: "primary",
    removable: true,
    interactive: true,
  });
  const clicks = details(chip, "cf-click");
  const removals = details(chip, "cf-remove");
  const shadow = chip.shadowRoot!;
  assertEquals(
    shadow.querySelector(".chip-label")?.textContent?.trim(),
    "Alice",
  );
  shadow.querySelector<HTMLElement>(".chip-action")!.click();
  shadow.querySelector<HTMLElement>(".chip-remove")!.click();
  assertEquals([clicks.length, removals.length], [1, 1]);
  chip.interactive = false;
  await chip.updateComplete;
  shadow.querySelector<HTMLElement>(".chip")!.click();
  assertEquals(clicks.length, 1);
});

test("a list item sends its label and its expanded state", async () => {
  using item = await mounted(CFListItem, "cf-list-item", {
    label: "Settings",
    description: "Preferences",
    expandable: true,
  });
  const clicks = details(item, "cf-click");
  const expansions = details(item, "cf-expand");
  const button = item.shadowRoot!.querySelector<HTMLElement>("button")!;
  button.click();
  assertEquals(clicks, [{ label: "Settings" }]);
  assertEquals(expansions, [{ expanded: true }]);
  item.disabled = true;
  await item.updateComplete;
  button.click();
  assertEquals([clicks.length, expansions.length], [1, 1]);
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
