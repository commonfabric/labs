/** The cell host's `<cf-textarea>` with its bindings selected at construction. */

import { textField } from "../../core/legacy-fields.ts";
import { RowCFTextarea } from "./row.ts";
export * from "./row.ts";

/** Connects `<cf-textarea>` to the cell runtime. */
export class CFTextarea extends RowCFTextarea {
  /** Supplies the cell renderer's implementation for this instance. */
  protected override get createField() {
    return textField;
  }
}
