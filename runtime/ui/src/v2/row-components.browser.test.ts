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
import { CFCollapsible } from "./components/cf-collapsible/cf-collapsible.ts";
import { CFHeading } from "./components/cf-heading/cf-heading.ts";
import { CFHoverReveal } from "./components/cf-hover-reveal/cf-hover-reveal.ts";
import { RowCFKeybind as CFKeybind } from "./components/cf-keybind/cf-keybind.ts";
import { CFListItem } from "./components/cf-list-item/cf-list-item.ts";
import { RowCFMarkdown } from "./components/cf-markdown/row.ts";
import { CFProgress } from "./components/cf-progress/cf-progress.ts";
import { CFResizableHandle } from "./components/cf-resizable-handle/cf-resizable-handle.ts";
import { CFResizablePanel } from "./components/cf-resizable-panel/cf-resizable-panel.ts";
import { CFResizablePanelGroup } from "./components/cf-resizable-panel-group/cf-resizable-panel-group.ts";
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
      "cf-progress": CFProgress,
      "cf-hover-reveal": CFHoverReveal,
      "cf-chip": CFChip,
      "cf-list-item": CFListItem,
      "cf-keybind": CFKeybind,
      "cf-collapsible": CFCollapsible,
      "cf-resizable-panel-group": CFResizablePanelGroup,
      "cf-resizable-panel": CFResizablePanel,
      "cf-resizable-handle": CFResizableHandle,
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
  {
    using progress = await mounted(CFProgress, "cf-progress", {
      value: 1,
      max: 4,
    });
    assertEquals(progress.getAttribute("aria-valuetext"), "25%");
    const bar = progress.shadowRoot!.querySelector(".indicator")!;
    assertEquals((bar as HTMLElement).style.width, "25%");
    progress.indeterminate = true;
    await progress.updateComplete;
    assertEquals(progress.hasAttribute("aria-valuenow"), false);
  }
  {
    using reveal = await mounted(CFHoverReveal, "cf-hover-reveal", {});
    const actions = reveal.shadowRoot!.querySelector(".actions")!;
    // Chrome under test reports a pointer that hovers, so the actions hide.
    if (matchMedia("(hover: hover)").matches) {
      assertEquals(getComputedStyle(actions).opacity, "0");
    }
    reveal.revealed = true;
    await reveal.updateComplete;
    assertEquals(reveal.hasAttribute("revealed"), true);
    assertEquals(getComputedStyle(actions).opacity, "1");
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

test("the row Markdown component resolves references and label escapes", async () => {
  registerRowComponents();
  const host = document.createElement("cf-markdown");
  assertInstanceOf(host, RowCFMarkdown);
  document.body.append(host);
  try {
    for (
      const [content, shown] of [
        ["a &amp; b &#60;i&#x3e; &copy;", "a & b <i> \u00a9"],
        // Markdown knows only references that end in a semicolon.
        ["?a=1&copy=2&notify=3 &notit; &nosuch;", undefined],
        [
          "![5\\*6 \\[a\\] C:\\dir &lt;b>](https://example.test/i)",
          "5*6 [a] C:\\dir <b>",
        ],
      ] as const
    ) {
      host.setAttribute("content", content);
      await host.updateComplete;
      assertEquals(
        host.shadowRoot!.querySelector("p")?.textContent,
        shown ?? content,
      );
      assertEquals(host.shadowRoot!.querySelectorAll("i,b").length, 0);
    }
  } finally {
    host.remove();
  }
});

test("a keybind sends its match as data and ignores other keys", async () => {
  using keybind = await mounted(CFKeybind, "cf-keybind", {
    name: "next",
    code: "BracketRight",
    ctrl: true,
    preventDefault: true,
  });
  const matches = details(keybind, "cf-keybind");
  const press = (init: KeyboardEventInit) => {
    const event = new KeyboardEvent("keydown", {
      bubbles: true,
      cancelable: true,
      ...init,
    });
    document.body.dispatchEvent(event);
    return event.defaultPrevented;
  };
  assertEquals(press({ code: "BracketRight", key: "]" }), false);
  assertEquals(
    press({ code: "BracketRight", key: "]", ctrlKey: true }),
    true,
  );
  assertEquals(matches, [{
    name: "next",
    code: "BracketRight",
    key: "]",
    alt: false,
    ctrl: true,
    meta: false,
    shift: false,
    repeat: false,
  }]);
});

test("a row shortcut leaves other surfaces, editors and dialogs alone", async () => {
  using keybind = await mounted(CFKeybind, "cf-keybind", {
    code: "KeyK",
    ignoreEditable: false,
    preventDefault: true,
    stopPropagation: true,
  });
  const matches = details(keybind, "cf-keybind");
  const section = document.body.appendChild(document.createElement("section"));
  try {
    const button = document.createElement("button");
    const editor = document.createElement("input");
    const dialog = document.createElement("dialog");
    section.append(keybind, button, editor, dialog);
    const press = (target: Element) =>
      target.dispatchEvent(
        new KeyboardEvent("keydown", {
          bubbles: true,
          cancelable: true,
          code: "KeyK",
          key: "k",
        }),
      );
    assertEquals(press(document.body), true);
    assertEquals(press(editor), true);
    dialog.showModal();
    assertEquals(press(dialog), true);
    assertEquals(press(button), true);
    dialog.close();
    assertEquals(matches, []);
    assertEquals(press(button), false);
    assertEquals(matches.length, 1);
    keybind.remove();
    assertEquals(press(button), true);
  } finally {
    section.remove();
  }
});

test("a collapsible opens from its trigger and sends its open state", async () => {
  using collapsible = await mounted(CFCollapsible, "cf-collapsible", {});
  const trigger = document.createElement("span");
  trigger.slot = "trigger";
  trigger.textContent = "More";
  collapsible.append(trigger);
  await collapsible.updateComplete;
  const toggles = details(collapsible, "cf-toggle");
  trigger.click();
  await collapsible.updateComplete;
  assertEquals(toggles, [{ open: true }]);
  assertEquals(trigger.getAttribute("aria-expanded"), "true");
  collapsible.disabled = true;
  await collapsible.updateComplete;
  trigger.click();
  assertEquals(toggles.length, 1);
});

test("a panel group lays its panels out by their default sizes", async () => {
  registerRowComponents();
  const group = document.createElement("cf-resizable-panel-group");
  group.style.width = "400px";
  group.style.height = "100px";
  // The panels and the handle are in the group before it connects, as when
  // the renderer inserts a template.
  const panels = [25, 75].map((size) => {
    const panel = document.createElement("cf-resizable-panel");
    Object.assign(panel, { defaultSize: size });
    return panel;
  });
  group.append(panels[0], document.createElement("cf-resizable-handle"));
  group.append(panels[1]);
  document.body.append(group);
  try {
    if (!(group instanceof CFResizablePanelGroup)) throw new Error("group");
    await group.updateComplete;
    const widths = panels.map((panel) =>
      Math.round(panel.getBoundingClientRect().width / 10)
    );
    assertEquals(widths, [10, 30]);
  } finally {
    group.remove();
  }
});
