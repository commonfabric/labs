import { forwardActivation } from "@commonfabric/ui-handles";
import { html, PropertyValues, unsafeCSS } from "lit";
import { classMap } from "lit/directives/class-map.js";
import { BaseElement } from "../../core/base-element.ts";
import { collapsibleStyles } from "./styles.ts";

/** What takes the focus by itself, unless it is out of the Tab order. */
const focusable = "a[href],button,input,select,textarea,summary,[tabindex]";

/**
 * CFCollapsible - Single collapsible section with trigger and content
 *
 * @element cf-collapsible
 *
 * @attr {boolean} open - Whether the collapsible is open
 * @attr {boolean} disabled - Whether the collapsible is disabled
 *
 * @slot trigger - Clickable trigger element. One that cannot take the focus, such as a text, becomes a Tab stop that
 *   Enter and Space press.
 * @slot - Default slot for collapsible content
 *
 * @fires cf-toggle - Fired on open/close with detail: { open }
 *
 * @example
 * <cf-collapsible>
 *   <button slot="trigger">Click to expand</button>
 *   <div>Hidden content revealed here</div>
 * </cf-collapsible>
 */
export class CFCollapsible extends BaseElement {
  static override properties = {
    open: { type: Boolean, reflect: true },
    disabled: { type: Boolean, reflect: true },
  };
  static override styles = unsafeCSS(collapsibleStyles);

  declare open: boolean;
  declare disabled: boolean;

  private _triggerSlot: HTMLSlotElement | null = null;
  private _triggerWrapperEl: HTMLElement | null = null;
  /** The triggers that take the focus only because this element lets them. */
  readonly #tabStops = new Set<HTMLElement>();
  /** Reports a control that appears in a trigger or goes away. */
  readonly #changes = new MutationObserver(() => this.#findTabStops());

  constructor() {
    super();
    this.open = false;
    this.disabled = false;
  }

  get triggerSlot(): HTMLSlotElement | null {
    if (!this._triggerSlot) {
      this._triggerSlot = this.shadowRoot?.querySelector(
        'slot[name="trigger"]',
      ) as HTMLSlotElement | null;
    }
    return this._triggerSlot;
  }

  get triggerWrapperEl(): HTMLElement | null {
    if (!this._triggerWrapperEl) {
      this._triggerWrapperEl = this.shadowRoot?.querySelector(
        ".trigger-wrapper",
      ) as HTMLElement | null;
    }
    return this._triggerWrapperEl;
  }

