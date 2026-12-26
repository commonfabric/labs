/** Turns the assumptions into what a week should bring in. */

/** The places of the assumptions in the sum. */
export const BREAD = 1;
export const PASSERS = 2;
export const BUYERS = 3;
export const COFFEE = 4;
export const LOAF = 5;
export const WEEKEND = 6;
export const GROWTH = 7;
export const COSTS = 8;

/** One number that goes into the sum. */
export type Used = {
  slot: number;
  value: number;
  /** How far off it may be, in both directions. */
  spread: number;
};

/** A forecast for every week. */
export type Outlook = {
  /** Expected sales in the first week, in euros. */
  start: number;
  /** Growth from one week to the next, as a fraction. */
  growth: number;
  /** Square of the relative uncertainty of every week. */
  near: number;
  /** Square of the uncertainty that each further week adds. */
  drift: number;
};

type Found = { value: number; spread: number };

function find(used: readonly Used[], slot: number): Found {
  const one = used.find((candidate) => candidate.slot === slot);
  return { value: one?.value ?? 0, spread: one?.spread ?? 0 };
}

function square(value: number): number {
  return value * value;
}

/** The forecast, and how much each assumption moves it. */
export type Sum = {
  outlook: Outlook;
  /** What the first week gains when the assumption goes up by 1. */
  bread: number;
  passers: number;
  buyers: number;
  coffee: number;
  loaf: number;
  weekend: number;
};

export function sumOf(used: readonly Used[]): Sum {
  const bread = find(used, BREAD);
  const passers = find(used, PASSERS);
  const buyers = find(used, BUYERS);
  const coffee = find(used, COFFEE);
  const loaf = find(used, LOAF);
  const weekend = find(used, WEEKEND);
  const growth = find(used, GROWTH);
  // What one customer spends, and how many come in a week. A week has five
  // weekdays, and two weekend days that each bring in `weekend` percent more.
  const basket = coffee.value + bread.value / 100 * loaf.value;
  const days = 700 + 2 * weekend.value;
  const customers = passers.value * buyers.value * days / 10000;
  const start = customers * basket;
  return {
    outlook: {
      start,
      growth: growth.value / 100,
      near: square(bread.spread / 100 * loaf.value / basket) +
        square(coffee.spread / basket) +
        square(loaf.spread * bread.value / 100 / basket) +
        square(2 * weekend.spread / days) +
        square(passers.spread / passers.value) +
        square(buyers.spread / buyers.value),
      drift: square(growth.spread / 100),
    },
    bread: customers * loaf.value / 100,
    passers: start / passers.value,
    buyers: start / buyers.value,
    coffee: customers,
    loaf: customers * bread.value / 100,
    weekend: 2 * start / days,
  };
}

/** What the first week gains when the assumption in a slot goes up by 1. */
export function slope(sum: Sum, slot: number): number {
  if (slot === BREAD) return sum.bread;
  if (slot === PASSERS) return sum.passers;
  if (slot === BUYERS) return sum.buyers;
  if (slot === COFFEE) return sum.coffee;
  if (slot === LOAF) return sum.loaf;
  return slot === WEEKEND ? sum.weekend : 0;
}

/**
 * The factor after a number of weeks of growth, from the binomial series. It
 * is exact for up to six weeks, and close to it for the twelve on the chart.
 */
function grown(growth: number, weeks: number): number {
  const g = growth;
  const n = weeks;
  return 1 +
    n * g * (1 +
        (n - 1) * g / 2 * (1 +
            (n - 2) * g / 3 * (1 +
                (n - 3) * g / 4 * (1 +
                    (n - 4) * g / 5 * (1 + (n - 5) * g / 6)))));
}

/**
 * The square root of a number between 0 and 1, from Newton's method. The
 * first guess is good for the sizes that occur here, 0.02 to 0.5.
 */
function root(square: number): number {
  const a = (0.2 + square / 0.2) / 2;
  const b = (a + square / a) / 2;
  const c = (b + square / b) / 2;
  const d = (c + square / c) / 2;
  return (d + square / d) / 2;
}

/** Expected sales in a week, counted from 1. */
export function expected(outlook: Outlook, week: number): number {
  return outlook.start * grown(outlook.growth, week - 1);
}

/** How far off the sales of a week may be, as a fraction of them. */
export function reach(outlook: Outlook, week: number): number {
  return root(outlook.near + outlook.drift * (week - 1) * (week - 1));
}
