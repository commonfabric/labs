/** Binds a direct browser activation to the reviewed control at press time. */

import type { DomContainer, DomElement, DomNode } from "./dom.ts";
import { drawnAncestors, holds, type Unseen, unseen } from "./visible.ts";

const spaceRoles =
  "[role=button], [role=checkbox], [role=radio], [role=switch]";

/** An interactive descendant owns its gesture even when events bubble. */
export function ownsActivationPath(
  element: DomElement | Element,
  event: Event,
) {
  if (typeof Element === "undefined" || !(event.target instanceof Element)) {
    return true;
  }
  const shadow = element instanceof Element ? element.shadowRoot : null;
  for (const at of event.composedPath()) {
    if (Object.is(at, element)) break;
    // An internal button belongs to its own host. A different shadow
    // tree can contain a nested control hidden by event retargeting.
    if (!(at instanceof Element) || at.getRootNode() === shadow) continue;
    if (
      at.matches(
        `button, a[href], input, select, textarea, label, summary, [contenteditable], [role=link], [role=textbox], ${spaceRoles}`,
      )
    ) return false;
  }
  return true;
}

type Capture = () => (() => boolean) | undefined;

/** Why a press on a reviewed control does not count. */
export interface PressRefusal {
  readonly reason: "changed" | Unseen["reason"];

  /** The text of the value that the person could not see. */
  readonly value?: string;
}

const CHANGED: PressRefusal = { reason: "changed" };

/** What the template of a control shows of the values that it discloses. */
export interface Disclosed {
  /** For each value, the nodes that show it. */
  readonly nodes: readonly (readonly Node[])[];

  /** The text of each value. */
  readonly texts: readonly string[];

  /** When one of the values changed last, on the clock of the page. */
  readonly changedAt?: number;
}

interface Control {
  readonly element: Element;
  readonly eventType: string;
  readonly capture: Capture;
  readonly disclosed: () => Disclosed;
  readonly since: number;
}

/** Whether a key in the text field of a control sends or submits the text. */
function sendsText({ element, eventType }: Control, event: KeyboardEvent) {
  if (event.key !== "Enter") return false;
  if (eventType === "cf-send") return !event.shiftKey;
  // In a text of several lines, Enter alone begins a new line.
  return eventType === "cf-submit" &&
    (element.localName === "cf-input" || event.ctrlKey || event.metaKey);
}

interface Press {
  control?: Control;
  unchanged: () => boolean;
  stale: boolean;

  /** Why the press did not count from the start. */
  readonly problem?: PressRefusal;

  /** Whether it can be the second half of a double press. */
  readonly repeated?: boolean;
}

/** Where each control was that a person could press before the page changed. */
interface Past {
  readonly time: number;
  readonly boxes: ReadonlyMap<Control, DOMRect>;
}

/**
 * How long a page has to stay the same before a press on it counts, in
 * milliseconds. A person needs about 250 ms to react to a change, and longer to
 * read it. It is also the usual limit of a double press, so the second half of
 * one cannot confirm what the first half brought up.
 */
const SETTLED = 500;

/** A state of the page that lasted less, in milliseconds, is not kept. */
const NOTICED = 100;

/** How far apart, in pixels, the two halves of a double press can be. */
const DOUBLE_REACH = 24;

const events = ["pointerdown", "pointercancel", "click", "keydown", "keyup"];

/** Keys with which a person moves the page or the focus. */
const MOVING_KEYS =
  /^(?:Tab|Home|End|PageUp|PageDown|Arrow(?:Up|Down|Left|Right))$/;

/** Fields whose last text the page can show later. */
const TYPED_KEPT = 32;

/** How long, in milliseconds, a person knows what they typed without a look. */
const TYPED_KNOWN = 5000;

/** The parts of a component that a person presses, or types into. */
const PRESSED =
  "button, cf-button, [role=button], input, textarea, [contenteditable]";

/** How a transition ends. A canceled one jumps to its last state. */
const transitionEnds = ["transitionend", "transitioncancel"];

/** A field can save a text when the person leaves it. */
const typing = ["input", "focusout"];

const moving = { capture: true, passive: true };

/** Whether a transition of a property leaves the element where it is. */
function isColor(property: string) {
  return /color|shadow|radius/.test(property);
}

/**
 * A click or a Space release can follow a remote paint. Check in capture
 * phase so a component can keep its draft when the gesture is refused.
 */
