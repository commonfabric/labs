/** What a potluck needs, who brings it, and how the table looks. */

import type { Default, Principal } from "@commonfabric/pattern-language";

export interface Dish {
  title: string;
  icon: string;

  /**
   * Whether the host asked for it. A dish that the host asked for is missing
   * until somebody offers it. Any other dish leaves with the person who
   * brings it.
   */
  wanted: boolean;
}

/** Somebody brings a dish. Each dish has at most one offer. */
export interface Offer {
  dish: Dish;
  by: Principal;

  /** What others should know, such as "with walnuts". */
  note: string;
}

/** Somebody has said that they bring nothing. */
export interface EmptyHands {
  by: Principal;
}

/** What the host of a new page asks for. */
export type WishList = Default<Dish[], [
  { title: "Bread and dips"; icon: "🫓"; wanted: true },
  { title: "Green salad"; icon: "🥗"; wanted: true },
  { title: "Potato salad"; icon: "🥔"; wanted: true },
  { title: "Corn for the grill"; icon: "🌽"; wanted: true },
  { title: "A hot dish without meat"; icon: "🥘"; wanted: true },
  { title: "Cheese"; icon: "🧀"; wanted: true },
  { title: "Fruit"; icon: "🍉"; wanted: true },
  { title: "Cake"; icon: "🍰"; wanted: true },
  { title: "Lemonade"; icon: "🍋"; wanted: true },
  { title: "Ice"; icon: "🧊"; wanted: true },
  { title: "Plates and forks"; icon: "🍴"; wanted: true },
  { title: "Folding chairs"; icon: "🪑"; wanted: true },
]>;

/** "🥗 Green salad (with walnuts), 🧊 Ice" */
export function listText(offers: Offer[]): string {
  return offers.map((o) =>
    `${o.dish.icon} ${o.dish.title}${o.note === "" ? "" : ` (${o.note})`}`
  ).join(", ");
}

export function missingText(count: number): string {
  if (count === 0) return "Nothing is missing. Come hungry!";
  return count === 1
    ? "1 thing is still missing"
    : `${count} things are still missing`;
}

/** The checks at the edge of the tablecloth: squares in two rows. */
export function checks(): string {
  const squares: string[] = [];
  for (let x = 0; x < 48; x++) {
    squares.push(`M${x * 10} ${x % 2 * 10}h10v10h-10Z`);
  }
  return squares.join("");
}

/** A full plate has a solid rim. An empty one has a dashed rim. */
export function plateStyle(taken: boolean, mine: boolean): string {
  const rim = taken ? "solid" : "dashed";
  const fill = mine ? "primary" : "surface";
  return `display:grid;place-items:center;box-sizing:border-box;width:5rem;height:5rem;border-radius:50%;border:3px ${rim} var(--cf-theme-color-primary);background-color:var(--cf-theme-color-${fill})`;
}

/** The food on an empty plate is only a suggestion, so it is pale. */
export function foodStyle(taken: boolean): string {
  return `font-size:2.25rem;line-height:1;opacity:${taken ? "1" : "0.35"}`;
}

/**
 * A place at the table. It has the same size before and after an offer, so
 * the plates do not move while somebody else is about to press one.
 */
export const placeStyle =
  "display:flex;flex-direction:column;align-items:center;gap:0.375rem;min-width:0;padding:0.25rem 0;border:0;background:transparent;color:var(--cf-theme-color-text);font-family:inherit;font-size:0.9375rem;text-align:center";
export const oneLine =
  "max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:0.875rem";

export const face =
  "width:2.75rem;height:2.75rem;border-radius:50%;object-fit:cover";
export const wrap = "min-width:0;overflow-wrap:anywhere";
export const quiet = "color:var(--cf-theme-color-text-muted)";
export const heading = "margin:0;font-size:1.125rem";
export const section =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.75rem";
export const line = "display:flex;align-items:center;gap:0.75rem";
export const noteStyle =
  "box-sizing:border-box;width:100%;padding:0.5rem 0;border:0;border-bottom:1px solid var(--cf-theme-color-border);border-radius:0;background:transparent;color:inherit;font-family:inherit;font-size:1rem";
