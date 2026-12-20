/** Reads the caller's collections by reference. */

import { pattern, type Verb } from "@commonfabric/pattern-language";

import { type BoundInput, comparisonView } from "./main.tsx";

type Output = {
  name: string;
  rows: {
    category: string;
    budgetNames: string;
    budget: number;
    actual: number;
    delta: number;
    matchedVia: string;
  }[];
  unmatchedBudgets: string[];
  unmatchedSpend: string[];
  totalBudget: number;
  totalActual: number;
  overCount: number;
  replaceSpend: Verb<{ spend: { category: string; total: number }[] }>;
};

/** Displays the live data supplied by a containing pattern. */
export const BoundBudgetVsActual = pattern<BoundInput, Output>(comparisonView);

export default BoundBudgetVsActual;
