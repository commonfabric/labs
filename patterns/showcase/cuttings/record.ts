/**
 * The family as one text. A view cannot walk through a list that belongs to a
 * plant in another space, but it can read an exported text. Every plant
 * therefore exports itself as a record of a fixed length, followed by the
 * records of its cuttings.
 */

/** The length of one record without the line break after it. */
const LENGTH = 212;

/** How many cuttings of one plant can have a page. They count from 1. */
export const PLACES = 8;

/** The most cuttings between the first plant and any other, one digit each. */
export const DEPTH = 12;

/** How many answers there are to what relatives see. They count from 0. */
export const LEVELS = 3;

/** How many pots there are to choose from. They count from 0. */
export const POTS = 5;

/** The most plants that the drawing shows. */
export const MOST = 32;

/** What relatives can learn about one plant. */
export interface Leaf {
  /** The way here from the first plant, one digit for each cutting. */
  path: string;

  /** Months are written as six digits, such as 198703. */
  started: string;
  ended: string;

  /** Since when it has had insects. */
  since: string;

  /** 0 shows only a stem, 1 the town, 2 everything. */
  level: number;
  gives: boolean;
  pot: number;
  blooms: boolean;

  /** Whether the plant has a page of its own. */
  page: boolean;
  pest: string;
  name: string;
  town: string;
  advice: string;
}

/** Fills a field with spaces. A line break in it would start a new record. */
function fit(text: string, length: number): string {
  return text.split("\n").join(" ").slice(0, length).padEnd(length);
}

/** Whether `n` is a whole number from 0 to `count - 1`. */
export function within(n: number, count: number): boolean {
  return Number.isInteger(n) && n >= 0 && n < count;
}

/**
 * Writes a record and the line break after it. A level or a pot that does not
 * exist becomes 0, so that every field keeps its place.
 */
export function record(leaf: Leaf): string {
  const level = within(leaf.level, LEVELS) ? leaf.level : 0;
  const pot = within(leaf.pot, POTS) ? leaf.pot : 0;
  return fit(leaf.path, DEPTH) + fit(leaf.started, 6) + fit(leaf.ended, 6) +
    fit(leaf.since, 6) + `${level}${leaf.gives ? 1 : 0}${pot}` +
    `${leaf.blooms ? 1 : 0}${leaf.page ? 1 : 0}` + fit(leaf.pest, 15) +
    fit(leaf.name, 24) + fit(leaf.town, 18) + fit(leaf.advice, 120) + "\n";
}

/** The record of a cutting that has no page. */
export function bare(path: string, started: string): string {
  return record({
    path,
    started,
    ended: "",
    since: "",
    level: 0,
    gives: false,
    pot: 0,
    blooms: false,
    page: false,
    pest: "",
    name: "",
    town: "",
    advice: "",
  });
}

/** The records in the text. */
export function rows(text: string): string[] {
  return text.split("\n").filter((r) => r !== "");
}

/** The record with that number, or an empty text. */
export function nth(text: string, n: number): string {
  return text.split("\n").at(n) ?? "";
}

export function pathOf(r: string): string {
  return r.slice(0, DEPTH).trimEnd();
}
export function startedOf(r: string): string {
  return r.slice(12, 18);
}
export function endedOf(r: string): string {
  return r.slice(18, 24).trimEnd();
}
export function sinceOf(r: string): string {
  return r.slice(24, 30).trimEnd();
}
export function levelOf(r: string): number {
  return Number(r.slice(30, 31));
}
export function givesOf(r: string): boolean {
  return r.slice(31, 32) === "1";
}
export function potOf(r: string): number {
  return Number(r.slice(32, 33));
}
export function bloomsOf(r: string): boolean {
  return r.slice(33, 34) === "1";
}
export function pageOf(r: string): boolean {
  return r.slice(34, 35) === "1";
}
export function pestOf(r: string): string {
  return r.slice(35, 50).trimEnd();
}
export function nameOf(r: string): string {
  return r.slice(50, 74).trimEnd();
}
export function townOf(r: string): string {
  return r.slice(74, 92).trimEnd();
}
export function adviceOf(r: string): string {
  return r.slice(92, LENGTH).trimEnd();
}

