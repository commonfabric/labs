/**
 * Minimal base class for web components using Lit
 * Provides the emit() helper for consistent custom events
 */

import { componentHost, services } from "@commonfabric/ui-handles";
import {
  css,
  CSSResult,
  type CSSResultGroup,
  type CSSResultOrNative,
  LitElement,
  type PropertyDeclarations,
} from "lit";
import { variablesCSS } from "../styles/variables.ts";
import { DebugController } from "./debug-controller.ts";
import {
  shelfEdge,
  shelfInk,
  shelfLockImage,
  shelfTint,
} from "./shelf-look.ts";

// Set to `true` to render outlines everytime a
// LitElement renders.
const DEBUG_RENDERER = false;

/**
 * Hides a host carrying the `hidden` attribute. A component's own
 * `:host { display: ... }` rule otherwise outranks the browser's `[hidden]`
 * rule, which would leave `hidden` with no effect on it. An inline `display`
 * on the host still outranks this, as it does the browser's rule.
 * `hidden="until-found"` is left to the browser, which keeps such an element
 * laid out so that find-in-page and fragment navigation can reveal it.
 */
const hiddenHostStyles = css`
  :host([hidden]:not([hidden="until-found"])) {
    display: none;
  }
`;

/** What a marked field says of itself to assistive technology. */
const SHELF_MARK_DESCRIPTION = "Private, only you can see this";

/** The native controls a field component renders, which take the focus. */
const NATIVE_CONTROLS =
  'input:not([type="hidden"]), textarea, select, [contenteditable="true"]';

/** The id of the note a marked field adds for a control described by ids. */
const SHELF_MARK_NOTE_ID = "cf-shelf-mark-note";

/** Keeps the note out of sight and in the accessibility tree. */
const SHELF_MARK_NOTE_STYLE =
  "position:absolute;width:1px;height:1px;overflow:hidden;" +
  "clip-path:inset(50%);white-space:nowrap";

/**
 * The Shelf mark: the look of a Shelf on one field, for a host carrying the
 * `shelf-mark` attribute. The host takes the Shelf's tint and edge, a lock
 * sits at its trailing edge, and the words "Only you" show on its top edge
 * while the field holds focus.
 * The room for the lock is padding inside the host's own box, so that the
 * lock covers none of the field's text. The edge is an outline and the words
 * are laid over it, so neither takes room, and the host keeps its place and
 * its size among its neighbors whether or not it holds focus.
 * The lock and the words each say it, and no color carries it alone. The
 * words are given empty alternative text, so that the description the
 * element carries is the one thing assistive technology reads; they are
 * declared plainly first, for an engine that does not take alternative text.
 */
const shelfMarkHostStyles = css`
  :host([shelf-mark]) {
    position: relative;
    box-sizing: border-box;
    border-radius: var(
      --cf-shelf-radius,
      var(--cf-theme-border-radius, 0.5rem)
    );
    outline: 1px solid ${shelfEdge};
    background: ${shelfTint};
    padding-inline-end: var(--cf-shelf-mark-lock-space, 1.625rem);
  }

  :host([shelf-mark])::after {
    content: "";
    position: absolute;
    inset-inline-end: 0.4375rem;
    /* Level with the first line of a field taller than one line. */
    top: min(50%, 1rem);
    transform: translateY(-50%);
    inline-size: 0.8125rem;
    block-size: 0.8125rem;
    background: ${shelfInk};
    -webkit-mask: ${shelfLockImage} center / contain no-repeat;
    mask: ${shelfLockImage} center / contain no-repeat;
    pointer-events: none;
  }

  /* The words sit on the host's top edge, as the chip of a Shelf does, where
    they lie over the edge and the field's own padding and over no text. */
  :host([shelf-mark]:focus-within)::before {
    content: "Only you";
    content: "Only you" / "";
    position: absolute;
    z-index: 1;
    inset-inline-end: 0.375rem;
    top: 0;
    transform: translateY(-62%);
    padding: 0 0.375rem;
    border: 1px solid ${shelfEdge};
    border-radius: var(--cf-theme-border-radius-full, 999px);
    background:
      linear-gradient(${shelfTint}, ${shelfTint}),
      var(--cf-theme-color-surface, #fff);
    color: ${shelfInk};
    font-size: 0.625rem;
    font-weight: 500;
    line-height: 0.8125rem;
    white-space: nowrap;
    pointer-events: none;
  }
`;

export abstract class BaseElement extends LitElement {
  /** Exposes component subscriptions without putting services on a string property. */
  get [services]() {
    return componentHost(this);
  }

  static override properties: PropertyDeclarations = {
    shelfMark: { type: Boolean, attribute: "shelf-mark", reflect: true },
  };

  /**
   * Whether this element is a Shelf of its own, a single private field. The
   * renderer sets it only on an element whose bindings it holds to the
   * viewer's audience.
   */
  declare shelfMark: boolean;

