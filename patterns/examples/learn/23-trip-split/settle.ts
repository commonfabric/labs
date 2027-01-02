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

/**
 * What each person paid for the others, minus what the others paid for them.
 * The balances of all people add up to zero.
 *
 * Three people cannot divide $10.00 evenly. Each of them then takes $3.33, and
 * whoever paid loses the cent that is left.
 *
 * The page computes this again after each change, and a page that needs too much
 * work is refused. So this goes once over each list, and not once for each
 * person. It begins as if everybody shared everything, and gives the share back to
 * those who were absent.
 */
export function balances(books: Books): Balance[] {
  const { people } = books;
  const away = new Map<Expense, Person[]>();
  for (const { expense, person } of books.absences) {
    away.set(expense, [...(away.get(expense) ?? []), person]);
  }
  const cents = new Map<Person, number>();
  const give = (person: Person, more: number) => {
    cents.set(person, (cents.get(person) ?? 0) + more);
  };
  let everybody = 0;
  for (const { expense, by } of books.payments) {
    const absent = away.get(expense) ?? [];
    const count = people.length - absent.length;
    // If everybody is absent, nobody owes the buyer anything.
    if (count === 0) continue;
    const share = Math.floor(expense.cents / count);
    everybody += share;
    for (const person of absent) give(person, share);
    give(by, share * count);
  }
  for (const { from, to, cents: given } of books.transfers) {
    give(from, given);
    give(to, -given);
  }
  return people.map((person) => ({
    person,
    cents: (cents.get(person) ?? 0) - everybody,
  }));
}

/**
 * The transfers that settle everything. Whoever owes the most pays whoever gets
 * the most, as much as both balances allow. Each step brings at least one
 * person to zero, so a group of n people needs at most n - 1 transfers.
 *
 * It sorts again for each step. That is enough for a trip: `cf test` opens this
 * page with 70 people, and a server allows sixteen times the work.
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
