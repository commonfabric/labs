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

/** A payment that is still to be made. It is computed and never stored. */
export type Debt = { from: Person; to: Person; cents: number };

/** The people who share an expense. */
export function sharers(books: Books, expense: Expense): Person[] {
  return books.people.filter((person) =>
    !books.absences.some((a) => a.expense === expense && a.person === person)
  );
}

/**
 * A person's share of an expense. Three people cannot divide $10.00 evenly, so
 * the first ones in the list take one cent more until the sum is right.
 */
export function shareOf(
  books: Books,
  expense: Expense,
  person: Person,
): number {
  const group = sharers(books, expense);
  const place = group.findIndex((p) => p === person);
  if (place === -1) return 0;
  const even = Math.floor(expense.cents / group.length);
  return even + (place < expense.cents % group.length ? 1 : 0);
}

/**
 * What a person paid for the others, minus what the others paid for them. The
 * balances of all people add up to zero.
 */
export function balanceOf(books: Books, person: Person): number {
  let cents = 0;
  for (const payment of books.payments) {
    // If everybody is absent, nobody owes the buyer anything.
    if (sharers(books, payment.expense).length === 0) continue;
    if (payment.by === person) cents += payment.expense.cents;
    cents -= shareOf(books, payment.expense, person);
  }
  for (const transfer of books.transfers) {
    if (transfer.from === person) cents += transfer.cents;
    if (transfer.to === person) cents -= transfer.cents;
  }
  return cents;
}

/**
 * The transfers that settle everything. Whoever owes the most pays whoever gets
 * the most, as much as both balances allow. Each step brings at least one
 * person to zero, so a group of n people needs at most n - 1 transfers.
 */
export function settle(books: Books): Debt[] {
  let open = books.people.map((person) => ({
    person,
    cents: balanceOf(books, person),
  }));
  const plan: Debt[] = [];
  for (let step = 1; step < books.people.length; step++) {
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
