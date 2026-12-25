/** Binds the pattern's ordinary display values to outstanding gestures. */

import type { RenderEvent } from "./change.ts";
import type { DomElement, DomHost, DomNode } from "./dom.ts";

interface Display {
  readonly element: DomElement;
  readonly scope: () => object;
  readonly read: (name: string) => string | undefined;
}

interface Capture {
  readonly source: Display;
  readonly output: Display;
  readonly group: string;
  readonly text: string;
  readonly pressed: Map<Display, string>;
}

interface Preview extends Capture {
  conflict: boolean;
  restore?: () => void;
}

// An output cannot inherit a component's clearance or control behavior.
const containers = new Set([
  "main",
  "div",
  "section",
  "article",
  "aside",
  "footer",
  "header",
  "p",
  "span",
  "ul",
  "ol",
  "li",
]);

/**
 * A submitted gesture may temporarily show the pattern's alternate text
 * and pressed states. Restore the same nodes before every renderer batch
 * so the next receipt or refusal reveals the latest confirmed values.
 */
export class PendingDisplays {
  readonly #document: DomHost;
  readonly #root: DomNode;
  readonly #controls = new Map<DomElement, Display>();
  readonly #outputs = new Set<Display>();
  readonly #origins = new WeakMap<RenderEvent, Capture>();
  readonly #pending = new Map<RenderEvent | string, Preview>();
  readonly #changed: () => void;

  /** Calls `changed` when what `shows` returns can be different. */
  constructor(document: DomHost, root: DomNode, changed: () => void) {
    this.#document = document;
    this.#root = root;
    this.#changed = changed;
  }

  /** Limits matching to one mounted pattern, including its lists and regions. */
  bind(
    element: DomElement,
    scope: () => object,
    output: boolean,
    read: Display["read"],
  ) {
    const entry = { element, scope, read };
    if (output) this.#outputs.add(entry);
    else this.#controls.set(element, entry);
    return () => {
      this.#outputs.delete(entry);
      this.#controls.delete(element);
      for (const [id, p] of this.#pending) {
        if (p.source === entry || p.output === entry) {
          p.restore?.();
          this.#pending.delete(id);
        }
      }
    };
  }