/** The record of one plant, or an empty text. */
export function find(text: string, path: string): string {
  const start = path.padEnd(DEPTH);
  return rows(text).find((r) => r.slice(0, DEPTH) === start) ?? "";
}

/** How many plants with a page are alive. */
export function living(text: string): number {
  return rows(text).filter((r) => pageOf(r) && endedOf(r) === "").length;
}

/** How many towns the living plants name. */
export function towns(text: string): number {
  // A line break ends a record, so no town contains one.
  let seen = "\n";
  let count = 0;
  for (const r of rows(text)) {
    const town = townOf(r);
    if (town !== "" && endedOf(r) === "" && !seen.includes(`\n${town}\n`)) {
      seen = `${seen}${town}\n`;
      count += 1;
    }
  }
  return count;
}

/** How many cuttings two plants have in common, from the first one on. */
function shared(a: string, b: string): number {
  return a.split("").filter((_, n) => a.slice(0, n + 1) === b.slice(0, n + 1))
    .length;
}

/** What the plant at `other` is to the plant at `mine`. */
export function relation(mine: string, other: string): string {
  const common = shared(mine, other);
  const up = mine.length - common;
  const down = other.length - common;
  if (up === 0 && down === 0) return "this plant";
  if (down === 0) {
    return up === 1 ? "mother" : `${"great-".repeat(up - 2)}grandmother`;
  }
  if (up === 0) {
    return down === 1
      ? "daughter"
      : `${"great-".repeat(down - 2)}granddaughter`;
  }
  if (up === 1 && down === 1) return "sister";
  if (down === 1) return `${"great-".repeat(up - 2)}aunt`;
  if (up === 1) return `${"great-".repeat(down - 2)}niece`;
  const near = Math.min(up, down);
  const removed = Math.abs(up - down);
  const cousin = near === 2
    ? "cousin"
    : near === 3
    ? "second cousin"
    : near === 4
    ? "third cousin"
    : "distant cousin";
  return removed === 0
    ? cousin
    : removed === 1
    ? `${cousin} once removed`
    : removed === 2
    ? `${cousin} twice removed`
    : `${cousin}, far removed`;
}

/** How many pages lie between two plants. */
export function steps(mine: string, other: string): number {
  return mine.length + other.length - 2 * shared(mine, other);
}

/**
 * The record of the ancestor that had insects when the cutting of this line was
 * taken from it, or an empty text. `line` has the records of the ancestors and
 * of the plant itself.
 */
export function warnedBy(line: string, mine: string): string {
  return rows(line).find((r) => {
    const since = sinceOf(r);
    const next = pathOf(r).length + 1;
    return since !== "" && next <= mine.length &&
      startedOf(find(line, mine.slice(0, next))) >= since;
  }) ?? "";
}

/**
 * The records of the living plants whose owners would give a cutting, the
 * nearest first.
 */
export function givers(text: string, mine: string): string {
  return rows(text).filter((r) =>
    givesOf(r) && endedOf(r) === "" && levelOf(r) > 0 && pathOf(r) !== mine
  ).map((r) => ({ r, far: steps(mine, pathOf(r)) }))
    .toSorted((a, b) => a.far - b.far).map(({ r }) => r).join("\n");
}

/**
 * The records in a branch that belong there: the plant at `path` and plants
 * that were cut from it. The owner of another space wrote this text and could
 * have put anything into it.
 */
export function sound(text: string, path: string): string {
  return rows(text).filter((r) =>
    r.length === LENGTH && r.slice(0, path.length) === path
  ).map((r) => `${r}\n`).join("");
}

/** The records of the plants between the first one and `path`, in that order. */
export function ancestors(text: string, path: string): string {
  return path.split("").map((_, n) => `${find(text, path.slice(0, n))}\n`)
    .join("");
}
