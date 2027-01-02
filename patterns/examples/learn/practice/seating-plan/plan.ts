/** What the plan stores about guests and tables, and how it reads them. */

export interface Table {
  /**
   * Guests name their table by this number, because a starting row cannot refer
   * to another row.
   */
  number: number;

  name: string;
  chairs: number;
}

export interface Guest {
  /** The number of the place card. No two guests have the same. */
  card: number;

  name: string;

  /**
   * Where the guest sits. Both are 0 for a guest without a chair. A guest has
   * only one such place, so nobody can sit at two tables.
   */
  table: number;
  chair: number;
}

/** Two guests, by their cards, who should not sit beside each other. */
export interface Apart {
  a: number;
  b: number;
}

/** Whether two chairs of a round table are next to each other. */
function nextTo(a: number, b: number, chairs: number): boolean {
  const between = Math.abs(a - b);
  return between === 1 || between === chairs - 1;
}

/** The pairs who sit beside each other at a table and should not. */
export function tooClose(
  table: Table,
  guests: readonly Guest[],
  apart: readonly Apart[],
): { a: Guest; b: Guest }[] {
  const found: { a: Guest; b: Guest }[] = [];
  const seated = guests.filter((guest) => guest.table === table.number);
  for (const pair of apart) {
    const a = seated.find((guest) => guest.card === pair.a);
    const b = seated.find((guest) => guest.card === pair.b);
    if (a === undefined || b === undefined) continue;
    if (nextTo(a.chair, b.chair, table.chairs)) found.push({ a, b });
  }
  return found;
}

/** The line under the title, such as "18 of 22 guests have a chair." */
export function summarize(
  tables: readonly Table[],
  guests: readonly Guest[],
  apart: readonly Apart[],
): string {
  const seated = guests.filter((guest) => guest.table !== 0).length;
  let close = 0;
  for (const table of tables) close += tooClose(table, guests, apart).length;
  const first = `${seated} of ${guests.length} guests have a chair.`;
  if (close === 0) return first;
  return close === 1
    ? `${first} One pair sits too close.`
    : `${first} ${close} pairs sit too close.`;
}

/** An invented party. */
export type StartingTables = [
  { number: 1; name: "By the window"; chairs: 8 },
  { number: 2; name: "Beside the piano"; chairs: 8 },
  { number: 3; name: "Near the cake"; chairs: 6 },
];

export type StartingGuests = [
  { card: 1; name: "Rosa"; table: 1; chair: 1 },
  { card: 2; name: "Anton"; table: 1; chair: 2 },
  { card: 3; name: "Aunt Hilde"; table: 1; chair: 3 },
  { card: 4; name: "Uncle Bert"; table: 1; chair: 4 },
  { card: 5; name: "Marta"; table: 1; chair: 5 },
  { card: 6; name: "Teodor"; table: 1; chair: 8 },
  { card: 7; name: "Lena"; table: 2; chair: 1 },
  { card: 8; name: "Jonas"; table: 2; chair: 2 },
  { card: 9; name: "Ida"; table: 2; chair: 3 },
  { card: 10; name: "Paul"; table: 2; chair: 4 },
  { card: 11; name: "Nina"; table: 2; chair: 6 },
  { card: 12; name: "Omar"; table: 2; chair: 7 },
  { card: 13; name: "Mia"; table: 3; chair: 1 },
  { card: 14; name: "Finn"; table: 3; chair: 2 },
  { card: 15; name: "Clara"; table: 3; chair: 3 },
  { card: 16; name: "Emil"; table: 3; chair: 5 },
  { card: 17; name: "Aunt Sofie"; table: 0; chair: 0 },
  { card: 18; name: "Mr. Novak"; table: 0; chair: 0 },
  { card: 19; name: "Priya"; table: 0; chair: 0 },
  { card: 20; name: "Gustav"; table: 0; chair: 0 },
];

/** Hilde and Bert do not speak, and Mr. Novak sold Paul the car. */
export type StartingPairs = [{ a: 3; b: 4 }, { a: 10; b: 18 }];
