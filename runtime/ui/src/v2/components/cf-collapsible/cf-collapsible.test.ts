// First, so that the document it installs is there when Lit loads.
import { mount } from "../../test-utils/dom.ts";

import { expect } from "@std/expect";

import { CFCollapsible } from "./index.ts";
import { afterEach, describe, it } from "@commonfabric/test-support/test";

/** A mounted collapsible with a trigger button and a paragraph of content. */
async function mountCollapsible(
  init: { open?: boolean; disabled?: boolean } = {},
): Promise<{
  element: CFCollapsible;
  trigger: HTMLButtonElement;
  body: HTMLParagraphElement;
  toggles: boolean[];
}> {
  const element = new CFCollapsible();
  Object.assign(element, init);
  const trigger = document.createElement("button");
  trigger.slot = "trigger";
  trigger.textContent = "More";
  const body = document.createElement("p");
  body.textContent = "Details";
  element.append(trigger, body);
  const toggles: boolean[] = [];
  element.addEventListener("cf-toggle", (event) => {
    toggles.push((event as CustomEvent<{ open: boolean }>).detail.open);
  });
  await mount(element);
  return { element, trigger, body, toggles };
}

/** The element in `element`'s shadow root that `selector` names. */
function part(element: CFCollapsible, selector: string): HTMLElement {
  const found = element.shadowRoot!.querySelector<HTMLElement>(selector);
  if (found === null) throw new Error(`no ${selector} rendered`);
  return found;
}

