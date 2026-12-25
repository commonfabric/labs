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

  /** The control that this gesture edited. */
  readonly control?: Control;

  /** Identifier of the event that the server answers. */
  id?: string;

  /** Whether the gesture made no event. */
  finished?: boolean;

  /** Whether the event did not take effect. */
  failed?: boolean;

  /** Whether the core has what the event did, once the event took effect. */
  delivered?: () => boolean;
}

/** One mounted control whose edits a handler receives. */
interface Control {
  /** Position of the latest edit, including one the component holds back. */
  edited: number;

  /** Whether the component has yet to report its latest edit. */
  buffered: boolean;

  /** Whether a handler receives the edits as such, and not as a press. */
  reported: boolean;

  /** Unanswered gestures whose answers can bring an older text. */
  readonly open: Set<Gesture>;
}

/**
 * Decides when a value from the core may replace the text of a control. An
 * answer describes the field after its own gesture, and the person may have
 * typed more since then. Such a value waits until no answer is outstanding.
 */
export class PendingEdits {
  readonly #controls = new Map<DomNode, Control>();
  readonly #gestures = new WeakMap<RenderEvent, Gesture>();

  /**
   * Followed controls whose value a person changed after the core last wrote
   * it, each with the latest gesture that reported the value.
   */
  readonly #entered = new Map<DomNode, Gesture | undefined>();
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

  /** Notes from now on when a person changes the value of a control. */
  follow(element: DomElement, cleanups: (() => void)[]): void {
    const component = element.localName.includes("-");
    // The listener has to run before one that reports the edit.
    const edited = (event: Event) => {
      // The binding repeats the event for composed text that it reported.
      if (component && Object.is(event.composedPath()[0], element)) return;
      this.#entered.set(element, undefined);
    };
    element.addEventListener("input", edited, true);
    cleanups.push(() => {
      element.removeEventListener("input", edited, true);
      this.#entered.delete(element);
    });
  }

  /** Whether a followed control shows what a person entered. */
  entered(node: DomNode): boolean {
    return this.#entered.has(node);
  }

  /** Whether a handler receives the edits of a control, and not as a press. */
  reported(node: DomNode): boolean {
    return this.#controls.get(node)?.reported ?? false;
  }

  /**
   * Whether a followed control shows what a person entered, and no answer can
   * still confirm it.
   */
  settled(node: DomNode): boolean {
    if (!this.#entered.has(node)) return false;
    const control = this.#controls.get(node);
    if (!control) return true;
    return this.#entered.get(node)?.id !== undefined && !control.open.size;
  }

  /**
   * Whether the text of a followed control gives way after a refused press,
   * because the core has made something else of it. An answer can arrive
   * before its rows, which can still bring the text. The first refusal after
   * such an answer keeps it.
   */
  yields(node: DomNode): boolean {
    if (!this.settled(node)) return false;
    const gesture = this.#entered.get(node);
    if (!gesture) return true;
    const { failed, delivered } = gesture;
    gesture.delivered = undefined;
    return !failed && (!delivered || delivered());
  }

  /**
   * Follows a control that reports its edits as `eventType`.
   *
   * @param reported Whether a handler receives them as edits.
   */
  bind(
    element: DomElement,
    eventType: string,
    cleanups: (() => void)[],
    reported: boolean,
  ): void {
    if (!reportsEntry(element, eventType)) return;
    const control: Control = this.#controls.get(element) ??
      { edited: 0, buffered: false, reported: false, open: new Set() };
    control.reported ||= reported;
    this.#controls.set(element, control);
    cleanups.push(() => this.#controls.delete(element));
    if (eventType !== "cf-change") return;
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

  /** Records a gesture and the control whose value it reports, if any. */
  capture(event: RenderEvent, edited?: DomNode): void {
    const control = edited && this.#controls.get(edited);
    const order = ++this.#order;
    const gesture = { order, control };
    this.#gestures.set(event, gesture);
    if (!control) return;
    if (this.#entered.has(edited)) this.#entered.set(edited, gesture);
    control.edited = order;
    control.buffered = false;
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

  /** Records that an event took effect, and how to tell that its rows came. */
  committed(id: string, delivered: () => boolean): void {
    for (const gesture of this.#entered.values()) {
      if (gesture?.id === id) gesture.delivered = delivered;
    }
  }

  /** Records that an event did not take effect. */
  failed(id: string): void {
    for (const gesture of this.#entered.values()) {
      if (gesture?.id === id) gesture.failed = true;
    }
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
    this.#entered.delete(node);
    const control = this.#controls.get(node);
    if (!control) return;
    // The component drops an edit that it has yet to report.
    control.buffered = false;
    // The answer to this gesture can bring a text older than the next edit.
    const gesture = event && this.#gestures.get(event);
    if (gesture?.id !== undefined) control.open.add(gesture);
  }
}
