/** Joins the dinners of 14 and the grocery list of 06. */

import {
  type Default,
  handler,
  type Principal,
} from "@commonfabric/pattern-language";

import type { Item, State as Groceries } from "../06-grocery-list/list.ts";
import type {
  Dinner,
  Evening,
  State as Dinners,
} from "../14-week-of-meals/dinners.ts";
import { weekdayOf } from "./calendar.ts";

/** What to buy for a dinner. Neither of the two examples knows that. */
export interface Recipe {
  /** The name of the dinner, because a starting row cannot refer to a row. */
  dinner: string;

  /** Such as "Spaghetti, Cherry tomatoes, Garlic". */
  needs: string;
}

/** When the ingredients of a dinner last went on the list. */
export interface Shopped {
  dinner: Dinner;

  /** The day of the dinner that they were for. */
  day: number;

  /** What the recipe said then. */
  needs: string;
}

/** Somebody cooks on a day. */
export interface Cook {
  day: number;
  by: Principal;
}

/** The state of both examples, and what connects them. */
export interface State extends Dinners, Groceries {
  recipes: Default<Recipe[], [
    { dinner: "Lentil soup"; needs: "Red lentils, Carrots, Coconut milk" },
    {
      dinner: "Fish tacos";
      needs: "White fish, Tortillas, Red cabbage, Limes";
    },
    { dinner: "Homemade pizza"; needs: "Flour, Yeast, Mozzarella, Basil" },
    { dinner: "Mushroom risotto"; needs: "Risotto rice, Mushrooms, Parmesan" },
    { dinner: "Green curry"; needs: "Curry paste, Coconut milk, Green beans" },
    {
      dinner: "Spaghetti with tomatoes";
      needs: "Spaghetti, Cherry tomatoes, Garlic";
    },
    { dinner: "Omelette and salad"; needs: "Eggs, Lettuce, Chives" },
    { dinner: "Roast chicken"; needs: "Chicken, Potatoes, Rosemary" },
    {
      dinner: "Ramen with an egg";
      needs: "Ramen noodles, Eggs, Spring onions";
    },
  ]>;
  shopped: Default<Shopped[], []>;
  cooks: Default<Cook[], []>;
}

export function needsOf(dinner: Dinner, recipes: Recipe[]): string {
  return recipes.find((r) => r.dinner === dinner.name)?.needs ?? "";
}

/** The ingredients in a text, without blanks. */
function ingredients(needs: string): string[] {
  return needs.split(",").map((one) => one.trim()).filter((one) => one !== "");
}

function isListed(name: string, items: Item[]): boolean {
  return items.some((item) => item.name.toLowerCase() === name.toLowerCase());
}

function contains(needs: string, name: string): boolean {
  return ingredients(needs).some((one) =>
    one.toLowerCase() === name.toLowerCase()
  );
}

/** What went on the list for this dinner in the week up to this day. */
function shoppedFor(
  dinner: Dinner,
  day: number,
  shopped: Shopped[],
): Shopped | undefined {
  return shopped.find((one) => one.dinner === dinner && day - one.day < 7);
}

/**
 * The ingredients that somebody still has to put on the list. Those that went
 * there this week do not count, because they may be at home by now.
 */
export function toList(
  dinner: Dinner,
  day: number,
  recipes: Recipe[],
  items: Item[],
  shopped: Shopped[],
): string[] {
  const before = shoppedFor(dinner, day, shopped)?.needs ?? "";
  return ingredients(needsOf(dinner, recipes)).filter((name) =>
    !contains(before, name) && !isListed(name, items)
  );
}

/** The ingredients that are on the list and not yet in the basket. */
export function stillToGet(needs: string, items: Item[]): string[] {
  return ingredients(needs).filter((name) =>
    isListed(name, items.filter((item) => !item.got))
  );
}

/** The next day that has this evening, from today on. */
export function nextDay(evening: Evening, today: number): number {
  let day = today;
  while (weekdayOf(day) !== evening) day++;
  return day;
}

/**
 * Why something is on the list, such as "for Fish tacos". If the plan changes
 * after the shopping, this says that the ingredient is for no dinner now.
 */
export function reasonFor(
  name: string,
  today: number,
  dinners: Dinner[],
  recipes: Recipe[],
  shopped: Shopped[],
): string {
  const planned: string[] = [];
  const dropped: string[] = [];
  for (const dinner of dinners) {
    const isPlanned = dinner.evening !== undefined;
    if (!isPlanned && shoppedFor(dinner, today, shopped) === undefined) {
      continue;
    }
    if (!contains(needsOf(dinner, recipes), name)) continue;
    if (isPlanned) planned.push(dinner.name);
    else dropped.push(dinner.name);
  }
  if (planned.length > 0) return `for ${planned.join(" and ")}`;
  return dropped.length > 0
    ? `for ${dropped.join(" and ")}, which is not planned now`
    : "";
}

/**
 * One press changes two parts at once: the ingredients go on the grocery list,
 * and the dinner remembers it. Either all of it is saved or nothing. A second
 * press, also by somebody else, adds nothing twice.
 */
export const shopFor = handler<{ dinner: Dinner; day: number }, State>(
  ({ dinner, day }, s) => {
    const needs = needsOf(dinner, s.recipes);
    if (needs === "") throw new Error("Write down what this dinner needs.");
    for (const name of toList(dinner, day, s.recipes, s.items, s.shopped)) {
      s.items.push({ name, got: false });
    }
    const before = s.shopped.find((one) => one.dinner === dinner);
    if (before === undefined) {
      s.shopped.push({ dinner, day, needs });
    } else {
      before.day = day;
      before.needs = needs;
    }
  },
);

export const writeNeeds = handler<{ dinner: Dinner; needs: string }, State>(
  ({ dinner, needs }, s) => {
    // The page compares each ingredient with the whole list, and it can only do a
    // limited amount of work.
    if (needs.length > 300) throw new Error("Write at most 300 letters.");
    const recipe = s.recipes.find((r) => r.dinner === dinner.name);
    if (recipe === undefined) {
      s.recipes.push({ dinner: dinner.name, needs: needs.trim() });
    } else {
      recipe.needs = needs.trim();
    }
  },
);

/** The sender cooks on this day, or does not after all. */
export const cook = handler<{ day: number; on: boolean }, State>(
  ({ day, on }, s, { issuer }) => {
    const cooking = s.cooks.find((one) => one.day === day);
    if (!on) {
      if (cooking?.by === issuer) s.cooks.remove(cooking);
      return;
    }
    if (cooking === undefined) {
      s.cooks.push({ day, by: issuer });
    } else if (cooking.by !== issuer) {
      throw new Error("Somebody else is already cooking.");
    }
  },
);

/** Deletes a dinner, and what refers to it first. */
export const forget = handler<{ dinner: Dinner }, State>(({ dinner }, s) => {
  for (const one of s.shopped.filter((one) => one.dinner === dinner)) {
    s.shopped.remove(one);
  }
  for (const one of s.recipes.filter((one) => one.dinner === dinner.name)) {
    s.recipes.remove(one);
  }
  s.dinners.remove(dinner);
});
