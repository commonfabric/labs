/** The cell host's `<cf-markdown>` with its bindings selected at construction. */

import * as legacy from "../../core/legacy-markdown.ts";
import { RowCFMarkdown } from "./row.ts";
export * from "./row.ts";

/** Connects `<cf-markdown>` to the cell runtime. */
export class CFMarkdown extends RowCFMarkdown {
  /** Supplies the cell renderer's implementation for this instance. */
  protected override get legacy() {
    return legacy;
  }
}
