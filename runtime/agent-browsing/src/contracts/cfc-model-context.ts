/** The private label paired with resumable model history. */
import type { CfcConfClause, IFCLabel } from "../labels.ts";

export interface HarnessCfcModelContext {
  type: "cf-harness.cfc-model-context";
  version: 1;
  updatedAt: string;
  label: IFCLabel & { confidentiality: CfcConfClause[] };
  observations: readonly unknown[];
}
