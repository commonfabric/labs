/** The cell host's `<cf-avatar>` with its bindings selected at construction. */

import { blobReferenceOf } from "@commonfabric/runner/blob-record";
import "../cf-image/index.ts";
import { RowCFAvatar } from "./row.ts";
export * from "./row.ts";

/** Connects `<cf-avatar>` to the cell runtime. */
export class CFAvatar extends RowCFAvatar {
  /** Resolves the image through the cell host. */
  protected override get imageReference() {
    return blobReferenceOf(this.blob);
  }
}
