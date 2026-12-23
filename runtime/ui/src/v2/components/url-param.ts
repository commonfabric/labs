/** A value that the page's URL shares, for a compiled row template. */

import { LitElement } from "lit";

/**
 * Holds the value and draws nothing. The renderer reads and changes the URL.
 */
export class CFUrlParam extends LitElement {
  /** Name of the URL's parameter. */
  name = "";

  /** The value the pattern last displayed. */
  value = "";

  /** Leaves no gap in a parent that lays out its children. */
  override connectedCallback() {
    super.connectedCallback();
    this.hidden = true;
  }
}
