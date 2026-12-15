/** A proposal becomes interactive only when mounted by a trusted shell. */

import { html, LitElement } from "lit";

/** Keeps the action button separate from pattern-authored children. */
export class CFSpaceAct extends LitElement {
  static override properties = {
    active: { attribute: false },
    act: { attribute: false },
  };

  declare active: boolean;
  declare act: string;

  override render() {
    if (!this.active) return null;
    return html`<button type="button">${this.act}…</button>`;
  }
}
