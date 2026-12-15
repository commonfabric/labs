/** The cell host's `<cf-iframe>` with its bindings selected at construction. */

import * as legacy from "../../core/legacy-iframe.ts";
import { RowCFIframe } from "./row.ts";
export * from "./row.ts";

/** Connects `<cf-iframe>` to the cell runtime. */
export class CFIframe extends RowCFIframe {
  /** Supplies the cell renderer's implementation for this instance. */
  protected override get legacy() {
    return legacy;
  }
}
