// First, so that the document it installs is there when Lit loads.
import { mount } from "../../test-utils/dom.ts";

import { expect } from "@std/expect";

import { afterEach, describe, it } from "@commonfabric/test-support/test";

import { CFMessageInput } from "./cf-message-input.ts";
import type { DomContainer } from "../../../../../client/src/render/dom.ts";
import { ReviewPresses } from "../../../../../client/src/render/review-press.ts";

customElements.define("test-message-input", CFMessageInput);

/** An event as the browser marks one that a person made. */
const trusted = (event: Event): Event =>
  new Proxy(event, {
    get(source, name) {
      if (name === "isTrusted") return true;
      const value = Reflect.get(source, name, source);
      return typeof value === "function" ? value.bind(source) : value;
    },
  });

/**
 * A message input with an unsent text, whose send is reviewed. The review
 * cannot start, as while the page has no connection.
 */
async function unsentMessage() {
  const element = new CFMessageInput();
  await mount(element);
  const input = element.shadowRoot!.querySelector("cf-input") as
    & HTMLElement
    & { value: string };
  const sent: CustomEvent[] = [];
  element.addEventListener("cf-send", (event) => {
    sent.push(event as CustomEvent);
  });
  const type = (value: string) => {
    input.value = value;
    input.dispatchEvent(new CustomEvent("cf-change", { detail: { value } }));
  };
  const buttons = () => [
    ...element.shadowRoot!.querySelectorAll<HTMLElement>("cf-button"),
  ];
  type("one");
  buttons()[0]!.click();
  type("two");
  sent[0]!.detail.restore();
  await element.updateComplete;

  let refusals = 0;
  const root = {
    addEventListener: (type: string, run: (event: Event) => void) =>
      document.body.addEventListener(type, (e) => run(trusted(e)), true),
  } as unknown as DomContainer;
  const presses = new ReviewPresses(root, () => refusals++);
  presses.bind(element, "cf-send", () => () => false, () => ({
    nodes: [],
    texts: [],
  }));
  return {
    buttons: buttons(),
    input,
    refusals: () => refusals,
  };
}

describe("ReviewPresses", () => {
  afterEach(() => document.body.replaceChildren());

  it("refuses the send button of a message input when nothing can be reviewed", async () => {
    const { buttons, refusals } = await unsentMessage();
    buttons[0]!.click();
    expect(refusals()).toBe(1);
  });

  it("lets the buttons of an unsent message work in that case", async () => {
    const { buttons, input, refusals } = await unsentMessage();
    expect(buttons.map((button) => button.textContent.trim())).toEqual([
      "Send",
      "Put back",
      "Discard",
    ]);
    buttons[1]!.click();
    expect(refusals()).toBe(0);
    expect(input.value).toBe("two one");
  });
});
