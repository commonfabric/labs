/** What everybody has to give or to get. All amounts are whole cents. */

import type { Person } from "../people.ts";

/** Something that was bought for the trip. */
export interface Expense {
  title: string;
  icon: string;
  cents: number;
}

/** Who paid an expense. Both fields refer to rows of other lists. */
export interface Payment {
  expense: Expense;
  by: Person;
}

/** Somebody who takes no share of an expense. */
export interface Absence {
  expense: Expense;
  person: Person;
}

/** Money that one person gave back to another. */
export interface Transfer {
  from: Person;
  to: Person;
  cents: number;
}

/** What the trip has stored about money. */
export type Books = {
  people: Person[];
  payments: Payment[];
  absences: Absence[];
  transfers: Transfer[];
};

/** How much one person gets, or owes if the amount is negative. */
export type Balance = { person: Person; cents: number };

/** A payment that is still to be made. It is computed and never stored. */
export type Debt = { from: Person; to: Person; cents: number };

/** The people who share an expense. */
export function sharers(books: Books, expense: Expense): Person[] {
  const away = books.absences.filter((a) => a.expense === expense);
  return books.people.filter((person) =>
    !away.some((a) => a.person === person)
  );
}

/**
 * What each person paid for the others, minus what the others paid for them.
 * The balances of all people add up to zero.
 *
 * Three people cannot divide $10.00 evenly, so the first ones in the list take
 * one cent more until the sum is right.
 *
 * The page computes this again after each change. It therefore looks up the
 * sharers once for each payment, and not once more for each person. A page that
 * needs too much work is refused, and then nobody can open it.
 */
export function balances(books: Books): Balance[] {
  let all: Balance[] = books.people.map((person) => ({ person, cents: 0 }));
  for (const { expense, by } of books.payments) {
    const group = sharers(books, expense);
    // If everybody is absent, nobody owes the buyer anything.
    if (group.length === 0) continue;
    const even = Math.floor(expense.cents / group.length);
    const rest = expense.cents % group.length;
    all = all.map(({ person, cents }) => {
      const paid = person === by ? expense.cents : 0;
      const place = group.indexOf(person);
      const share = place === -1 ? 0 : even + (place < rest ? 1 : 0);
      return { person, cents: cents + paid - share };
    });
  }
  for (const { from, to, cents: given } of books.transfers) {
    all = all.map(({ person, cents }) => ({
      person,
      cents: cents + (person === from ? given : 0) -
        (person === to ? given : 0),
    }));
  }
  return all;
}

/**
 * The transfers that settle everything. Whoever owes the most pays whoever gets
 * the most, as much as both balances allow. Each step brings at least one
 * person to zero, so a group of n people needs at most n - 1 transfers.
 */
export function settle(all: Balance[]): Debt[] {
  let open = all;
  const plan: Debt[] = [];
  for (let step = 1; step < all.length; step++) {
    open = open.toSorted((a, b) => b.cents - a.cents);
    const first = open.at(0);
    const last = open.at(-1);
    if (first === undefined || last === undefined) break;
    const cents = Math.min(first.cents, -last.cents);
    if (cents <= 0) break;
    plan.push({ from: last.person, to: first.person, cents });
    open = open.map(({ person, cents: before }) => ({
      person,
      cents: person === first.person
        ? before - cents
        : person === last.person
        ? before + cents
        : before,
    }));
  }
  return plan;
}

/** What one person has to pay another according to the plan. */
export function owed(plan: Debt[], from: Person, to: Person): number {
  return plan.find((t) => t.from === from && t.to === to)?.cents ?? 0;
}
