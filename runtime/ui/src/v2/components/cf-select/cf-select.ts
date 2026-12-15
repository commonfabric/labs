/** The cell host's `<cf-select>` with its bindings selected at construction. */

import { selectField } from "../../core/legacy-fields.ts";
import { RowCFSelect } from "./row.ts";
export * from "./row.ts";

/** Connects `<cf-select>` to the cell runtime. */
export class CFSelect extends RowCFSelect {
  /** Supplies the cell renderer's implementation for this instance. */
  protected override get createField() {
    return selectField;
  }
}
