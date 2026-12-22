/** Another space's view stays outside the pattern. A trusted shell draws it. */

import { css, html, LitElement } from "lit";

/** Holds the shell's view of another space as light children. */
export class CFSpaceView extends LitElement {
  static override styles = css`
    :host {
      display: block;
    }
  `;

  override render() {
    return html`
      <slot></slot>
    `;
  }
}