  /**
   * Captures checked hole values before a review can outlive the gesture, and
   * returns whether the control supplies a display.
   */
  capture(event: RenderEvent, element: DomElement) {
    const source = this.#controls.get(element);
    if (!source || !this.#ordinary(element)) return false;
    const group = source.read("data-pending-group");
    const text = source.read("data-pending-text");
    if (!group || text === undefined) return false;
    const scope = source.scope();
    const outputs = [...this.#outputs].filter((o) =>
      o.scope() === scope &&
      o.read("data-pending-output") === group
    );
    if (outputs.length !== 1 || !this.#ordinary(outputs[0].element)) {
      return false;
    }
    const pressed = new Map<Display, string>();
    for (const control of this.#controls.values()) {
      if (
        control.scope() !== scope ||
        control.read("data-pending-group") !== group ||
        !control.read("aria-pressed") || !this.#ordinary(control.element)
      ) continue;
      const state = control.read(
        control === source ? "data-pending-pressed" : "data-pending-rest",
      );
      if (state === "true" || state === "false") pressed.set(control, state);
    }
    this.#origins.set(event, {
      source,
      output: outputs[0],
      group,
      text,
      pressed,
    });
    return true;
  }

  /**
   * Captures the values again when the turn of a gesture comes. The earlier
   * gestures can have changed them, for example the text of a field.
   */
  renew(event: RenderEvent) {
    const origin = this.#origins.get(event);
    if (origin && !this.capture(event, origin.source.element)) {
      this.#origins.delete(event);
    }
  }

  /**
   * Shows a dispatched gesture and adopts its event ID when the core replies.
   */
  start(event: RenderEvent, id?: string) {
    this.#start(event, id);
    this.#changed();
  }

  /** Whether the page shows the display of a gesture or an event now. */
  shows(key: RenderEvent | string) {
    return !!this.#pending.get(key)?.restore;
  }

  #start(event: RenderEvent, id?: string) {
    const capture = this.#origins.get(event);
    if (!capture) return;
    const early = this.#pending.get(event);
    if (
      !this.#matches(capture) ||
      capture.source.read("data-pending-text") !== capture.text
    ) {
      return this.discard(event);
    }
    if (early) {
      this.#pending.delete(event);
      this.#pending.set(id ?? event, early);
      return;
    }
    const preview: Preview = { ...capture, conflict: false };
    // Two gestures from one confirmed state may compose differently.
    // Keep both IDs until settlement so a third cannot revive the preview.
    for (const other of this.#pending.values()) {
      if (other.output !== capture.output) continue;
      // A gesture the core declines must leave the first preview intact.
      if (id === undefined) return;
      other.restore?.();
      other.restore = undefined;
      other.conflict = preview.conflict = true;
    }
    this.#pending.set(id ?? event, preview);
    if (!preview.conflict) preview.restore = this.#paint(preview);
  }

  /** Restores the display when a dispatch produces no event. */
  discard(event: RenderEvent) {
    this.#pending.get(event)?.restore?.();
    this.#pending.delete(event);
    this.#changed();
  }

  /** Drops matching events and any dispatch still awaiting its owner. */
  clear(matches: (id: string) => boolean = () => true) {
    for (const [id, preview] of this.#pending) {
      // Until the worker identifies the subscription, any retiring view
      // could own this display. A surviving event can start it again by ID.
      if (typeof id === "string" && !matches(id)) continue;
      preview.restore?.();
      this.#pending.delete(id);
    }
    this.#changed();
  }

  /** Gives an incoming batch the unmodified rendered nodes. */
  suspend() {
    for (const preview of this.#pending.values()) {
      preview.restore?.();
      preview.restore = undefined;
    }
  }

  /** Keep a submitted draft separate from a newer edit in its control. */
  resume() {
    for (const [id, p] of this.#pending) {
      if (!this.#matches(p)) this.#pending.delete(id);
      else if (
        !p.conflict &&
        (!p.pressed.size || p.source.read("data-pending-text") === p.text)
      ) {
        p.restore = this.#paint(p);
      }
    }
    this.#changed();
  }

  #ordinary(element: DomElement) {
    let node = element.parentNode;
    while (node && node !== this.#root) {
      if (node.nodeType !== 1) return false;
      const parent = node as DomElement;
      if (
        !containers.has(parent.localName) ||
        parent.getAttribute("data-ui-pattern") !== null ||
        parent.getAttribute("data-ui-event-integrity") !== null ||
        parent.getAttribute("role") !== null
      ) return false;
      node = node.parentNode;
    }
    return node === this.#root;
  }

  #matches(p: Capture) {
    return this.#controls.get(p.source.element) === p.source &&
      this.#outputs.has(p.output) &&
      this.#ordinary(p.source.element) &&
      p.source.read("data-pending-text") !== undefined &&
      p.source.read("data-pending-group") === p.group &&
      p.output.read("data-pending-output") === p.group &&
      p.source.scope() === p.output.scope() && this.#ordinary(p.output.element);
  }

  #paint({ source, output, group, text, pressed }: Capture) {
    const target = output.element;
    const original = target.childNodes[0];
    const node = original ?? this.#document.createTextNode("");
    const saved = node.textContent;
    if (!original) target.insertBefore(node, null);
    node.textContent = text;
    target.setAttribute("aria-busy", "true");
    const restore = new Map<DomElement, string>();
    for (const [control, state] of pressed) {
      const { element } = control;
      const current = control.read("aria-pressed");
      if (
        this.#controls.get(element) !== control ||
        !this.#ordinary(element) ||
        control.scope() !== output.scope() ||
        control.read(
            control === source ? "data-pending-pressed" : "data-pending-rest",
          ) !== state ||
        control.read("data-pending-group") !== group ||
        (current !== "true" && current !== "false")
      ) continue;
      restore.set(element, current);
      element.setAttribute("aria-pressed", state);
    }
    return () => {
      if (original) node.textContent = saved;
      else if (node.parentNode === target) target.removeChild(node);
      target.removeAttribute("aria-busy");
      for (const [element, value] of restore) {
        element.setAttribute("aria-pressed", value);
      }
    };
  }
}
