/** Marks a pressed control while its event waits for the server's answer. */

import type { RenderEvent } from "./change.ts";
import type { DomElement, DomNode } from "./dom.ts";

/** An answer within this time leaves the control unmarked. */
const signDelayMs = 150;

/** Events that end a gesture. Typing and pointer movement show themselves. */
const presses = new Set([
  "cf-change",
  "cf-pick-address",
  "cf-pick-principal",
  "cf-send",
  "cf-submit",
  "change",
  "click",
  "submit",
]);

const textControls = new Set([
  "cf-code-editor",
  "cf-input",
  "cf-message-input",
  "cf-textarea",
  "textarea",
]);

/** Whether the control already shows the text that `event` reports. */
function showsText(element: DomElement, { type }: Event) {
  if (type !== "change" && type !== "cf-change") return false;
  if (element.localName !== "input") return textControls.has(element.localName);
  const kind = element.getAttribute("type");
  return kind !== "checkbox" && kind !== "radio";
}

/**
 * Presses whose events have no outcome yet. The control stays usable, and
 * `aria-busy` makes no announcement. The animation leaves the control's own
 * styles in place, and it does not repeat.
 */
export class PendingSigns {
  readonly #root: DomNode;

  /** Controls whose template sets `aria-busy` itself. */
  readonly #declared = new WeakSet<DomElement>();
  readonly #origins = new WeakMap<RenderEvent, DomElement>();
  readonly #open = new Map<string, { element: DomElement; cancel(): void }>();
  readonly #shown = new Map<
    DomElement,
    { events: Set<string>; fade?: Pick<Animation, "cancel"> }
  >();

  constructor(root: DomNode) {
    this.#root = root;
  }

  /** Leaves the state of `element` to its template. */
  exclude(element: DomElement) {
    this.#declared.add(element);
  }

  /** Remembers which control `gesture` came from. */
  capture(gesture: RenderEvent, element: DomElement, event: Event) {
    if (!presses.has(event.type) || showsText(element, event)) return;
    const submitter = Reflect.get(event, "submitter") as DomElement | null;
    const control = submitter && element.contains(submitter)
      ? submitter
      : element;
    if (!this.#declared.has(control)) this.#origins.set(gesture, control);
  }

  /** Marks the control of `gesture` if the event `id` is still open later. */
  start(
    gesture: RenderEvent,
    id: string,
    delay: (callback: () => void, delayMs: number) => () => void,
  ) {
    const element = this.#origins.get(gesture);
    if (!element) return;
    const cancel = delay(() => this.#show(element, id), signDelayMs);
    this.#open.set(id, { element, cancel });
  }

  /** Ends the wait of one event. */
  finish(id: string) {
    const open = this.#open.get(id);
    if (!open) return;
    this.#open.delete(id);
    open.cancel();
    const shown = this.#shown.get(open.element);
    if (!shown?.events.delete(id) || shown.events.size) return;
    this.#shown.delete(open.element);
    open.element.removeAttribute("aria-busy");
    shown.fade?.cancel();
  }

  /** Ends the wait of every event that `waits` no longer names. */
  clear(waits: (id: string) => boolean = () => false) {
    for (const id of [...this.#open.keys()]) if (!waits(id)) this.finish(id);
  }

  #show(element: DomElement, id: string) {
    if (!this.#root.contains(element)) return;
    const shown = this.#shown.get(element);
    if (shown) return void shown.events.add(id);
    element.setAttribute("aria-busy", "true");
    const fade = element.animate?.({ opacity: 0.6 }, {
      duration: 200,
      fill: "forwards",
    });
    this.#shown.set(element, { events: new Set([id]), fade });
  }
}
