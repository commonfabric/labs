/** Keeps the text a person types while older gestures are being answered. */

import type { RenderEvent } from "./change.ts";
import type { DomElement, DomNode } from "./dom.ts";

/** Events by which each control reports the value that a person entered. */
const REPORTS = new Map<string, readonly string[]>([
  ["cf-input", ["cf-input", "cf-change"]],
  ["cf-textarea", ["cf-input", "cf-change"]],
  ["input", ["input", "change"]],
  ["select", ["input", "change"]],
  ["textarea", ["input", "change"]],
]);

/** Whether `eventType` reports the value that a person entered in `element`. */
export function reportsEntry(element: DomElement, eventType: string): boolean {
  return REPORTS.get(element.localName)?.includes(eventType) ?? false;
}

/** One gesture, from its dispatch to its answer. */
interface Gesture {
  /** Position among the gestures and native edits of this renderer. */
  readonly order: number;

  /** Position of the edit whose value this gesture reports, if any. */
  readonly entered?: number;

  /** The control that this gesture edited. */
  readonly control?: Control;

  /** Identifier of the event that the server answers. */
  id?: string;

  /** Whether the gesture made no event. */
  finished?: boolean;
}

/** One mounted control whose edits a handler receives. */
interface Control {
  /** Position of the latest edit, including one the component holds back. */
  edited: number;

  /** Whether the component has yet to report its latest edit. */
  buffered: boolean;

  /** Position of the latest edit of a native control that reports it late. */
  entered?: number;

  /** Unanswered gestures whose answers can bring an older text. */
  readonly open: Set<Gesture>;

  /** The value of the latest gesture, until one from the core follows. */
  entry?: Entry;
}

/** Value that a person entered in a control. */
export interface Entry {
  readonly value: string;

  /** Position of the edit among the gestures and edits of the renderer. */
  readonly order: number;
}

/**
 * Decides when a value from the core may replace the text of a control. An
 * answer describes the field after its own gesture, and the person may have
 * typed more since then. Such a value waits until no answer is outstanding.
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

  /** Follows a control that reports its edits as `eventType`. */
  bind(
    element: DomElement,
    eventType: string,
    cleanups: (() => void)[],
  ): void {
    if (!reportsEntry(element, eventType)) return;
    const control: Control = this.#controls.get(element) ??
      { edited: 0, buffered: false, open: new Set() };
    this.#controls.set(element, control);
    cleanups.push(() => this.#controls.delete(element));
    if (eventType === "cf-input" || eventType === "input") return;
    if (eventType === "change") {
      const entered = () => control.entered = ++this.#order;
      element.addEventListener("input", entered);
      cleanups.push(() => element.removeEventListener("input", entered));
      return;
    }
    // The component can report a change later than it shows it, or never
    // when the person restores the text. Leaving the control ends the wait.
    const edited = (event: Event) => {
      // The binding repeats the event for composed text that it reported.
      const source: unknown = event.composedPath()[0];
      if (source === element) return;
      control.edited = ++this.#order;
      control.buffered = true;
    };
    const left = () => {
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

  /**
   * Returns the value that a person entered in a control, while none from the
   * core has replaced it and an answer is outstanding.
   */
  entry(node: DomNode): Entry | undefined {
    return this.#controls.get(node)?.entry;
  }

  /** Records a gesture, with the control and the value it reports, if any. */
  capture(event: RenderEvent, edited?: DomNode, value?: string): void {
    const control = edited && this.#controls.get(edited);
    const order = ++this.#order;
    if (!control) {
      this.#gestures.set(event, { order });
      return;
    }
    // A field can report its text only when the person presses a button.
    const entered = control.buffered
      ? control.edited
      : event.eventType === "change"
      ? control.entered ?? order
      : order;
    this.#gestures.set(event, { order, entered, control });
    control.entry = value === undefined ? undefined : { value, order: entered };
    control.edited = order;
    control.buffered = false;
  }

  /** Gives a press its position among the gestures and edits. */
  press(): number {
    return ++this.#order;
  }

  /**
   * Returns the position of a change that the page shows now. The core's
   * result for a value that a person entered counts as made when they did.
   */
  changed(event?: RenderEvent): number {
    const gesture = event && this.#gestures.get(event);
    return gesture?.entered ?? ++this.#order;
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
      for (const control of this.#controls.values()) {
        const { open } = control;
        for (const gesture of open) {
          const answered = gesture.id !== undefined && !unanswered(gesture.id);
          if (gesture.finished || answered) open.delete(gesture);
        }
        if (!open.size) control.entry = undefined;
      }
    };
    clear();
    this.#release();
    // A value that waited adds its gesture, which can have its answer already.
    clear();
  }

  /**
   * Returns whether a value for a control can be older than its text. The
   * core's own result for `event` is current when the person has not typed
   * since that gesture.
   *
   * @param waiting Whether an earlier value for the control waits already.
   */
  holds(node: DomNode, waiting: boolean, event?: RenderEvent): boolean {
    const control = this.#controls.get(node);
    if (!control) return false;
    const gesture = event && this.#gestures.get(event);
    if (gesture && gesture.order >= control.edited) return false;
    // The core's result for an earlier gesture is older than a buffered edit.
    return control.open.size > 0 ||
      (control.buffered && (waiting || gesture !== undefined));
  }

  /** Records that a value replaced the text of a control. */
  written(node: DomNode, event?: RenderEvent): void {
    const control = this.#controls.get(node);
    if (!control) return;
    // The component drops an edit that it has yet to report.
    control.buffered = false;
    control.entry = undefined;
    // The answer to this gesture can bring a text older than the next edit.
    const gesture = event && this.#gestures.get(event);
    if (gesture?.id !== undefined) control.open.add(gesture);
  }
}
