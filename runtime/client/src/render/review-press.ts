/** Binds a direct browser activation to the reviewed control at press time. */

import type { DomContainer, DomElement } from "./dom.ts";
import { type Unseen, unseen } from "./visible.ts";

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

type Capture = () => (() => boolean | undefined) | undefined;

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
}

interface Control {
  readonly element: Element;
  readonly eventType: string;
  readonly capture: Capture;
  readonly disclosed: () => Disclosed;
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
  unchanged: () => boolean | undefined;
  stale: boolean;

  /** Why the press did not count from the start. */
  readonly problem?: PressRefusal;
}

const events = ["pointerdown", "pointercancel", "click", "keydown", "keyup"];

/** The parts of a component that a person presses, or types into. */
const PRESSED =
  "button, cf-button, [role=button], input, textarea, [contenteditable]";

/**
 * A click or a Space release can follow a remote paint. Check in capture
 * phase so a component can keep its draft when the gesture is refused.
 */
export class ReviewPresses {
  static readonly #roots = new WeakSet<object>();
  readonly #controls = new Map<EventTarget, Control>();
  readonly #root: DomContainer;
  readonly #onPress?: () => void;
  readonly #refuse: (refusal: PressRefusal) => void;

  /** Whether the document has a layout, as every document of a browser has. */
  readonly #hasLayout: boolean;

  // Each input device type has at most one primary pointer.
  readonly #pointers = new Map<string, { id: number; press: Press }>();
  #keyboard?: Press;
  #spaceDown?: KeyboardEvent;

  /** A component can forward a trusted activation during keydown itself. */
  activated() {
    if (this.#spaceDown && this.#spaceDown.eventPhase !== Event.NONE) {
      this.#keyboard = undefined;
      this.#spaceDown = undefined;
    }
  }

  constructor(
    root: DomContainer,
    refuse: (refusal: PressRefusal) => void,
    onPress?: () => void,
  ) {
    this.#onPress = onPress;
    this.#root = root;
    ReviewPresses.#roots.add(root);
    this.#refuse = refuse;
    this.#hasLayout = "elementsFromPoint" in document;
    for (const type of events) root.addEventListener(type, this.#handle, true);
  }

  /** Registers the binding for one lifetime of a mounted control. */
  bind(
    element: Element,
    eventType: string,
    capture: Capture,
    disclosed: () => Disclosed,
  ) {
    const control = { element, eventType, capture, disclosed };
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

  /** Once the disclosure changes, restoring its old text cannot revive the press. */
  validate() {
    if (!this.#keyboard && !this.#pointers.size) return;
    for (const press of this.#pending()) {
      if (!press.stale && press.unchanged() === false) this.#invalidate(press);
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
    ReviewPresses.#roots.delete(this.#root);
    for (const type of events) {
      this.#root.removeEventListener(type, this.#handle, true);
    }
    this.#pointers.clear();
    this.#spaceDown = undefined;
    this.#keyboard = undefined;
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
        const root = target.shadowRoot;
        const inside = root
          ? event.composedPath().filter((node): node is Element =>
            node instanceof Element && node.getRootNode() === root
          )
          : [];
        // A component marks its own controls that send nothing.
        if (inside.some((node) => node.hasAttribute("data-local"))) return;
        if (event instanceof KeyboardEvent && sendsText(binding, event)) {
          return binding;
        }
        if (
          inside.some((node) =>
            node.matches("button, cf-button, [role=button], input[type=submit]")
          )
        ) return binding;
        return;
      }
    }
  }

  #begin(event: Event): Press | undefined {
    // An inline view also sends the press through its parent's capture
    // listener. Only the innermost view dismisses its message.
    if (this.#onPress) {
      const view = event.composedPath().find((node) =>
        ReviewPresses.#roots.has(node)
      );
      if (Object.is(view, this.#root)) this.#onPress();
    }
    const control = this.#control(event);
    const unchanged = control?.capture();
    if (!control || !unchanged) return;
    if (!this.#hasLayout) return { control, unchanged, stale: false };
    const problem = this.#problem(control, event);
    // A host can rename someone without a delivery from the template.
    const displays = [...control.element.querySelectorAll("cf-access")].map(
      (act) => act.shadowRoot?.querySelector("article"),
    );
    return {
      control,
      unchanged: () =>
        unchanged() && displays.every((display) => display?.isConnected),
      stale: false,
      problem,
    };
  }

  #finish(event: Event, press: Press | undefined) {
    if (!press) return;
    const control = this.#control(event);
    if (!control) return;
    const same = control === press.control && !press.stale && press.unchanged();
    if (same && !press.problem) return;
    if (!press.control && !control.capture()) return;
    this.#reject(event, control, same ? press.problem! : CHANGED);
  }

  #reject(event: Event, control: Control, why: PressRefusal) {
    event.preventDefault();
    event.stopImmediatePropagation();
    if (why.reason === "away") {
      // At its edge, a list can fade out or have a header over it.
      this.#target(control, event).scrollIntoView({ block: "center" });
      // The page can scroll only so far. Then the rest is cut off.
      const left = this.#problem(control, event);
      if (left?.reason === "away") why = { ...left, reason: "covered" };
    }
    this.#refuse(why);
  }

  readonly #handle = (event: Event) => {
    if (!event.isTrusted) return;
    if (event instanceof KeyboardEvent) {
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
              this.#reject(event, press.control!, problem);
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
