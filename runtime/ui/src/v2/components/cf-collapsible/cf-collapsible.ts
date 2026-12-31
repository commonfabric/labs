import { forwardActivation } from "@commonfabric/ui-handles";
import { html, PropertyValues, unsafeCSS } from "lit";
import { classMap } from "lit/directives/class-map.js";
import { BaseElement } from "../../core/base-element.ts";
import { collapsibleStyles } from "./styles.ts";

/** What the browser itself presses with the keyboard. */
const native = "a[href],button,input,select,textarea,summary";

/** What can take the focus by itself. */
const focusable = native + ",[tabindex]";

/** What this element sets on a trigger while it is in the slot. */
const marks = ["aria-controls", "aria-disabled", "aria-expanded"];

/**
 * Returns whether a person can reach a control below `root` with Tab, also in
 * components. Adds each shadow root on the way to `roots`.
 */
function hasControl(root: Element | ShadowRoot, roots: Set<Node>): boolean {
  let found = false;
  const shadow = "shadowRoot" in root ? root.shadowRoot : null;
  if (shadow) {
    roots.add(shadow);
    found = hasControl(shadow, roots);
  }
  for (const element of root.querySelectorAll("*")) {
    const inner = !!element.shadowRoot && hasControl(element.shadowRoot, roots);
    if (element.shadowRoot) roots.add(element.shadowRoot);
    const own = element.matches(focusable) && !element.matches(":disabled") &&
      !element.matches('[tabindex^="-"]');
    found ||= (inner || own) && !element.closest("[hidden]");
  }
  return found;
}

/**
 * CFCollapsible - Single collapsible section with trigger and content
 *
 * @element cf-collapsible
 *
 * @attr {boolean} open - Whether the collapsible is open
 * @attr {boolean} disabled - Whether the collapsible is disabled
 *
 * @slot trigger - Clickable trigger element. One that cannot take the focus, such as a text, becomes a Tab stop. Enter
 *   and Space press it, also if it has a `tabindex` of its own.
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

  /** The triggers with the attributes of a trigger, and their own roles. */
  readonly #marked = new Map<HTMLElement, string | null>();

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
        <div
          class="content-wrapper"
          part="content-wrapper"
          ?inert="${!this.open}"
        >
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
      if (!this.#marked.has(element)) {
        this.#marked.set(element, element.getAttribute("role"));
      }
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
    const roots = new Set<Node>(triggers);
    for (const trigger of triggers) {
      const own = !this.#tabStops.has(trigger) && trigger.matches(focusable);
      // A component whose own control is disabled is a disabled control.
      const component = !!trigger.shadowRoot?.querySelector(focusable);
      if (hasControl(trigger, roots) || component || own) {
        this.#removeTabStop(trigger);
      } else this.#tabStops.add(trigger);
    }
    for (const [trigger, role] of this.#marked) {
      if (triggers.includes(trigger)) continue;
      this.#marked.delete(trigger);
      this.#removeTabStop(trigger);
      for (const name of marks) trigger.removeAttribute(name);
      if (role === null) trigger.removeAttribute("role");
      else trigger.setAttribute("role", role);
      trigger.style.cursor = "";
    }
    this.updateTriggerAttributes();
    // Last, so that it does not report the attributes set above.
    for (const root of roots) {
      this.#changes.observe(root, {
        attributeFilter: ["disabled", "hidden", "href", "tabindex"],
        childList: true,
        subtree: true,
      });
    }
  };

  #removeTabStop(trigger: HTMLElement): void {
    if (this.#tabStops.delete(trigger)) trigger.removeAttribute("tabindex");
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
      !(target instanceof HTMLElement) ||
      !target.hasAttribute("tabindex") || target.matches(native) ||
      !this.#triggerElements().includes(target) ||
      !["Enter", " ", "Spacebar"].includes(event.key)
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
