/** The cell host's `<cf-input>` with its bindings selected at construction. */

import { textField } from "../../core/legacy-fields.ts";
import { RowCFInput } from "./row.ts";
export * from "./row.ts";

/** Connects `<cf-input>` to the cell runtime. */
export class CFInput extends RowCFInput {
  /** Supplies the cell renderer's implementation for this instance. */
  protected override get createField() {
    return textField;
  }
}
