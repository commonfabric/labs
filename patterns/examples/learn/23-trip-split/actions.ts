/** What the page stores, and the handlers that change it. */

import {
  type Default,
  handler,
  type PerSession,
  type Principal,
} from "@commonfabric/pattern-language";

import type { People, Person } from "../people.ts";
import { centsIn } from "./money.ts";
import {
  type Absence,
  balances,
  type Debt,
  type Expense,
  owed,
  type Payment,
  settle,
  type Transfer,
} from "./settle.ts";

/** Everything that the page stores, and the drafts of each tab. */
export interface State extends People {
  expenses: Default<Expense[], [
    { title: "Cabin by the lake, two nights"; icon: "🛖"; cents: 31800 },
    { title: "Groceries for the weekend"; icon: "🧺"; cents: 8645 },
    { title: "Gas for the car"; icon: "⛽"; cents: 5230 },
    { title: "Rowing boat, three hours"; icon: "🛶"; cents: 4500 },
  ]>;
  payments: Default<Payment[], []>;
  absences: Default<Absence[], []>;
  transfers: Default<Transfer[], []>;

  /** The expense that was removed last, so that it can come back. */
  dropped?: { title: string; icon: string; cents: number };

  /**
   * The first expense that this tab shows, counted from the end of the list as a
   * number below zero. Without it, the tab shows the latest ones.
   */
  first?: PerSession<number>;
  newTitle: PerSession<Default<string, "">>;
  newAmount: PerSession<Default<string, "">>;
}

/** The sender's own row, without which nobody can change the trip. */
function member(people: readonly Person[], issuer: Principal): Person {
  const me = people.find((p) => p.principal === issuer);
  if (me === undefined) throw new Error("Join the trip first.");
  return me;
}

/** The page shows this many expenses at once. */
export const SHOWN = 30;

/** Goes to later expenses, or to earlier ones with a negative number. */
export const turn = handler<{ by: number }, State>(({ by }, s) => {
  const first = (s.first ?? -SHOWN) + by;
  s.first = Math.min(-SHOWN, Math.max(-s.expenses.length, first));
});

/** "I paid this." Nobody can say it for somebody else. */
export const claim = handler<{ expense: Expense }, State>(
  ({ expense }, s, { issuer }) => {
    const me = member(s.people, issuer);
    const payment = s.payments.find((p) => p.expense === expense);
    if (payment !== undefined) {
      // The second of two quick presses finds the sender's own payment.
      if (payment.by === me) return;
      throw new Error("Somebody has already paid this.");
    }
    s.payments.push({ expense, by: me });
  },
);

export const unclaim = handler<{ expense: Expense }, State>(
  ({ expense }, s, { issuer }) => {
    const payment = s.payments.find((p) => p.expense === expense);
    if (payment === undefined) return;
    if (payment.by.principal !== issuer) {
      throw new Error("Somebody else paid this.");
    }
    s.payments.remove(payment);
  },
);

/**
 * Only what nobody has paid can go, so no balance changes. The next expense
 * moves up, and the second of two quick presses can remove that one too.
 * `putBack` is for that one.
 */
export const removeExpense = handler<{ expense: Expense }, State>(
  ({ expense }, s, { issuer }) => {
    member(s.people, issuer);
    if (s.payments.some((p) => p.expense === expense)) {
      throw new Error("Somebody has paid this.");
    }
    for (const a of s.absences.filter((a) => a.expense === expense)) {
      s.absences.remove(a);
    }
    const { title, icon, cents } = expense;
    s.dropped = { title, icon, cents };
    s.expenses.remove(expense);
  },
);

export const putBack = handler<void, State>((_, s, { issuer }) => {
  member(s.people, issuer);
  if (s.dropped === undefined) return;
  const { title, icon, cents } = s.dropped;
  s.expenses.push({ title, icon, cents });
  s.dropped = undefined;
  s.first = undefined;
});

/** Says whether the sender takes a share of an expense. */
export const takePart = handler<{ expense: Expense; part: boolean }, State>(
  ({ expense, part }, s, { issuer }) => {
    const me = member(s.people, issuer);
    const absence = s.absences.find((a) =>
      a.expense === expense && a.person === me
    );
    if (part && absence !== undefined) s.absences.remove(absence);
    if (!part && absence === undefined) {
      s.absences.push({ expense, person: me });
    }
  },
);

export const editTitle = handler<{ value: string }, State>(({ value }, s) => {
  s.newTitle = value;
});

export const editAmount = handler<{ value: string }, State>(({ value }, s) => {
  s.newAmount = value;
});

/**
 * Adds something that the sender paid. The form sends no values, and the handler
 * takes them from `s`. What the page shows can lack the last letter if somebody
 * presses right after typing it.
 */
export const add = handler<{ title?: string; amount?: string }, State>(
  ({ title, amount }, s, { issuer }) => {
    const me = member(s.people, issuer);
    const name = (title ?? s.newTitle).trim();
    const cents = centsIn(amount ?? s.newAmount);
    if (name === "") throw new Error("What did you pay for?");
    if (name.length > 80) throw new Error("Use a shorter name.");
    // The page computes all balances from this list, and it has to stay small
    // enough for that.
    if (s.expenses.length >= 300) throw new Error("This list is full.");
    if (cents === 0) throw new Error("Write the amount like 12.50.");
    s.expenses.push({ title: name, icon: "🧾", cents });
    const expense = s.expenses.at(-1);
    if (expense !== undefined) s.payments.push({ expense, by: me });
    s.first = undefined;
  },
);

/**
 * Empties the form after a press on its button. `add` runs on the server, so its
 * answer would come so late that it meets what the person types next. This
 * handler only changes what belongs to the tab, and runs in the browser at once.
 */
export const clearForm = handler<void, State>((_, s) => {
  // `add` refuses these, and then the fields stay as they are.
  if (s.newTitle.trim() === "" || centsIn(s.newAmount) === 0) return;
  s.newTitle = "";
  s.newAmount = "";
});

/** Records a payment between two people. Either of the two may do it. */
export const record = handler<Debt, State>(
  ({ from, to, cents }, s, { issuer }) => {
    if (from.principal !== issuer && to.principal !== issuer) {
      throw new Error("Only the two people themselves can say this.");
    }
    // A second press, or the other person, may have been quicker. The exact
    // amount also keeps an event from storing a part of a cent.
    if (cents === 0 || owed(settle(balances(s)), from, to) !== cents) {
      throw new Error("This has changed. Look at the page again.");
    }
    s.transfers.push({ from, to, cents });
  },
);

export const takeBack = handler<{ transfer: Transfer }, State>(
  ({ transfer }, s, { issuer }) => {
    if (
      transfer.from.principal !== issuer && transfer.to.principal !== issuer
    ) {
      throw new Error("Only the two people themselves can take this back.");
    }
    s.transfers.remove(transfer);
  },
);