  override connectedCallback() {
    super.connectedCallback();
    // Set up event delegation for trigger clicks
    this.addEventListener("click", this.handleClick);
    this.addEventListener("keydown", this.#handleKeydown);
    if (this.hasUpdated) this.setupTriggerHandlers();
  }

  override disconnectedCallback() {
    super.disconnectedCallback();
    this.removeEventListener("click", this.handleClick);
    this.removeEventListener("keydown", this.#handleKeydown);
    this.#changes.disconnect();
  }

  override firstUpdated() {
    this.setupTriggerHandlers();
  }

  override updated(changedProperties: PropertyValues) {
    if (changedProperties.has("open")) {
      this.updateTriggerAttributes();
    }
    if (changedProperties.has("disabled")) {
      this.updateTriggerAttributes();
    }
  }

  override render() {
    const classes = {
      collapsible: true,
      open: this.open,
      disabled: this.disabled,
    };

    return html`
      <div class="${classMap(classes)}" part="base">
        <div class="trigger-wrapper" part="trigger-wrapper">
          <slot name="trigger" @slotchange="${this.handleSlotChange}"></slot>
          <div class="indicator" part="indicator" aria-hidden="true"></div>
        </div>
        <div class="content-wrapper" part="content-wrapper">
          <div class="content" part="content">
            <div class="body"><slot></slot></div>
          </div>
        </div>
      </div>
    `;
  }

  private handleSlotChange = () => {
    this.setupTriggerHandlers();
  };

  private setupTriggerHandlers(): void {
    for (const element of this.#triggerElements()) {
      element.setAttribute("role", "button");
      element.setAttribute("aria-controls", "collapsible-content");
    }
    this.#findTabStops();
  }

  /**
   * Lets each trigger without a control of its own take the focus, and takes
   * that back once a control appears in it or it leaves the slot.
   */
  #findTabStops = (): void => {
    this.#changes.disconnect();
    const triggers = this.#triggerElements();
    for (const trigger of triggers) {
      const own = !this.#tabStops.has(trigger) && trigger.matches(focusable);
      if (this.#hasControl(trigger) || own) this.#removeTabStop(trigger);
      else this.#tabStops.add(trigger);
    }
    for (const trigger of this.#tabStops) {
      if (!triggers.includes(trigger)) {
        this.#removeTabStop(trigger);
        for (const name of ["role", "aria-expanded", "aria-controls"]) {
          trigger.removeAttribute(name);
        }
      }
    }
    this.updateTriggerAttributes();
  };

  #removeTabStop(trigger: HTMLElement): void {
    if (this.#tabStops.delete(trigger)) trigger.removeAttribute("tabindex");
  }

  /** Looks for a control below `root`, also in components, and watches it. */
  #hasControl(root: Element | ShadowRoot): boolean {
    this.#changes.observe(root, { childList: true, subtree: true });
    let found = false;
    const shadow = "shadowRoot" in root ? root.shadowRoot : null;
    if (shadow) found = this.#hasControl(shadow);
    for (const element of root.querySelectorAll("*")) {
      if (element.matches(focusable)) found = true;
      if (element.shadowRoot && this.#hasControl(element.shadowRoot)) {
        found = true;
      }
    }
    return found;
  }

  private updateTriggerAttributes(): void {
    for (const element of this.#triggerElements()) {
      element.setAttribute("aria-expanded", String(this.open));
      if (this.disabled) {
        element.setAttribute("aria-disabled", "true");
      } else {
        element.removeAttribute("aria-disabled");
      }
      element.style.cursor = this.disabled ? "not-allowed" : "pointer";
      if (this.#tabStops.has(element)) {
        element.tabIndex = this.disabled ? -1 : 0;
      }
    }
  }

  private handleClick = (event: Event): void => {
    if (this.disabled) return;
    // A click on a slotted trigger, or on the wrapper around the trigger slot
    // and the indicator.
    const path = event.composedPath();
    const wrapper = this.triggerWrapperEl;
    const triggers = this.triggerSlot?.assignedElements() ?? [];
    if (
      triggers.some((trigger) => path.includes(trigger)) ||
      (wrapper !== null && path.includes(wrapper))
    ) {
      event.preventDefault();
      this.toggle();
    }
  };

  #handleKeydown = (event: KeyboardEvent): void => {
    // A key in a component inside the trigger has that component as `target`.
    const [target] = event.composedPath();
    if (
      event.defaultPrevented || this.disabled ||
      !(target instanceof HTMLElement) || !this.#tabStops.has(target) ||
      !["Enter", " "].includes(event.key)
    ) return;
    event.preventDefault();
    // A held key presses once.
    if (event.repeat) return;
    forwardActivation(
      target,
      event,
      new MouseEvent("click", {
        bubbles: true,
        cancelable: true,
        composed: true,
      }),
    );
  };

  /**
   * Toggle the open state
   */
  toggle(): void {
    if (this.disabled) return;

    this.open = !this.open;

    // Emit toggle event
    this.emit("cf-toggle", {
      open: this.open,
    });
  }

  /**
   * Open the collapsible
   */
  expand(): void {
    if (!this.open && !this.disabled) {
      this.open = true;
      this.emit("cf-toggle", {
        open: true,
      });
    }
  }

  /**
   * Close the collapsible
   */
  collapse(): void {
    if (this.open && !this.disabled) {
      this.open = false;
      this.emit("cf-toggle", {
        open: false,
      });
    }
  }

  /** The slotted triggers that are HTML elements, which carry a style. */
  #triggerElements(): HTMLElement[] {
    return (this.triggerSlot?.assignedElements() ?? []).filter(
      (element): element is HTMLElement => element instanceof HTMLElement,
    );
  }
}
