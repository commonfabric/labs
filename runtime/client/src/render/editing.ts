/** Keeps the text a person types until the field has reported it. */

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

/** Native inputs whose value a person chooses instead of typing it. */
const CHOICES = ["checkbox", "color", "file", "radio", "range"];

/** Whether a person types the value of `element`. */
function isTyped(element: DomElement): boolean {
  const type = element.getAttribute("type")?.toLowerCase() ?? "";
  return element.localName !== "select" && !CHOICES.includes(type);
}

/** Whether `eventType` hands over the text of a component without an edit. */
function submitsText(element: DomElement, eventType: string): boolean {
  return eventType === "cf-submit" && reportsEntry(element, "cf-input");
}

/** Whether a control sends `eventType` for the result of several edits. */
function isChange(eventType: string): boolean {
  return eventType === "change" || eventType === "cf-change";
}

/** Whether a person is in a control. */
function hasFocus(element: DomElement): boolean {
  const root = element.getRootNode?.() ?? element.ownerDocument;
  return root?.activeElement === element;
}

/** One gesture, from its dispatch to its answer. */
interface Gesture {
  /** Position among the gestures and native edits of this renderer. */
  readonly order: number;

  /** The control that this gesture edited. */
  readonly control?: Control;

  /**
   * The text that the control showed after this gesture, if a person types in
   * it. This is the reported text, or what the core made of it.
   */
  text?: unknown;

  /** Identifier of the event that the server answers. */
  id?: string;

  /** Whether the gesture made no event. */
  finished?: boolean;

  /** Whether the event did not take effect. */
  failed?: boolean;

  /** Whether the core has what the event did, once the event took effect. */
  delivered?: () => boolean;
}

/** One mounted control whose value a handler receives. */
interface Control {
  /** Whether a handler receives the edits, and not only the submitted text. */
  edits: boolean;

  /** Position of the latest edit, including one the control holds back. */
  edited: number;

  /** Whether the control has yet to report its latest edit. */
  buffered: boolean;

  /** Whether a handler receives the edits as such, and not as a press. */
  reported: boolean;

  /** Whether a handler receives the text in any way that is not a press. */
  kept: boolean;

  /** The text that the core wrote last, until the control reports another. */
  given?: unknown;

  /** The text that a person entered and that no `change` has reported yet. */
  typed?: unknown;

  /**
   * Whether the control shows text that the server may not have kept, and the
   * person has not left it. The page can then have the only copy of the text.
   */
  lost: boolean;

  /** Unanswered gestures whose answers can bring an older text. */
  readonly open: Set<Gesture>;
}

/**
 * Reports the text that a composition left in a native field. The renderer
 * leaves out the edits inside a composition, and Chromium and Safari send no
 * other event after it. The binding of a component does this itself.
 */
