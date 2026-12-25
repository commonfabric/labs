import { css, html } from "lit";

import { BaseElement } from "../../core/base-element.ts";

/**
 * The centered, muted placeholder of a compiled view. It takes the message and
 * the slots of `CFEmptyState`, in one element of layout.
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
      <slot name="icon"></slot>
      <div><slot>${this.message}</slot></div>
      <slot name="action"></slot>
    `;
  }
}
