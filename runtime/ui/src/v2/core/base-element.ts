/**
 * Minimal base class for web components using Lit
 * Provides the emit() helper for consistent custom events
 */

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

/**
 * The Shelf mark: the look of a Shelf on one field, for a host carrying the
 * `shelf-mark` attribute. The surface is the Shelf's, a lock sits at the
 * trailing edge, and the words show under the field while it holds focus.
 * The lock and the words each say it, and no color carries it alone. Both
 * are given empty alternative text, so that the description the element
 * carries is the one thing assistive technology reads; each is declared
 * plainly first, for an engine that does not take alternative text.
 */
const shelfMarkHostStyles = css`
  :host([shelf-mark]) {
    position: relative;
    border-radius: var(
      --cf-shelf-radius,
      var(--cf-theme-border-radius, 0.5rem)
    );
    outline: 1px dashed var(
      --cf-shelf-border,
      var(--cf-theme-color-border, hsl(220, 14%, 80%))
    );
    outline-offset: 2px;
    background: var(
      --cf-shelf-surface,
      var(--cf-theme-color-surface, hsl(220, 20%, 97%))
    );
  }

  :host([shelf-mark])::after {
    content: "\\1F512";
    content: "\\1F512" / "";
    position: absolute;
    inset-inline-end: 0.5rem;
    top: 50%;
    transform: translateY(-50%);
    font-size: 0.75rem;
    line-height: 1;
    pointer-events: none;
  }

  :host([shelf-mark]:focus-within)::before {
    content: "Only you can see this";
    content: "Only you can see this" / "";
    position: absolute;
    inset-inline-start: 0;
    top: calc(100% + 4px);
    font-size: 0.75rem;
    line-height: 1.2;
    white-space: nowrap;
    pointer-events: none;
  }
`;

export abstract class BaseElement extends LitElement {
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
   * styles. A component with no styles of its own gives its host no display,
   * so the browser's `[hidden]` rule already applies to it, and it takes the
   * mark's styles alone.
   */
  protected static override finalizeStyles(
    styles?: CSSResultGroup,
  ): Array<CSSResultOrNative> {
    const own = super.finalizeStyles(styles);
    return own.length === 0
      ? [shelfMarkHostStyles]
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
    super.attributeChangedCallback(name, old, value);
    if (name !== "shelf-mark") return;
    if (value !== null && !this.hasAttribute("aria-description")) {
      this.setAttribute("aria-description", SHELF_MARK_DESCRIPTION);
      this.#describedByMark = true;
    } else if (value === null && this.#describedByMark) {
      this.#describedByMark = false;
      if (this.getAttribute("aria-description") === SHELF_MARK_DESCRIPTION) {
        this.removeAttribute("aria-description");
      }
    }
  }
}
