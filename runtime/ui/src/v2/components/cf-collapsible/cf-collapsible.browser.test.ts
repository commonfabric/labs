import { expect } from "@std/expect";

import { test } from "@commonfabric/test-support/test";

import "../cf-button/index.ts";
import "../cf-text/index.ts";
import type { CFCollapsible } from "./cf-collapsible.ts";
import "./index.ts";

/** Shows a collapsible with `trigger` and a paragraph of content. */
async function show(trigger: string, attributes = "") {
  document.body.innerHTML =
    `<cf-collapsible style="--cf-theme-animation-duration:0s" ${attributes}>
      ${trigger}<p style="margin:0;height:40px">Details</p>
    </cf-collapsible>`;
  const element = document.querySelector<CFCollapsible>("cf-collapsible")!;
  const toggles: boolean[] = [];
  element.addEventListener("cf-toggle", (event) => {
    toggles.push((event as CustomEvent<{ open: boolean }>).detail.open);
  });
  await element.updateComplete;
  const slotted = element.querySelector<HTMLElement>("[slot=trigger]")!;
  if ("updateComplete" in slotted) await slotted.updateComplete;
  // The tab stop is set right after the trigger's own update.
  await new Promise((resolve) => requestAnimationFrame(resolve));
  const press = (key: string, repeat = false) => {
    const event = new KeyboardEvent("keydown", {
      key,
      repeat,
      bubbles: true,
      cancelable: true,
      composed: true,
    });
    slotted.dispatchEvent(event);
    return event.defaultPrevented;
  };
  const height = () =>
    element.shadowRoot!.querySelector(".content")!.getBoundingClientRect()
      .height;
  return { element, trigger: slotted, toggles, press, height };
}

for (
  const trigger of [
    '<cf-text slot="trigger">More</cf-text>',
    '<span slot="trigger">More</span>',
  ]
) {
  test(
    "cf-collapsible takes the focus and the keys of a button for " + trigger,
    async () => {
      const shown = await show(trigger);
      shown.trigger.focus();
      expect(document.activeElement).toBe(shown.trigger);

      expect(shown.press("Enter")).toBe(true);
      expect(shown.press("Enter", true)).toBe(true);
      expect(shown.press(" ")).toBe(true);
      expect(shown.press("a")).toBe(false);

      expect(shown.toggles).toEqual([true, false]);
    },
  );
}

test("cf-collapsible takes a disabled text out of the Tab order", async () => {
  const { element, trigger, toggles, press } = await show(
    '<cf-text slot="trigger">More</cf-text>',
    "disabled",
  );
  expect(trigger.tabIndex).toBe(-1);
  press("Enter");
  expect(toggles).toEqual([]);

  element.disabled = false;
  await element.updateComplete;
  expect(trigger.tabIndex).toBe(0);
});

for (
  const trigger of [
    '<button slot="trigger">More</button>',
    '<cf-button slot="trigger">More</cf-button>',
    '<div slot="trigger">More <a href="#help">Help</a></div>',
  ]
) {
  test(
    "cf-collapsible adds no Tab stop and no keys to " + trigger,
    async () => {
      const probe = document.createElement("div");
      probe.innerHTML = trigger;
      document.body.append(probe);
      await new Promise((resolve) => requestAnimationFrame(resolve));
      const before = (probe.firstElementChild as HTMLElement).tabIndex;

      const shown = await show(trigger);
      expect(shown.trigger.tabIndex).toBe(before);
      // The control inside or the browser turns a key into one click.
      if (!shown.trigger.matches("cf-button")) shown.press("Enter");
      expect(shown.toggles).toEqual([]);
    },
  );
}

test("cf-collapsible shows content that grows while it is open", async () => {
  const { element, height } = await show(
    '<cf-text slot="trigger">More</cf-text>',
  );
  expect(height()).toBe(0);

  element.open = true;
  await element.updateComplete;
  const opened = height();
  expect(opened).toBeGreaterThanOrEqual(40);
  element.querySelector("p")!.style.height = "140px";
  expect(height()).toBe(opened + 100);

  element.open = false;
  await element.updateComplete;
  expect(height()).toBe(0);
});
