import { css, html } from "lit";

import { BaseElement } from "../../core/base-element.ts";

/**
 * The centered, muted placeholder of a compiled view, with the message and the
 * slots of `CFEmptyState`. It has no parts and no variables for its own style,
 * which would add 1,800 bytes to the script of every page.
 */
export class RowCFEmptyState extends BaseElement {
  /** @inheritDoc */
  static override styles = [
    BaseElement.baseStyles,
    css`
      :host {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: var(--cf-spacing-3, 0.75rem);
        padding: var(--cf-spacing-8, 2rem);
        text-align: center;
        color: var(--cf-theme-color-text-muted, #94979e);
        font-size: var(--cf-font-body-size, 0.875rem);
      }

      [name="icon"] {
        font-size: var(--cf-font-size-2xl, 1.5rem);
      }

      :host([hidden]) {
        display: none;
      }
    `,
  ];

  /** @inheritDoc */
  static override properties = { message: { type: String } };

  /** Placeholder text, unless the default slot has content. */
  declare message: string;

  /** @inheritDoc */
  override render() {
    return html`
      <slot name="icon" aria-hidden="true"></slot>
      <div><slot>${this.message}</slot></div>
      <slot name="action"></slot>
    `;
  }
}