function reportComposed(
  element: DomElement,
  control: Control,
  cleanups: (() => void)[],
): void {
  let before: unknown;
  let composing = false;
  const start = () => {
    composing = true;
    before = Reflect.get(element, "value");
  };
  const end = () => {
    // An input method can end a composition that the client has ended before.
    // The field may show a value of the core by then.
    if (!composing) return;
    composing = false;
    if (Reflect.get(element, "value") === before) control.buffered = false;
    else element.dispatchEvent?.(new Event("input", { bubbles: true }));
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
 * until no answer is outstanding. If the server did not keep the text, the
 * person can still copy it, until they leave the control or change the text.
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
  readonly #text: (element: DomElement) => unknown;
  #order = 0;

  /**
   * @param release Writes the waiting values that nothing holds any longer.
   * @param text Reads what a control shows.
   */
  constructor(release: () => void, text: (element: DomElement) => unknown) {
    this.#release = release;
    this.#text = text;
  }

  /** Whether a field is waiting for an answer or keeping unsaved text. */
  get open(): boolean {
    return [...this.#controls.values()].some(({ open, lost }) =>
      open.size > 0 || lost
    );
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
    if (!control?.edits) return true;
    // A control does not report a text that the person has restored.
    if (this.#isGiven(node, control)) return !control.open.size;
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
   * Follows a control that hands over its value as `eventType`.
   *
   * @param reported Whether a handler receives it as such, and not as a press.
   */
  bind(
    element: DomElement,
    eventType: string,
    cleanups: (() => void)[],
    reported: boolean,
  ): void {
    const edits = reportsEntry(element, eventType);
    // A reviewed submit of a field discloses the value that the text replaces,
    // so the person has to see each value.
    if (!edits && !(reported && submitsText(element, eventType))) return;
    const known = this.#controls.get(element);
    const control: Control = known ?? {
      edits: false,
      edited: 0,
      buffered: false,
      reported: false,
      kept: false,
      lost: false,
      open: new Set(),
    };
    control.edits ||= edits;
    control.reported ||= edits && reported;
    control.kept ||= reported;
    this.#controls.set(element, control);
    cleanups.push(() => this.#controls.delete(element));
    if (!known) this.#onLeave(element, cleanups, () => control.lost = false);
    // These report each letter at once.
    if (eventType === "cf-input") return;
    if (eventType === "input") {
      return reportComposed(element, control, cleanups);
    }
    if (!isTyped(element)) return;
    // The control can report a change later than it shows it, or never
    // when the person restores the text. Leaving the control ends the wait.
    const edited = (event: Event) => {
      // The binding of a component repeats the event for composed text that
      // it reported.
      const source: unknown = event.composedPath()[0];
      if (source === element && element.localName.includes("-")) return;
      control.edited = ++this.#order;
      control.buffered = true;
      control.typed = this.#isGiven(element, control)
        ? undefined
        : this.#text(element);
    };
    this.#onLeave(element, cleanups, () => control.buffered = false);
    element.addEventListener("input", edited, true);
    cleanups.push(() => element.removeEventListener("input", edited, true));
  }

  /** Runs `ends` when the person leaves a control, and writes what waited. */
  #onLeave(
    element: DomElement,
    cleanups: (() => void)[],
    ends: () => void,
  ): void {
    const left = () => {
      // The control keeps the focus while the person uses another window.
      if (hasFocus(element)) return;
      ends();
      this.#release();
    };
    element.addEventListener("focusout", left);
    cleanups.push(() => element.removeEventListener("focusout", left));
  }

  /**
   * Whether a `change` tells only what the core gave the control. A browser
   * sends one when the core wrote the text after an edit and the person then
   * leaves the field. A person's later edit counts, even if it restores the
   * text.
   */
  repeats(element: DomElement, eventType: string): boolean {
    const control = this.#controls.get(element);
    return !!control && !control.buffered && isTyped(element) &&
      isChange(eventType) && control.typed === undefined &&
      this.#isGiven(element, control);
  }

  /** Whether a control shows the text that the core gave it. */
  #isGiven(node: DomNode, { given }: Control): boolean {
    return given !== undefined && this.#text(node as DomElement) === given;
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
    const edit = reportsEntry(element, event.eventType);
    const submit = submitsText(element, event.eventType);
    // A submit is the only report of a component without a handler for edits.
    const control = edit || (submit && !source?.edits) ? source : undefined;
    const order = ++this.#order;
    const text = control && isTyped(element) ? this.#text(element) : undefined;
    const gesture: Gesture = { order, control, text };
    this.#gestures.set(event, gesture);
    if (control) {
      if (this.#entered.has(element)) this.#entered.set(element, gesture);
      control.edited = order;
      control.lost = false;
      if (isChange(event.eventType)) control.typed = undefined;
    }
    if (source && (edit || submit)) {
      source.buffered = false;
      source.given = undefined;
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

  /** Records that an event took effect, and how to tell that its rows came. */
  committed(id: string, delivered: () => boolean): void {
    for (const gesture of this.#entered.values()) {
      if (gesture?.id === id) gesture.delivered = delivered;
    }
  }

  /**
   * Records that the server did not keep a value that an event wrote. If the
   * event is the latest report of a control, the person is still in it, and it
   * shows what the core made of the text, the text stays.
   */
  notKept(id: string): void {
    for (const [node, control] of this.#controls) {
      const element = node as DomElement;
      for (const gesture of control.open) {
        if (gesture.control !== control) continue;
        const { id: event, order, text } = gesture;
        if (event !== id || order < control.edited || text === undefined) {
          continue;
        }
        control.lost = hasFocus(element) && this.#text(element) === text;
      }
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
   * Returns whether a value for a control has to wait. Every value waits for
   * the report of the text. After it, the core's own result for `event` does
   * not wait when the person has not typed since that gesture. If only a
   * reviewed press reports the text, a new value from the server does not wait
   * for the report, because the press discloses the value that it replaces.
   * Other people's values, and older ones, also wait while the person is in a
   * control whose text the server may not have kept.
   *
   * @param waiting Whether an earlier value for the control waits already.
   */
  holds(node: DomNode, waiting: boolean, event?: RenderEvent): boolean {
    const control = this.#controls.get(node);
    if (!control) return false;
    if (control.buffered && control.kept) return true;
    const gesture = event && this.#gestures.get(event);
    if (gesture && gesture.order >= control.edited) return false;
    return control.open.size > 0 ||
      (control.lost && hasFocus(node as DomElement)) ||
      (control.buffered && (waiting || gesture !== undefined));
  }

  /** Records that a value replaced the text of a control. */
  written(node: DomNode, event?: RenderEvent): void {
    this.#entered.delete(node);
    const control = this.#controls.get(node);
    if (!control) return;
    control.buffered = false;
    control.lost = false;
    control.given = this.#text(node as DomElement);
    const gesture = event && this.#gestures.get(event);
    // What the core makes of the person's own edit is still their change.
    if (gesture?.control === control) {
      // A handler can clear a field after a submit. Only an empty string
      // that the person entered is an edit to keep through a lost write.
      gesture.text = control.given === "" && gesture.text !== ""
        ? undefined
        : control.given;
    } else if (control.typed !== control.given) control.typed = undefined;
    // The answer to this gesture can bring a text older than the next edit.
    if (gesture?.id !== undefined) control.open.add(gesture);
  }
}