  #_debugController = DEBUG_RENDERER ? new DebugController(this) : null;

  /** Whether the description the element carries is the one the mark set. */
  #describedByMark = false;

  /** The native controls whose description is the one the mark set. */
  #describedControls = new Set<Element>();

  /**
   * Observes `aria-description` beside the reactive properties, so that the
   * mark's description comes back when a description an author set is taken
   * away.
   */
  static override get observedAttributes(): string[] {
    return [...super.observedAttributes, "aria-description"];
  }

  constructor() {
    super();
    // A render can replace the native control or its attributes, so what the
    // mark says to it is set again after each one.
    this.addController({ hostUpdated: () => this.#describeControls() });
  }

  /**
   * Get base styles including CSS variables
   */
  static get baseStyles(): CSSResult {
    // Create CSS with variables for the host element
    const hostStyles = `:host { ${variablesCSS} }`;
    return css([hostStyles] as any);
  }

  /**
   * Dispatch a custom event with common defaults
   */
  protected emit<T = any>(
    eventName: string,
    detail?: T,
    options?: EventInit,
  ): boolean {
    const event = new CustomEvent(eventName, {
      detail,
      bubbles: true,
      composed: true,
      ...options,
    });
    return this.dispatchEvent(event);
  }

  /**
   * Adds `hiddenHostStyles` and the Shelf mark's styles to a component's own
   * styles. A component with no styles of its own takes neither: it gives its
   * host no display, so the browser's `[hidden]` rule already applies to it,
   * and it adopts no style sheet, so it can be constructed where there is no
   * document.
   */
  protected static override finalizeStyles(
    styles?: CSSResultGroup,
  ): Array<CSSResultOrNative> {
    const own = super.finalizeStyles(styles);
    return own.length === 0
      ? own
      : [...own, hiddenHostStyles, shelfMarkHostStyles];
  }

  /**
   * Describes the element as private while it carries the mark, unless it
   * already carries a description of its own.
   */
  override attributeChangedCallback(
    name: string,
    old: string | null,
    value: string | null,
  ): void {
    if (name !== "aria-description") {
      super.attributeChangedCallback(name, old, value);
    }
    if (name !== "shelf-mark" && name !== "aria-description") return;
    const marked = this.hasAttribute("shelf-mark");
    if (marked && !this.hasAttribute("aria-description")) {
      this.#describedByMark = true;
      this.setAttribute("aria-description", SHELF_MARK_DESCRIPTION);
    } else if (!marked && this.#describedByMark) {
      this.#describedByMark = false;
      if (this.getAttribute("aria-description") === SHELF_MARK_DESCRIPTION) {
        this.removeAttribute("aria-description");
      }
    }
    if (name === "shelf-mark") this.#describeControls();
  }

  /**
   * Describes each native control in the shadow root as private while the
   * element carries the mark, since the control and not the host is what
   * takes the focus. A control that names its description by id
   * (`aria-describedby`, which outranks `aria-description`) is given a note
   * in the shadow root to name as well; any other control with no description
   * of its own takes `aria-description`. Both are taken back with the mark.
   */
  #describeControls(): void {
    const root = this.shadowRoot;
    if (!root) return;
    const marked = this.hasAttribute("shelf-mark");
    let note = root.getElementById(SHELF_MARK_NOTE_ID);
    let noteUsed = false;
    for (const control of root.querySelectorAll(NATIVE_CONTROLS)) {
      const ids = (control.getAttribute("aria-describedby") ?? "")
        .split(/\s+/).filter((id) => id !== "" && id !== SHELF_MARK_NOTE_ID);
      if (marked && ids.length > 0) {
        if (!note) {
          note = document.createElement("span");
          note.id = SHELF_MARK_NOTE_ID;
          note.setAttribute("style", SHELF_MARK_NOTE_STYLE);
          note.textContent = SHELF_MARK_DESCRIPTION;
          root.append(note);
        }
        noteUsed = true;
        control.setAttribute(
          "aria-describedby",
          [...ids, SHELF_MARK_NOTE_ID].join(" "),
        );
      } else if (
        (control.getAttribute("aria-describedby") ?? "").split(/\s+/)
          .includes(SHELF_MARK_NOTE_ID)
      ) {
        if (ids.length > 0) {
          control.setAttribute("aria-describedby", ids.join(" "));
        } else control.removeAttribute("aria-describedby");
      }
      const byIds = marked && ids.length > 0;
      if (marked && !byIds && !control.hasAttribute("aria-description")) {
        control.setAttribute("aria-description", SHELF_MARK_DESCRIPTION);
        this.#describedControls.add(control);
      } else if (
        (!marked || byIds) && this.#describedControls.delete(control)
      ) {
        if (
          control.getAttribute("aria-description") === SHELF_MARK_DESCRIPTION
        ) {
          control.removeAttribute("aria-description");
        }
      }
    }
    if (note && !noteUsed) note.remove();
  }
}
