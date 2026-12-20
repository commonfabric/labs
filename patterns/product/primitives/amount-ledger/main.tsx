/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Sums whole currency units after rounding each entry to the nearest cent. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

/** An expense with an identity independent of its label and amount. */
export interface AmountEntry {
  label: string;
  amount: number;
}

/** Shared ledger inputs and the current session's entry form. */
type Settings = {
  budget: Default<number, 0>;
  label: Default<string, "Expenses">;
  currencySymbol: Default<string, "$">;
  draftLabel: PerSession<Default<string, "">>;
  draftAmount: PerSession<Default<string, "">>;
  lastAdded: PerSession<AmountEntry | undefined>;
};

/** A host supplies the collection that the handlers edit. */
export type BoundInput = Settings & { entries: AmountEntry[] };

/** A standalone ledger can start empty. */
export type AmountLedgerInput = Settings & {
  entries: Default<AmountEntry[], []>;
};

function cents(amount: number): number {
  return Math.round((amount || 0) * 100);
}

function money(symbol: string, amount: number): string {
  const value = Math.abs(cents(amount));
  const pennies = value % 100;
  return `${symbol}${amount < 0 ? "-" : ""}${Math.floor(value / 100)}.${
    pennies < 10 ? "0" : ""
  }${pennies}`;
}

const add = handler<{ label: string; amount: number }, BoundInput>((e, s) => {
  const label = e.label.trim();
  if (label === "") return;
  s.entries.push({ label, amount: cents(e.amount) / 100 });
  s.lastAdded = s.entries.at(-1);
});

const remove = handler<{ entry: AmountEntry }, BoundInput>(({ entry }, s) => {
  if (s.entries.includes(entry)) s.entries.remove(entry);
});

const updateLabel = handler<{ value: string }, BoundInput>((e, s) => {
  s.draftLabel = e.value;
});

const updateAmount = handler<{ value: string }, BoundInput>((e, s) => {
  s.draftAmount = e.value;
});

const submit = handler<void, BoundInput>((_, s) => {
  const label = s.draftLabel.trim();
  if (label !== "") {
    s.entries.push({ label, amount: cents(Number(s.draftAmount)) / 100 });
    s.lastAdded = s.entries.at(-1);
  }
  s.draftLabel = "";
  s.draftAmount = "";
});

/** Shows the running total, budget balance and this session's latest addition. */
export function ledgerView(s: PatternState<AmountLedgerInput>) {
  const totalCents = s.entries.reduce((sum, row) => sum + cents(row.amount), 0);
  const total = totalCents / 100;
  const formattedTotal = money(s.currencySymbol, total);
  const hasBudget = s.budget !== 0;
  const remaining = hasBudget ? (cents(s.budget) - cents(total)) / 100 : 0;
  const overBudget = hasBudget && remaining < 0;
  const entryCount = s.entries.length;
  const removeEntry = remove(s);
  const latest = s.lastAdded;
  return {
    name: `${s.label}: ${formattedTotal}`,
    entries: s.entries,
    total,
    formattedTotal,
    remaining,
    overBudget,
    entryCount,
    labels: s.entries.map((entry) => entry.label),
    latestIndex: latest === undefined ? -1 : s.entries.indexOf(latest),
    addEntry: add(s),
    removeEntry,
    [UI]: (
      <section style="display:grid;gap:0.75rem;padding:0.75rem">
        <h3>{s.label}</h3>
        {s.entries.map((entry) => (
          <div style="display:flex;gap:0.5rem;align-items:center">
            <span style="flex:1" title={entry === latest ? "Last added" : ""}>
              {entry.label}
            </span>
            <span role="note">
              {money(s.currencySymbol, cents(entry.amount) / 100)}
            </span>
            <button
              type="button"
              aria-label={`Remove ${
                s.entries.indexOf(entry) + 1
              }: ${entry.label}`}
              onClick={() => removeEntry({ entry })}
            >
              Remove
            </button>
          </div>
        ))}
        {entryCount === 0 && <p>No entries yet.</p>}
        <strong role="status">{`Total ${formattedTotal}`}</strong>
        {hasBudget && (
          <p role="status">
            {`${overBudget ? "Over budget by" : "Left"} ${
              money(s.currencySymbol, Math.abs(remaining))
            }`}
          </p>
        )}
        <div style="display:flex;gap:0.5rem">
          <input
            aria-label="Label"
            placeholder="What was it for?"
            value={s.draftLabel}
            onChange={updateLabel(s)}
          />
          <input
            aria-label="Amount"
            type="number"
            placeholder="0.00"
            value={s.draftAmount}
            onChange={updateAmount(s)}
          />
          <button type="button" onClick={submit(s)}>Add</button>
        </div>
      </section>
    ),
  };
}

/** Creates an independently stored ledger. */
export const AmountLedger = pattern(ledgerView);

export default AmountLedger;
