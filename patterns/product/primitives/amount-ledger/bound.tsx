/** Binds the ledger directly to its parent's collection. */

import { pattern, type Verb } from "@commonfabric/pattern-language";

import { type AmountEntry, type BoundInput, ledgerView } from "./main.tsx";

type Output = {
  name: string;
  entries: AmountEntry[];
  labels: string[];
  latestIndex: number;
  total: number;
  formattedTotal: string;
  remaining: number;
  overBudget: boolean;
  entryCount: number;
  addEntry: Verb<{ label: string; amount: number }>;
  removeEntry: Verb<{ entry: AmountEntry }>;
};

/** A ledger whose entries belong to the caller. */
export const BoundAmountLedger = pattern<BoundInput, Output>(ledgerView);

export default BoundAmountLedger;
