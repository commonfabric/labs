/** Keeps the text a person types until the field has reported it. */

import type { RenderEvent } from "./change.ts";
import type { DomElement, DomNode } from "./dom.ts";

/** Text fields, by the events that report their text as an edit. */
const EDITS: ReadonlyMap<string, readonly string[]> = new Map([
  ["cf-input", ["cf-input", "cf-change"]],
  ["cf-textarea", ["cf-input", "cf-change"]],
  ["input", ["input", "change"]],
  ["textarea", ["input", "change"]],
]);

/** One gesture, from its dispatch to its answer. */
interface Gesture {
  /** Position among the gestures and native edits of this renderer. */
  readonly order: number;

  /** The text control that this gesture edited. */
  readonly control?: Control;

  /** Identifier of the event that the server answers. */
  id?: string;

  /** Whether the gesture made no event. */
  finished?: boolean;
}

/** One mounted text control whose edits a handler receives. */
interface Control {
  /** Position of the latest edit, including one the control holds back. */
  edited: number;

  /** Whether the control has yet to report its latest edit. */
  buffered: boolean;

  /** Unanswered gestures whose answers can bring an older text. */
  readonly open: Set<Gesture>;
}

/**
 * Reports the text that a composition left in a native field. The renderer
 * leaves out the edits inside a composition, and the browser sends no other
 * event after it. The binding of a component does this itself.
 */
function reportComposed(element: DomElement, cleanups: (() => void)[]): void {
  let before: unknown;
  const start = () => {
    before = Reflect.get(element, "value");
  };
  const end = () => {
    if (Reflect.get(element, "value") === before) return;
    element.dispatchEvent?.(new Event("input", { bubbles: true }));
  };
  element.addEventListener("compositionstart", start);
  element.addEventListener("compositionend", end);
  cleanups.push(() => {
    element.removeEventListener("compositionstart", start);
    element.removeEventListener("compositionend", end);
  });
}

/**
 * Decides when a value from the core may replace the text of a control. Text
 * that the control has not reported yet is known only to the page, so every
 * value waits for the report. An answer describes the field after its own
 * gesture, and the person may have typed more since then. Such a value waits
 * until no answer is outstanding.
 */
export class PendingEdits {
  readonly #controls = new Map<DomNode, Control>();
  readonly #gestures = new WeakMap<RenderEvent, Gesture>();
  readonly #release: () => void;
  #order = 0;

  /** `release` writes the waiting values that nothing holds any longer. */
  constructor(release: () => void) {
    this.#release = release;
  }

  /** Whether an answer to an edit is outstanding. */
  get open(): boolean {
    return [...this.#controls.values()].some(({ open }) => open.size > 0);
  }

  /** Follows a text control that reports its edits as `eventType`. */
  bind(
    element: DomElement,
    eventType: string,
    cleanups: (() => void)[],
  ): void {
    if (!EDITS.get(element.localName)?.includes(eventType)) return;
    const type = element.getAttribute("type")?.toLowerCase();
    if (type === "checkbox" || type === "radio") return;
    const control: Control = this.#controls.get(element) ??
      { edited: 0, buffered: false, open: new Set() };
    this.#controls.set(element, control);
    cleanups.push(() => this.#controls.delete(element));
    // These report each letter at once.
    if (eventType === "cf-input") return;
    if (eventType === "input") return reportComposed(element, cleanups);
    // The control can report a change later than it shows it, or never
    // when the person restores the text. Leaving the control ends the wait.
    const edited = (event: Event) => {
      // The binding of a component repeats the event for composed text that
      // it reported.
      const source: unknown = event.composedPath()[0];
      if (source === element && element.localName.includes("-")) return;
      control.edited = ++this.#order;
      control.buffered = true;
    };
    const left = () => {
      // The control keeps the focus while the person uses another window.
      const root = element.getRootNode?.() ?? element.ownerDocument;
      if (root?.activeElement === element) return;
      control.buffered = false;
      this.#release();
    };
    element.addEventListener("input", edited, true);
    element.addEventListener("focusout", left);
    cleanups.push(() => {
      element.removeEventListener("input", edited, true);
      element.removeEventListener("focusout", left);
    });
  }

  /** Records that a person starts to compose text in `target`. */
  compose(target: DomNode): void {
    for (const [node, control] of this.#controls) {
      if (node.contains(target)) control.edited = ++this.#order;
    }
  }

  /** Records a gesture that `element` made. */
  capture(event: RenderEvent, element: DomElement): void {
    const source = this.#controls.get(element);
    const edit = EDITS.get(element.localName)?.includes(event.eventType);
    const control = edit ? source : undefined;
    const order = ++this.#order;
    this.#gestures.set(event, { order, control });
    if (control) control.edited = order;
    // Enter in a component reports the text too, but it is not an edit.
    if (source && (edit || event.eventType === "cf-submit")) {
      source.buffered = false;
    }
  }

  /** Expects an answer to a gesture that the host submits. */
  start(event: RenderEvent): void {
    const gesture = this.#gestures.get(event);
    gesture?.control?.open.add(gesture);
  }

  /** Names the event that the core made for a gesture. */
  sent(event: RenderEvent, id: string): void {
    const gesture = this.#gestures.get(event);
    if (gesture) gesture.id = id;
  }

  /** Ends the wait for a gesture for which the core made no event. */
  finish(event: RenderEvent): void {
    const gesture = this.#gestures.get(event);
    if (!gesture || gesture.id !== undefined) return;
    gesture.finished = true;
    this.settle(() => true);
  }

  /** Ends the wait for each event that `unanswered` no longer reports. */
  settle(unanswered: (id: string) => boolean): void {
    const clear = () => {
      for (const { open } of this.#controls.values()) {
        for (const gesture of open) {
          const answered = gesture.id !== undefined && !unanswered(gesture.id);
          if (gesture.finished || answered) open.delete(gesture);
        }
      }
    };
    clear();
    this.#release();
    // A value that waited adds its gesture, which can have its answer already.
    clear();
  }

  /**
   * Returns whether a value for a control has to wait. The core's own result
   * for `event` does not wait when the person has not typed since that
   * gesture.
   */
  holds(node: DomNode, event?: RenderEvent): boolean {
    const control = this.#controls.get(node);
    if (!control) return false;
    if (control.buffered) return true;
    const gesture = event && this.#gestures.get(event);
    if (gesture && gesture.order >= control.edited) return false;
    return control.open.size > 0;
  }

  /** Records that a value replaced the text of a control. */
  written(node: DomNode, event?: RenderEvent): void {
    const control = this.#controls.get(node);
    if (!control) return;
    // The answer to this gesture can bring a text older than the next edit.
    const gesture = event && this.#gestures.get(event);
    if (gesture?.id !== undefined) control.open.add(gesture);
  }
}
