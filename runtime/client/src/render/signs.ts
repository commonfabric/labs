/** Marks a pressed control until the server has answered the press. */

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

/** One press without an answer. */
interface Wait {
  readonly element: DomElement;
  readonly cancel: () => void;

  /** Whether the time without a mark is over. */
  due: boolean;
}

/**
 * Presses that have no outcome yet. The control stays usable, and
 * `aria-busy` makes no announcement. The animation leaves the control's own
 * styles in place.
 */
export class PendingSigns {
  readonly #document: DomHost;
  readonly #root: DomNode;
  readonly #replaced: (key: RenderEvent | string) => boolean;

  /** Controls whose template sets `aria-busy` itself. */
  readonly #declared = new WeakSet<DomElement>();
  readonly #origins = new WeakMap<RenderEvent, DomElement>();

  /** Each wait by its gesture, and by its event once the core has made one. */
  readonly #open = new Map<RenderEvent | string, Wait>();
  readonly #shown = new Map<
    DomElement,
    { waits: Set<Wait>; pulse?: Pick<Animation, "cancel"> }
  >();

  /** A wait for which `replaced` is true shows no mark. */
  constructor(
    document: DomHost,
    root: DomNode,
    replaced: (key: RenderEvent | string) => boolean,
  ) {
    this.#document = document;
    this.#root = root;
    this.#replaced = replaced;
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

  /** Marks the control of `gesture` if there is still no answer later. */
  start(
    gesture: RenderEvent,
    delay: (callback: () => void, delayMs: number) => () => void,
  ) {
    const element = this.#origins.get(gesture);
    if (!element) return;
    const wait: Wait = {
      element,
      cancel: delay(() => {
        wait.due = true;
        this.update();
      }, signDelayMs),
      due: false,
    };
    this.#open.set(gesture, wait);
  }

  /** Lets the wait of `gesture` last until the event `id` has its outcome. */
  sent(gesture: RenderEvent, id: string) {
    const wait = this.#open.get(gesture);
    if (!wait) return;
    this.#open.delete(gesture);
    this.#open.set(id, wait);
  }

  /** Ends the wait of an event, or of a gesture that made none. */
  finish(key: RenderEvent | string) {
    const wait = this.#open.get(key);
    if (!wait) return;
    this.#open.delete(key);
    wait.cancel();
    this.#hide(wait);
  }

  /** Adjusts the marks after `replaced` changed for a wait. */
  update() {
    for (const [key, wait] of this.#open) {
      if (wait.due && !this.#replaced(key)) this.#show(wait);
      else this.#hide(wait);
    }
  }

  #hide(wait: Wait) {
    const shown = this.#shown.get(wait.element);
    if (!shown?.waits.delete(wait) || shown.waits.size) return;
    this.#shown.delete(wait.element);
    wait.element.removeAttribute("aria-busy");
    shown.pulse?.cancel();
  }

  /** Ends every wait, or that of each event which `waits` no longer names. */
  clear(waits?: (id: string) => boolean) {
    for (const key of [...this.#open.keys()]) {
      if (!waits || (typeof key === "string" && !waits(key))) this.finish(key);
    }
  }

  #show(wait: Wait) {
    const { element } = wait;
    if (!this.#root.contains(element)) return;
    const shown = this.#shown.get(element);
    if (shown) return void shown.waits.add(wait);
    element.setAttribute("aria-busy", "true");
    this.#shown.set(element, {
      waits: new Set([wait]),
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
