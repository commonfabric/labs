// First, so that the document it installs is there when Lit loads.
import { mount } from "../../test-utils/dom.ts";

import { expect } from "@std/expect";

import { CFMessageInput } from "./index.ts";
import { afterEach, describe, it } from "@commonfabric/test-support/test";

// The message input renders a `cf-input` and a `cf-button`, which this file
// leaves undefined: `cf-input` needs `attachInternals()`, which happy-dom does
// not have. Each stays a plain element, and a case plays its part, setting its
// `value` and firing the `cf-change` and `keydown` a `cf-input` would.

/** The `cf-input` the message input renders, standing in for a real one. */
interface InputStandIn extends HTMLElement {
  value?: string;
  focusCount: number;
}

/** A mounted message input with `properties`, and every `cf-send` it fires. */
async function messageInputWith(
  properties: Partial<CFMessageInput> = {},
): Promise<{
  element: CFMessageInput;
  input: InputStandIn;
  button: HTMLElement;
  sent: unknown[];
}> {
  const element = Object.assign(new CFMessageInput(), properties);
  const sent: unknown[] = [];
  element.addEventListener("cf-send", (event) => {
    if (event instanceof CustomEvent) sent.push(event.detail);
  });
  await mount(element);
  const input = Object.assign(
    element.shadowRoot!.querySelector<HTMLElement>("cf-input")!,
    {
      focusCount: 0,
      focus(this: InputStandIn) {
        this.focusCount++;
      },
    },
  );
  const button = element.shadowRoot!.querySelector<HTMLElement>("cf-button")!;
  return { element, input, button, sent };
}

/** Types `text` into the input, as `cf-input` reports it. */
async function type(
  element: CFMessageInput,
  input: InputStandIn,
  text: string,
): Promise<void> {
  input.value = text;
  input.dispatchEvent(
    new CustomEvent("cf-change", { detail: { value: text } }),
  );
  await element.updateComplete;
}

function press(input: HTMLElement, fields: KeyboardEventInit): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { cancelable: true, ...fields });
  input.dispatchEvent(event);
  return event;
}

