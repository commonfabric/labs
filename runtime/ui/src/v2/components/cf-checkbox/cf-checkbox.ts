/** The cell host's `<cf-checkbox>` with its bindings selected at construction. */

import { checkField } from "../../core/legacy-fields.ts";
import { RowCFCheckbox } from "./row.ts";
export * from "./row.ts";

/** Connects `<cf-checkbox>` to the cell runtime. */
export class CFCheckbox extends RowCFCheckbox {
  /** Supplies the cell renderer's implementation for this instance. */
  protected override get createField() {
    return checkField;
  }
}
