/** Types shared by the native list and its guest. */

/** One shared counter. */
export interface Item {
  /** Display name shared by any number of counters. */
  label: string;

  /** Number of increments across all tabs. */
  count: number;
}

/** The guest may select and increment rows in the list. */
export interface ListContract {
  /** Window of counters to display. */
  inputs: { items: Item[] };

  /** Both actions take a reference to the displayed row. */
  verbs: { bump: { item: Item }; select: { item: Item } };
}
