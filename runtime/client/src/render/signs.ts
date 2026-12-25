/** Marks a pressed control while its event waits for the server's answer. */

import type { RenderEvent } from "./change.ts";
import type { DomElement, DomHost, DomNode } from "./dom.ts";

/** An answer within this time leaves the control unmarked. */
const signDelayMs = 150;

/** Events that end a gesture. Typing and pointer movement show themselves. */
const presses = new Set([
  "cf-change",
  "cf-click",
  "cf-files",
  "cf-pick-address",
  "cf-pick-principal",
  "cf-remove",
  "cf-send",
  "cf-submit",
  "change",
  "click",
  "submit",
]);

/** Components that show a change themselves, or that are much larger than it. */
const showChanges = new Set([
  "cf-code-editor",
  "cf-input",
  "cf-map",
  "cf-message-input",
  "cf-tabs",
  "cf-textarea",
  "textarea",
]);

/** Whether the control already shows the change that `event` reports. */
function showsChange(element: DomElement, { type }: Pick<Event, "type">) {
  if (type !== "change" && type !== "cf-change" && type !== "cf-click") {
    return false;
  }
  if (element.localName !== "input") {
    return showChanges.has(element.localName);
  }
  const kind = element.getAttribute("type");
  return kind !== "checkbox" && kind !== "radio";
}

/**
 * Presses whose events have no outcome yet. The control stays usable, and
 * `aria-busy` makes no announcement. The animation leaves the control's own
 * styles in place.
 */
export class PendingSigns {
  readonly #document: DomHost;
  readonly #root: DomNode;

  /** Controls whose template sets `aria-busy` itself. */
  readonly #declared = new WeakSet<DomElement>();
  readonly #origins = new WeakMap<RenderEvent, DomElement>();
  readonly #open = new Map<string, { element: DomElement; cancel(): void }>();
  readonly #shown = new Map<
    DomElement,
    { events: Set<string>; pulse?: Pick<Animation, "cancel"> }
  >();

  constructor(document: DomHost, root: DomNode) {
    this.#document = document;
    this.#root = root;
  }

  /** Leaves the state of `element` to its template. */
  exclude(element: DomElement) {
    this.#declared.add(element);
  }

  /** Remembers which control `gesture` came from. */
  capture(
    gesture: RenderEvent,
    element: DomElement,
    event: Pick<Event, "type">,
  ) {
    if (!presses.has(event.type) || showsChange(element, event)) return;
    const control = event.type === "submit"
      ? this.#submitter(element, event)
      : element;
    if (control && !this.#declared.has(control)) {
      this.#origins.set(gesture, control);
    }
  }

  /**
   * The button or the field that submitted `form`, or the form if the page does
   * not know it. A reviewed button gets its sign only from its own event.
   */
  #submitter(form: DomElement, event: Pick<Event, "type">) {
    const control = (Reflect.get(event, "submitter") ??
      this.#document.activeElement) as DomElement | null;
    if (!control || !form.contains(control)) return form;
    return control === form || control.getAttribute("data-ui-action") === null
      ? control
      : undefined;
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
    shown.pulse?.cancel();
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
    this.#shown.set(element, {
      events: new Set([id]),
      pulse: this.#pulse(element),
    });
  }

  #pulse(element: DomElement) {
    const view = this.#document.defaultView;
    const style = view?.getComputedStyle?.(element as unknown as Element);
    const opacity = Number(style?.opacity ?? 1);
    const low = opacity * 0.7;
    return view?.matchMedia("(prefers-reduced-motion: reduce)").matches
      ? element.animate?.({ opacity: low }, { duration: 200, fill: "forwards" })
      : element.animate?.({ opacity: [opacity * 0.9, low] }, {
        direction: "alternate",
        duration: 600,
        easing: "ease-in-out",
        iterations: Infinity,
      });
  }
}