describe("CFCollapsible", () => {
  afterEach(() => document.body.replaceChildren());

  it("registers the custom element", () => {
    expect(customElements.get("cf-collapsible")).toBe(CFCollapsible);
  });

  describe("constructor()", () => {
    it("starts closed and enabled", () => {
      const element = new CFCollapsible();
      expect(element.open).toBe(false);
      expect(element.disabled).toBe(false);
    });
  });

  describe("rendering", () => {
    it("marks the slotted trigger as a button reporting whether it is expanded", async () => {
      const { trigger } = await mountCollapsible();
      expect(trigger.getAttribute("role")).toBe("button");
      expect(trigger.getAttribute("aria-expanded")).toBe("false");
      expect(trigger.getAttribute("aria-controls")).toBe(
        "collapsible-content",
      );
      expect(trigger.hasAttribute("aria-disabled")).toBe(false);
      expect(trigger.style.cursor).toBe("pointer");
    });

    it("marks the slotted trigger of a disabled collapsible as disabled", async () => {
      const { trigger } = await mountCollapsible({ disabled: true });
      expect(trigger.getAttribute("aria-disabled")).toBe("true");
      expect(trigger.style.cursor).toBe("not-allowed");
    });

    it("marks a trigger slotted after the first render", async () => {
      const { element } = await mountCollapsible({ open: true });
      const late = document.createElement("button");
      late.slot = "trigger";
      element.append(late);
      // The slot reports its new element with `slotchange`.
      part(element, 'slot[name="trigger"]').dispatchEvent(
        new Event("slotchange"),
      );
      expect(late.getAttribute("role")).toBe("button");
      expect(late.getAttribute("aria-expanded")).toBe("true");
    });

    it("leaves a slotted trigger that is not an HTML element unmarked", async () => {
      const element = new CFCollapsible();
      const icon = document.createElementNS(
        "http://www.w3.org/2000/svg",
        "svg",
      );
      icon.setAttribute("slot", "trigger");
      element.append(icon);
      await mount(element);
      expect(icon.hasAttribute("role")).toBe(false);
      expect(icon.hasAttribute("aria-expanded")).toBe(false);
    });

    it("reflects `open` and `disabled` as classes on the base part", async () => {
      const { element } = await mountCollapsible({ open: true });
      const base = part(element, '[part="base"]');
      expect(base.classList.contains("open")).toBe(true);
      expect(base.classList.contains("disabled")).toBe(false);

      element.open = false;
      element.disabled = true;
      await element.updateComplete;
      expect(base.classList.contains("open")).toBe(false);
      expect(base.classList.contains("disabled")).toBe(true);
    });

    it("updates the trigger when `open` or `disabled` changes", async () => {
      const { element, trigger } = await mountCollapsible();

      element.open = true;
      await element.updateComplete;
      expect(trigger.getAttribute("aria-expanded")).toBe("true");

      element.disabled = true;
      await element.updateComplete;
      expect(trigger.getAttribute("aria-disabled")).toBe("true");
      expect(trigger.style.cursor).toBe("not-allowed");

      element.disabled = false;
      await element.updateComplete;
      expect(trigger.hasAttribute("aria-disabled")).toBe(false);
      expect(trigger.style.cursor).toBe("pointer");
    });
  });

  describe("keyboard", () => {
    /** Mounts a collapsible with a text as its trigger. */
    async function mountText(init: { disabled?: boolean } = {}) {
      const element = Object.assign(new CFCollapsible(), init);
      const trigger = document.createElement("span");
      trigger.slot = "trigger";
      trigger.textContent = "More";
      element.append(trigger);
      await mount(element);
      const press = (init: KeyboardEventInit, target: Element = trigger) => {
        const event = new KeyboardEvent("keydown", {
          bubbles: true,
          cancelable: true,
          composed: true,
          ...init,
        });
        target.dispatchEvent(event);
        return event.defaultPrevented;
      };
      return { element, trigger, press };
    }

    /** Lets the observer of the collapsible report. */
    const settle = () => new Promise((resolve) => setTimeout(resolve));

    it("opens and closes with Enter and Space on a text", async () => {
      const { element, trigger, press } = await mountText();
      expect(trigger.tabIndex).toBe(0);
      expect(press({ key: "Enter" })).toBe(true);
      expect(element.open).toBe(true);
      expect(press({ key: "Enter", repeat: true })).toBe(true);
      expect(element.open).toBe(true);
      // Old browsers name the Space key "Spacebar".
      expect(press({ key: "Spacebar" })).toBe(true);
      expect(element.open).toBe(false);
      expect(press({ key: "a" })).toBe(false);
    });

    it("takes the keys of a text that has its own Tab stop", async () => {
      const { element, trigger, press } = await mountText();
      const own = document.createElement("span");
      own.slot = "trigger";
      own.tabIndex = 0;
      trigger.replaceWith(own);
      part(element, 'slot[name="trigger"]').dispatchEvent(
        new Event("slotchange"),
      );
      expect(press({ key: "Enter" }, own)).toBe(true);
      expect(element.open).toBe(true);
      expect(press({ key: " " }, own)).toBe(true);
      expect(element.open).toBe(false);
    });

    it("leaves the keys of a native control to the browser", async () => {
      const { element, trigger } = await mountCollapsible();
      const key = new KeyboardEvent("keydown", {
        key: "Enter",
        bubbles: true,
        cancelable: true,
        composed: true,
      });
      trigger.dispatchEvent(key);
      expect(key.defaultPrevented).toBe(false);
      expect(element.open).toBe(false);
    });

    it("takes a disabled text out of the Tab order", async () => {
      const { element, trigger, press } = await mountText({ disabled: true });
      expect(trigger.tabIndex).toBe(-1);
      expect(press({ key: "Enter" })).toBe(false);
      element.disabled = false;
      await element.updateComplete;
      expect(trigger.tabIndex).toBe(0);
    });

    it("adds no Tab stop to a control", async () => {
      const { trigger } = await mountCollapsible();
      expect(trigger.hasAttribute("tabindex")).toBe(false);
    });

    for (const nested of [false, true]) {
      it(`gives its Tab stop up to a control that appears in ${nested ? "a component of " : ""}the trigger`, async () => {
        const { element, trigger, press } = await mountText();
        const inside = document.createElement("div");
        const root = nested ? inside.attachShadow({ mode: "open" }) : inside;
        trigger.append(inside);
        await settle();
        expect(trigger.hasAttribute("tabindex")).toBe(true);

        const control = document.createElement("button");
        root.append(control);
        await settle();
        expect(trigger.hasAttribute("tabindex")).toBe(false);
        expect(press({ key: "Enter" }, control)).toBe(false);
        expect(element.open).toBe(false);

        control.remove();
        await settle();
        expect(trigger.tabIndex).toBe(0);
      });
    }

    it("takes back what it gave a text that leaves the slot", async () => {
      const { element, trigger } = await mountText({ disabled: true });
      trigger.removeAttribute("slot");
      part(element, 'slot[name="trigger"]').dispatchEvent(
        new Event("slotchange"),
      );
      expect(trigger.getAttributeNames().filter((n) => n !== "style"))
        .toEqual([]);
      expect(trigger.style.cursor).toBe("");
    });

    it("follows a control that is disabled or hidden and usable again", async () => {
      const { trigger } = await mountText();
      const control = document.createElement("button");
      trigger.append(control);
      await settle();
      expect(trigger.hasAttribute("tabindex")).toBe(false);
      for (const name of ["disabled", "hidden"]) {
        control.toggleAttribute(name, true);
        await settle();
        expect(trigger.tabIndex).toBe(0);
        control.toggleAttribute(name, false);
        await settle();
        expect(trigger.hasAttribute("tabindex")).toBe(false);
      }
    });

    for (const state of ['disabled tabindex="-1"', "hidden"]) {
      it(`keeps its Tab stop beside a component that is ${state}`, async () => {
        const { trigger } = await mountText();
        const inside = document.createElement("div");
        inside.innerHTML = `<div ${state}></div>`;
        const button = document.createElement("button");
        button.disabled = state !== "hidden";
        inside.children[0]!.attachShadow({ mode: "open" }).append(button);
        trigger.append(inside);
        await settle();
        expect(trigger.tabIndex).toBe(0);
      });
    }

    it("leaves the role of a control that leaves the slot", async () => {
      const { element, trigger } = await mountText();
      const control = document.createElement("div");
      control.setAttribute("role", "link");
      control.slot = "trigger";
      trigger.replaceWith(control);
      const slot = part(element, 'slot[name="trigger"]');
      slot.dispatchEvent(new Event("slotchange"));
      expect(control.getAttribute("role")).toBe("button");
      control.removeAttribute("slot");
      slot.dispatchEvent(new Event("slotchange"));
      expect(control.getAttribute("role")).toBe("link");
    });

    it("adds no Tab stop to a component whose own control is disabled", async () => {
      const element = new CFCollapsible();
      const trigger = document.createElement("div");
      trigger.slot = "trigger";
      trigger.attachShadow({ mode: "open" }).innerHTML =
        "<button disabled></button>";
      element.append(trigger);
      await mount(element);
      expect(trigger.hasAttribute("tabindex")).toBe(false);
    });

    it("makes closed content inert", async () => {
      const { element } = await mountText();
      const content = part(element, ".content-wrapper");
      expect(content.hasAttribute("inert")).toBe(true);
      element.open = true;
      await element.updateComplete;
      expect(content.hasAttribute("inert")).toBe(false);
    });

    it("follows the trigger again after it returns to the page", async () => {
      const { element, trigger } = await mountText();
      element.remove();
      trigger.append(document.createElement("button"));
      await settle();
      expect(trigger.hasAttribute("tabindex")).toBe(true);
      document.body.append(element);
      expect(trigger.hasAttribute("tabindex")).toBe(false);
    });
  });

  describe("clicks", () => {
    it("toggles on a click on the slotted trigger", async () => {
      const { element, trigger, toggles } = await mountCollapsible();

      trigger.click();
      expect(element.open).toBe(true);
      trigger.click();
      expect(element.open).toBe(false);
      expect(toggles).toEqual([true, false]);
    });

    it("toggles on a click on the indicator beside the trigger", async () => {
      const { element, toggles } = await mountCollapsible();
      part(element, ".indicator").click();
      expect(element.open).toBe(true);
      expect(toggles).toEqual([true]);
    });

    it("cancels the click it toggles on", async () => {
      const { trigger } = await mountCollapsible();
      const click = new MouseEvent("click", {
        bubbles: true,
        composed: true,
        cancelable: true,
      });
      trigger.dispatchEvent(click);
      expect(click.defaultPrevented).toBe(true);
    });

    it("does not toggle on a click on the content", async () => {
      const { element, body, toggles } = await mountCollapsible();
      const click = new MouseEvent("click", {
        bubbles: true,
        composed: true,
        cancelable: true,
      });
      body.dispatchEvent(click);
      expect(element.open).toBe(false);
      expect(click.defaultPrevented).toBe(false);
      expect(toggles).toEqual([]);
    });

    it("does not toggle while disabled", async () => {
      const { element, trigger, toggles } = await mountCollapsible({
        disabled: true,
      });
      trigger.click();
      expect(element.open).toBe(false);
      expect(toggles).toEqual([]);
    });

    it("does not toggle once removed from the document", async () => {
      const { element, trigger, toggles } = await mountCollapsible();
      element.remove();
      trigger.click();
      expect(element.open).toBe(false);
      expect(toggles).toEqual([]);
    });
  });

  describe("instance members", () => {
    describe("toggle()", () => {
      it("flips `open` and dispatches `cf-toggle` with the new state", async () => {
        const { element, toggles } = await mountCollapsible();
        element.toggle();
        expect(element.open).toBe(true);
        element.toggle();
        expect(element.open).toBe(false);
        expect(toggles).toEqual([true, false]);
      });

      it("does nothing while disabled", async () => {
        const { element, toggles } = await mountCollapsible({ disabled: true });
        element.toggle();
        expect(element.open).toBe(false);
        expect(toggles).toEqual([]);
      });
    });

    describe("expand()", () => {
      it("opens a closed collapsible and dispatches `cf-toggle`", async () => {
        const { element, toggles } = await mountCollapsible();
        element.expand();
        expect(element.open).toBe(true);
        expect(toggles).toEqual([true]);
      });

      it("does nothing to an open collapsible", async () => {
        const { element, toggles } = await mountCollapsible({ open: true });
        element.expand();
        expect(element.open).toBe(true);
        expect(toggles).toEqual([]);
      });

      it("does nothing while disabled", async () => {
        const { element, toggles } = await mountCollapsible({ disabled: true });
        element.expand();
        expect(element.open).toBe(false);
        expect(toggles).toEqual([]);
      });
    });

    describe("collapse()", () => {
      it("closes an open collapsible and dispatches `cf-toggle`", async () => {
        const { element, toggles } = await mountCollapsible({ open: true });
        element.collapse();
        expect(element.open).toBe(false);
        expect(toggles).toEqual([false]);
      });

      it("does nothing to a closed collapsible", async () => {
        const { element, toggles } = await mountCollapsible();
        element.collapse();
        expect(element.open).toBe(false);
        expect(toggles).toEqual([]);
      });

      it("does nothing while disabled", async () => {
        const { element, toggles } = await mountCollapsible({
          open: true,
          disabled: true,
        });
        element.collapse();
        expect(element.open).toBe(true);
        expect(toggles).toEqual([]);
      });
    });
  });
});
