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

/** The ingredients of a dinner went on the list for a certain day. */
export interface Shopped {
  dinner: Dinner;
  day: number;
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

/** The ingredients that are not on the list yet. */
export function notListed(needs: string, items: Item[]): string[] {
  return ingredients(needs).filter((name) => !isListed(name, items));
}

/** The ingredients that are on the list and not yet in the basket. */
export function stillToGet(needs: string, items: Item[]): string[] {
  return ingredients(needs).filter((name) =>
    isListed(name, items.filter((item) => !item.got))
  );
}

/** Whether the ingredients for this dinner went on the list this week. */
export function isShopped(
  dinner: Dinner,
  day: number,
  shopped: Shopped[],
): boolean {
  return shopped.some((one) => one.dinner === dinner && day - one.day < 7);
}

/** The next day that has this evening, from today on. */
export function nextDay(evening: Evening, today: number): number {
  let day = today;
  while (weekdayOf(day) !== evening) day++;
  return day;
}

/** The planned dinners that need something on the list, such as "Fish tacos". */
export function dinnersWith(
  name: string,
  dinners: Dinner[],
  recipes: Recipe[],
): string {
  const found: string[] = [];
  for (const dinner of dinners.filter((d) => d.evening !== undefined)) {
    const needs = ingredients(needsOf(dinner, recipes));
    if (needs.some((one) => one.toLowerCase() === name.toLowerCase())) {
      found.push(dinner.name);
    }
  }
  return found.join(" and ");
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
    for (const name of notListed(needs, s.items)) {
      s.items.push({ name, got: false });
    }
    if (!isShopped(dinner, day, s.shopped)) s.shopped.push({ dinner, day });
  },
);

export const writeNeeds = handler<{ dinner: Dinner; needs: string }, State>(
  ({ dinner, needs }, s) => {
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
