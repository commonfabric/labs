/** Binds the checklist to a collection owned by its parent. */

import { pattern, type Verb } from "@commonfabric/pattern-language";

import { type BoundInput, type CheckItem, checklistView } from "./main.tsx";

type Output = {
  quantities: number[];
  completed: boolean[];
  editing: CheckItem[];
  name: string;
  items: CheckItem[];
  titles: string[];
  remainingCount: number;
  completedCount: number;
  summary: string;
  addItem: Verb<{ title: string; quantity?: number }>;
  toggleItem: Verb<{ item: CheckItem }>;
  removeItem: Verb<{ item: CheckItem }>;
  clearCompleted: Verb<void>;
};

/** Edits the supplied rows in place. */
export const BoundCheckList = pattern<BoundInput, Output>(checklistView);

export default BoundCheckList;
