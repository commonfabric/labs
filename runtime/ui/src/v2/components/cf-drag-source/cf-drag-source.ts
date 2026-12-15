/** The cell host's `<cf-drag-source>` with its bindings selected at construction. */

import { createDragPreview } from "../../core/drag-state.ts";
import { RowCFDragSource } from "./row.ts";
export * from "./row.ts";

/** Connects `<cf-drag-source>` to the cell runtime. */
export class CFDragSource extends RowCFDragSource {
  /** Supplies the cell renderer's implementation for this instance. */
  protected override get preview() {
    return createDragPreview;
  }
}
