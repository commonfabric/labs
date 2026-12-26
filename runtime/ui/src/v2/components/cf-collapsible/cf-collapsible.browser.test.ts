import { expect } from "@std/expect";

import { test } from "@commonfabric/test-support/test";

import "../cf-button/index.ts";
import "../cf-chip/index.ts";
import "../cf-hstack/index.ts";
import "../cf-list-item/index.ts";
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
    '<span slot="trigger" tabindex="0">More</span>',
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
      // This component makes one click of the key itself. For the others the
      // browser does, and only when a person presses the key.
      shown.press("Enter");
      expect(shown.toggles).toEqual(
        shown.trigger.matches("cf-button") ? [true] : [],
      );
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

/** Every element that Tab reaches at or below `root`, also in components. */
function stops(root: Element | ShadowRoot): Element[] {
  const inside = [...root.querySelectorAll<HTMLElement>("*")];
  const all = root instanceof HTMLElement ? [root, ...inside] : inside;
  return all.flatMap((element) => [
    ...element.tabIndex >= 0 && !element.matches(":disabled") &&
        !element.shadowRoot?.delegatesFocus
      ? [element]
      : [],
    ...element.shadowRoot ? stops(element.shadowRoot) : [],
  ]);
}

/** Lets components and the observer of the collapsible catch up. */
const settle = async () => {
  for (let turn = 0; turn < 3; turn++) {
    await new Promise((resolve) => requestAnimationFrame(resolve));
  }
};

test("cf-collapsible keeps one Tab stop when a component in the trigger is a control", async () => {
  for (
    const trigger of [
      '<cf-chip slot="trigger" label="a" interactive></cf-chip>',
      '<cf-list-item slot="trigger" label="a"></cf-list-item>',
      '<div slot="trigger"><cf-chip label="a" interactive></cf-chip></div>',
      '<cf-hstack slot="trigger"><cf-text>a</cf-text><cf-chip label="b" removable></cf-chip></cf-hstack>',
    ]
  ) {
    const shown = await show(trigger);
    await settle();
    expect([trigger, stops(shown.trigger).length]).toEqual([trigger, 1]);
  }
});

test("cf-collapsible gives up its Tab stop while the trigger has a control", async () => {
  const { trigger, toggles } = await show(
    '<cf-chip slot="trigger" label="a"></cf-chip>',
  );
  await settle();
  expect(stops(trigger)).toEqual([trigger]);

  const chip = trigger as HTMLElement & { removable: boolean };
  chip.removable = true;
  await settle();
  const remove = trigger.shadowRoot!.querySelector("button")!;
  expect(stops(trigger)).toEqual([remove]);
  const key = new KeyboardEvent("keydown", {
    key: "Enter",
    bubbles: true,
    cancelable: true,
    composed: true,
  });
  remove.dispatchEvent(key);
  expect(key.defaultPrevented).toBe(false);
  expect(toggles).toEqual([]);

  chip.removable = false;
  await settle();
  expect(stops(trigger)).toEqual([trigger]);
});

test("cf-collapsible takes its Tab stop back from an element that leaves the slot", async () => {
  const { trigger } = await show('<cf-text slot="trigger">More</cf-text>');
  await settle();
  trigger.removeAttribute("slot");
  await settle();
  expect(stops(trigger)).toEqual([]);
  expect(trigger.hasAttribute("role")).toBe(false);
});

test("cf-collapsible lets nothing in its closed content take the focus", async () => {
  const { element } = await show('<cf-text slot="trigger">More</cf-text>');
  const button = document.createElement("button");
  element.append(button);
  button.focus();
  expect(document.activeElement).not.toBe(button);

  element.open = true;
  await element.updateComplete;
  await settle();
  button.focus();
  expect(document.activeElement).toBe(button);
});
