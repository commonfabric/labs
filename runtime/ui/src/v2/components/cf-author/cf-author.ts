/** Shows only the attribution derived from the bound value by the row renderer. */

import { css, html, LitElement } from "lit";

export class CFAuthor extends LitElement {
  static override styles = css`
    :host {
      overflow-wrap: anywhere;
    }
  `;

  static override properties = {
    value: { attribute: false },
  };

  declare value?: string;

  override render() {
    return html`<strong><bdi>${this.value ?? ""}</bdi></strong>`;
  }
}