export class ReviewPresses {
  readonly #controls = new Map<EventTarget, Control>();
  readonly #root: DomContainer;
  readonly #refuse: (refusal: PressRefusal) => void;

  /** Whether the document has a layout, as every document of a browser has. */
  readonly #hasLayout: boolean;

  // Each input device type has at most one primary pointer.
  readonly #pointers = new Map<string, { id: number; press: Press }>();
  #keyboard?: Press;
  #spaceDown?: KeyboardEvent;

  readonly #ended = new WeakMap<EventTarget, number>();

  /**
   * The text that a person entered last into each field. A text that they have
   * replaced or removed since is not what they mean.
   */
  readonly #typed = new Map<Node, { text: string; time: number }>();
  #past: Past[] = [];
  #movedAt = -Infinity;
  #pressed?: { time: number; at?: { x: number; y: number } };

  /** A component can forward a trusted activation during keydown itself. */
  activated() {
    if (this.#spaceDown && this.#spaceDown.eventPhase !== Event.NONE) {
      this.#keyboard = undefined;
      this.#spaceDown = undefined;
    }
  }

  constructor(root: DomContainer, refuse: (refusal: PressRefusal) => void) {
    this.#root = root;
    this.#refuse = refuse;
    this.#hasLayout = "elementsFromPoint" in document;
    for (const type of events) root.addEventListener(type, this.#handle, true);
    for (const type of ["wheel", "touchmove"]) {
      root.addEventListener(type, this.#moved, moving);
    }
    for (const type of transitionEnds) {
      root.addEventListener(type, this.#transitioned, true);
    }
    for (const type of typing) root.addEventListener(type, this.#type, true);
    globalThis.addEventListener("resize", this.#moved);
  }

  /** Registers the binding for one lifetime of a mounted control. */
  bind(
    element: Element,
    eventType: string,
    capture: Capture,
    disclosed: () => Disclosed,
  ) {
    const since = performance.now();
    const control = { element, eventType, capture, disclosed, since };
    this.#controls.set(element, control);
    return () => {
      this.#controls.delete(element);
      for (const press of this.#pending()) {
        if (press.control === control) {
          if (press === this.#keyboard) this.#spaceDown = undefined;
          this.#invalidate(press);
        }
      }
    };
  }

  /**
   * Returns when a person typed this text, if that was just now and the text
   * is the last one of its field, so that they know it already. Otherwise
   * returns `-Infinity`. Without `controls`, the field can be anywhere.
   */
  typedAt(value: string, controls?: readonly DomNode[]): number {
    if (!value) return -Infinity;
    const since = performance.now() - TYPED_KNOWN;
    let last = -Infinity;
    for (const [field, { text, time }] of this.#typed) {
      if (
        text === value && time > since &&
        (!controls ||
          controls.some((control) =>
            holds(control as unknown as Element, field)
          ))
      ) last = Math.max(last, time);
    }
    return last;
  }

  /** Keeps where the controls are, before the page changes. */
  remember() {
    if (!this.#controls.size || !this.#hasLayout) return;
    const time = performance.now();
    this.#past = this.#past.filter((past) => time - past.time < SETTLED);
    const last = this.#past.at(-1);
    if (last && time - last.time < NOTICED) return;
    const boxes = new Map<Control, DOMRect>();
    for (const control of this.#controls.values()) {
      const { element } = control;
      const box = element.getBoundingClientRect();
      if (
        box.bottom <= 0 || box.right <= 0 ||
        box.top >= globalThis.innerHeight ||
        box.left >= globalThis.innerWidth
      ) continue;
      const tree = element.getRootNode();
      if (!(tree instanceof Document || tree instanceof ShadowRoot)) continue;
      const front = tree.elementFromPoint(
        box.left + box.width / 2,
        box.top + box.height / 2,
      );
      if (front && holds(element, front)) boxes.set(control, box);
    }
    this.#past.push({ time, boxes });
  }

  /** Once the disclosure changes, restoring its old text cannot revive the press. */
  validate() {
    if (!this.#keyboard && !this.#pointers.size) return;
    for (const press of this.#pending()) {
      if (!press.stale && !press.unchanged()) this.#invalidate(press);
    }
  }

  *#pending() {
    if (this.#keyboard) yield this.#keyboard;
    for (const { press } of this.#pointers.values()) yield press;
  }

  #invalidate(press: Press) {
    // A drag ending outside the control might never deliver a click.
    // Release the mount and the disclosure even in that case.
    press.stale = true;
    press.unchanged = () => false;
    press.control = undefined;
  }

  /** Releases the document listeners and any pending presses. */
  dispose() {
    for (const type of events) {
      this.#root.removeEventListener(type, this.#handle, true);
    }
    for (const type of ["wheel", "touchmove"]) {
      this.#root.removeEventListener(type, this.#moved, true);
    }
    for (const type of transitionEnds) {
      this.#root.removeEventListener(type, this.#transitioned, true);
    }
    for (const type of typing) {
      this.#root.removeEventListener(type, this.#type, true);
    }
    globalThis.removeEventListener("resize", this.#moved);
    this.#past = [];
    this.#pointers.clear();
    this.#spaceDown = undefined;
    this.#keyboard = undefined;
  }

  readonly #moved = () => {
    this.#movedAt = performance.now();
  };

  readonly #transitioned = (event: Event) => {
    if (
      event instanceof TransitionEvent && event.target &&
      !isColor(event.propertyName)
    ) this.#ended.set(event.target, performance.now());
  };

  readonly #type = (event: Event) => {
    if (!event.isTrusted) return;
    const field = event.composedPath()[0];
    if (
      !(field instanceof HTMLInputElement ||
        field instanceof HTMLTextAreaElement ||
        field instanceof HTMLSelectElement) || field.type === "password"
    ) return;
    const text = field.value.trim();
    // The page can have written another text into the field since.
    if (event.type !== "input" && this.#typed.get(field)?.text !== text) return;
    this.#typed.delete(field);
    if (!text) return;
    this.#typed.set(field, { text, time: performance.now() });
    if (this.#typed.size > TYPED_KEPT) {
      this.#typed.delete(this.#typed.keys().next().value!);
    }
  };

  /** Whether the template lets a transition move, resize or fade the node. */
  #isMoving(node: Node, now: number) {
    const tree = node.getRootNode();
    const around = node instanceof Element
      ? [node, ...drawnAncestors(node)]
      : [...drawnAncestors(node)];
    return around.some((element) =>
      element.getRootNode() === tree &&
      (now - (this.#ended.get(element) ?? -Infinity) < SETTLED ||
        element.getAnimations().some((animation) =>
          animation instanceof CSSTransition &&
          !isColor(animation.transitionProperty)
        ))
    );
  }

  /** Whether the person has had time to see what the control confirms. */
  #isSettled(control: Control, event: Event) {
    const now = performance.now();
    const { nodes, changedAt = -Infinity } = control.disclosed();
    if (now - Math.max(control.since, changedAt) < SETTLED) return false;
    if (
      [control.element, ...nodes.flat()].some((n) => this.#isMoving(n, now))
    ) {
      return false;
    }
    return this.#past.every(({ time, boxes }) => {
      if (now - time >= SETTLED || time < this.#movedAt) return true;
      const box = boxes.get(control);
      if (!box) return false;
      if (event.type !== "pointerdown" || !(event instanceof PointerEvent)) {
        return true;
      }
      const { clientX: x, clientY: y } = event;
      return x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;
    });
  }

  /** The button or the field in the control that takes the press. */
  #target({ element, eventType }: Control, event: Event) {
    if (eventType === "click") return element;
    for (const at of event.composedPath()) {
      if (at === element) break;
      if (at instanceof Element && at.matches(PRESSED)) return at;
    }
    return element;
  }

  #problem(control: Control, event: Event): PressRefusal | undefined {
    if (!this.#isSettled(control, event)) return CHANGED;
    const { nodes, texts } = control.disclosed();
    const hidden = unseen({
      control: control.element,
      pressed: this.#target(control, event),
      values: nodes,
      texts,
    });
    if (!hidden) return;
    const { reason, value } = hidden;
    return { reason, value: value === undefined ? undefined : texts[value] };
  }

  #control(event: Event) {
    for (const target of event.composedPath()) {
      const binding = this.#controls.get(target);
      if (binding && target instanceof Element) {
        // A component's semantic send can cross several internal shadow
        // roots. A click binding must own the original pointer path.
        if (binding.eventType === "click") {
          return ownsActivationPath(target, event) ? binding : undefined;
        }
        if (event instanceof KeyboardEvent && sendsText(binding, event)) {
          return binding;
        }
        const root = target.shadowRoot;
        if (
          root &&
          event.composedPath().some((node) =>
            node instanceof Element && node.getRootNode() === root &&
            node.matches("button, cf-button, [role=button], input[type=submit]")
          )
        ) return binding;
        return;
      }
    }
  }

  /** Whether the press follows another one at once and at the same place. */
  #isRepeated(event: Event) {
    const last = this.#pressed;
    const time = performance.now();
    const at = event instanceof PointerEvent && event.type === "pointerdown"
      ? { x: event.clientX, y: event.clientY }
      : undefined;
    this.#pressed = { time, at };
    if (
      !last || time - last.time >= SETTLED || last.time < this.#movedAt
    ) return false;
    if (!at || !last.at) return at === last.at;
    return Math.hypot(at.x - last.at.x, at.y - last.at.y) <= DOUBLE_REACH;
  }

  #begin(event: Event): Press | undefined {
    const control = this.#control(event);
    const unchanged = control?.capture();
    if (!control || !unchanged) return;
    if (!this.#hasLayout) return { control, unchanged, stale: false };
    const repeated = this.#isRepeated(event);
    const problem = this.#problem(control, event);
    return { control, unchanged, stale: false, problem, repeated };
  }

  #finish(event: Event, press: Press | undefined) {
    if (!press) return;
    const control = this.#control(event);
    if (!control) return;
    const same = control === press.control && !press.stale && press.unchanged();
    if (same && !press.problem) return;
    if (!press.control && !control.capture()) return;
    this.#reject(event, control, press, same ? press.problem! : CHANGED);
  }

  #reject(event: Event, control: Control, press: Press, why: PressRefusal) {
    event.preventDefault();
    event.stopImmediatePropagation();
    if (why.reason === "away") {
      // At its edge, a list can fade out or have a header over it.
      this.#target(control, event).scrollIntoView({ block: "center" });
      // The page can scroll only so far. Then the rest is cut off.
      const left = this.#problem(control, event);
      if (left?.reason === "away") why = { ...left, reason: "covered" };
    }
    // A person who pressed twice meant the first press.
    if (why.reason === "changed" && press.repeated) return;
    this.#refuse(why);
  }

  readonly #handle = (event: Event) => {
    if (!event.isTrusted) return;
    if (event instanceof KeyboardEvent) {
      if (MOVING_KEYS.test(event.key)) this.#moved();
      // Enter submits on keydown. Space on a native button activates
      // on keyup. A standalone accessibility click needs no key event.
      const enter = event.key === "Enter";
      if (!enter && event.key !== " " && event.key !== "Spacebar") return;
      if (event.type === "keydown") {
        if (!event.repeat && !event.isComposing) {
          const keyTarget = event.composedPath()[0];
          const button = keyTarget instanceof HTMLButtonElement ||
            (keyTarget instanceof Element &&
              keyTarget.matches(spaceRoles)) ||
            (keyTarget instanceof HTMLInputElement &&
              ["button", "submit", "reset", "image", "checkbox", "radio"]
                .includes(keyTarget.type));
          // Some components forward the keydown and clear their input
          // before a keyup, even during a connection reset.
          const press = enter || button ? this.#begin(event) : undefined;
          if (press) {
            const problem = press.unchanged() ? press.problem : CHANGED;
            if (problem) {
              this.#reject(event, press.control!, press, problem);
              return;
            }
          }
          if (enter) return;
          this.#keyboard = press;
          this.#spaceDown = press ? event : undefined;
        }
      } else if (!enter) {
        this.#spaceDown = undefined;
        const press = this.#keyboard;
        this.#keyboard = undefined;
        this.#finish(event, press);
      }
    } else if (event.type === "click" && event instanceof MouseEvent) {
      if (!event.detail) {
        // Keyboard and accessibility clicks need no pointer origin.
        this.#finish(event, this.#begin(event));
        return;
      }
      const pointer = event instanceof PointerEvent ? event : undefined;
      const type = pointer?.pointerType || "mouse";
      const entry = this.#pointers.get(type);
      if (!entry || (pointer && entry.id !== pointer.pointerId)) return;
      this.#pointers.delete(type);
      this.#finish(event, entry.press);
    } else if (event instanceof PointerEvent && event.isPrimary) {
      const type = event.pointerType || "mouse";
      if (event.type === "pointercancel") {
        if (this.#pointers.get(type)?.id === event.pointerId) {
          this.#pointers.delete(type);
        }
      } else if (event.button === 0) {
        const press = this.#begin(event);
        // A drag out of an ordinary descendant can click its reviewed
        // ancestor. Keep that origin distinct from a standalone click.
        this.#pointers.set(type, {
          id: event.pointerId,
          press: press ?? { stale: true, unchanged: () => false },
        });
      }
    }
  };
}