describe("cf-message-input", () => {
  afterEach(() => document.body.replaceChildren());

  it("registers itself as `cf-message-input`", () => {
    expect(customElements.get("cf-message-input")).toBe(CFMessageInput);
  });

  describe("render()", () => {
    it("shows the placeholder, value, size and button text it is given", async () => {
      const { input, button } = await messageInputWith({
        placeholder: "Say something",
        value: "draft",
        size: "sm",
        buttonText: "Post",
      });

      expect(Reflect.get(input, "placeholder")).toBe("Say something");
      expect(input.value).toBe("draft");
      expect(input.getAttribute("size")).toBe("sm");
      expect(button.getAttribute("size")).toBe("sm");
      expect(button.textContent?.trim()).toBe("Post");
    });

    it("shows a large input and a `Send` button by default", async () => {
      const { input, button } = await messageInputWith();

      expect(input.getAttribute("size")).toBe("lg");
      expect(button.textContent?.trim()).toBe("Send");
    });

    it("names the input after its own label, or else the placeholder", async () => {
      const { element, input } = await messageInputWith();
      expect(input.hasAttribute("aria-label")).toBe(false);

      element.setAttribute("aria-label", "Message to the team");
      element.placeholder = "Say something";
      await element.updateComplete;
      expect(input.getAttribute("aria-label")).toBe("Message to the team");

      element.removeAttribute("aria-label");
      await element.updateComplete;
      expect(input.getAttribute("aria-label")).toBe("Say something");
    });

    it("disables the input and the button only when disabled", async () => {
      const enabled = await messageInputWith();
      expect(enabled.input.hasAttribute("disabled")).toBe(false);
      expect(enabled.button.hasAttribute("disabled")).toBe(false);

      const disabled = await messageInputWith({ disabled: true });
      expect(disabled.input.hasAttribute("disabled")).toBe(true);
      expect(disabled.button.hasAttribute("disabled")).toBe(true);
    });
  });

  it("takes its value from what is typed", async () => {
    const { element, input } = await messageInputWith();

    await type(element, input, "draft");

    expect(element.value).toBe("draft");
  });

  describe("sending", () => {
    it("emits `cf-send` with the text when the button is clicked", async () => {
      const { element, input, button, sent } = await messageInputWith();
      await type(element, input, "hello");

      button.click();

      expect(sent).toEqual([{
        message: "hello",
        restore: expect.any(Function),
      }]);
    });

    it("empties the input before announcing the send, and returns focus to it", async () => {
      const { element, input, button } = await messageInputWith();
      await type(element, input, "hello");
      let textWhenSent: string | undefined;
      element.addEventListener("cf-send", () => textWhenSent = input.value);

      button.click();
      await element.updateComplete;

      expect(textWhenSent).toBe("");
      expect(element.value).toBe("");
      expect(input.value).toBe("");
      expect(input.focusCount).toBe(1);
    });

    /** Sends `text`, and returns the function that takes it back. */
    async function send(
      { element, input, button, sent }: Awaited<
        ReturnType<typeof messageInputWith>
      >,
      text: string,
    ) {
      await type(element, input, text);
      button.click();
      const { restore } = sent.at(-1) as { restore: () => void };
      return async () => {
        restore();
        await element.updateComplete;
      };
    }

    /** The texts that the message input shows below its input. */
    const unsent = (element: CFMessageInput) =>
      Array.from(
        element.shadowRoot!.querySelectorAll("[role=status] span"),
        (line) => line.textContent,
      );

    it("puts a text that was not sent back into the empty input", async () => {
      const fixture = await messageInputWith();
      const restore = await send(fixture, "hello");
      const { element, input } = fixture;

      // The answer can come before the message input has rendered.
      await restore();

      expect(input.value).toBe("hello");
      expect(element.value).toBe("hello");
      expect(unsent(element)).toEqual([]);
      // The person may be somewhere else by now.
      expect(input.focusCount).toBe(1);
    });

    it("shows an unsent text below a newer one, and adds it on request", async () => {
      const fixture = await messageInputWith();
      const { element, input } = fixture;
      const first = await send(fixture, "one");
      const second = await send(fixture, "two");
      await type(element, input, "three");

      await first();
      await second();

      expect(input.value).toBe("three");
      expect(unsent(element)).toEqual(["Not sent: one", "Not sent: two"]);
      element.shadowRoot!.querySelector<HTMLElement>("[role=status] cf-button")!
        .click();
      await element.updateComplete;
      expect(input.value).toBe("three one");
      expect(element.value).toBe("three one");
      expect(unsent(element)).toEqual(["Not sent: two"]);

      element.shadowRoot!.querySelectorAll<HTMLElement>(
        "[role=status] cf-button",
      )[1]!.click();
      await element.updateComplete;
      expect(input.value).toBe("three one");
      expect(unsent(element)).toEqual([]);
    });

    it("emits nothing while the input holds only whitespace", async () => {
      const { element, input, button, sent } = await messageInputWith();
      await type(element, input, "   ");

      button.click();
      press(input, { key: "Enter" });

      expect(sent).toEqual([]);
      expect(input.value).toBe("   ");
      expect(input.focusCount).toBe(0);
    });

    it("sends on Enter, and keeps the key from reaching the input", async () => {
      const { element, input, sent } = await messageInputWith();
      await type(element, input, "hello");

      const enter = press(input, { key: "Enter" });

      expect(sent).toEqual([{
        message: "hello",
        restore: expect.any(Function),
      }]);
      expect(enter.defaultPrevented).toBe(true);
    });

    it("suppresses a held Enter and lets the input method finish composing", async () => {
      const { element, input, sent } = await messageInputWith();
      await type(element, input, "draft");
      expect(press(input, { key: "Enter", repeat: true }).defaultPrevented)
        .toBe(true);
      expect(press(input, { key: "Enter", isComposing: true }).defaultPrevented)
        .toBe(false);
      expect(sent).toEqual([]);
      expect(element.value).toBe("draft");
    });

    it("sends nothing on Shift+Enter or on another key", async () => {
      const { element, input, sent } = await messageInputWith();
      await type(element, input, "hello");

      const shiftEnter = press(input, { key: "Enter", shiftKey: true });
      const letter = press(input, { key: "a" });

      expect(sent).toEqual([]);
      expect(shiftEnter.defaultPrevented).toBe(false);
      expect(letter.defaultPrevented).toBe(false);
    });
  });
});
