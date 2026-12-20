/** Reads the caller's collections by reference. */

import { pattern, type Verb } from "@commonfabric/pattern-language";

import {
  type BoundInput,
  spendingView,
  type TransactionValue,
} from "./main.tsx";

type Output = {
  name: string;
  categories: { category: string; total: number; count: number }[];
  categoryCount: number;
  grandTotal: number;
  currency: string;
  errorMessage: string;
  setIncome: Verb<{ include: boolean }>;
  replaceRows: Verb<{ rows: TransactionValue[] }>;
};

/** Displays the live data supplied by a containing pattern. */
export const BoundSpendByCategory = pattern<BoundInput, Output>(spendingView);

export default BoundSpendByCategory;
