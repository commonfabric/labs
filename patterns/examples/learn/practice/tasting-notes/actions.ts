/** What the page stores, and the handlers that change it. */

import {
  type Default,
  handler,
  type PerSession,
} from "@commonfabric/pattern-language";
import {
  type Cheese,
  even,
  type Shape,
  shapeOf,
  type StartingCheeses,
  type Taste,
  withLevel,
} from "./cheese.ts";

/** What `undo` needs to bring the last removed cheese back. */
type Removed = Shape & {
  name: string;
  words: string;
  shop: string;
  again: boolean;
  example?: boolean;
};

export interface State {
  cheeses: Default<Cheese[], StartingCheeses>;
  removed?: Removed;

  // What this tab looks at.
  selected: PerSession<Cheese | undefined>;
  over: PerSession<Cheese | undefined>;
  onlyAgain: PerSession<Default<boolean, false>>;
  find: PerSession<Default<string, "">>;

  /** How many cheeses the board shows. */
  places: PerSession<Default<number, 12>>;

  // The form of this tab, for a new cheese or to change the selected one.
  form: PerSession<Default<"closed" | "new" | "change", "closed">>;
  shape?: PerSession<Shape>;
  name: PerSession<Default<string, "">>;
  words: PerSession<Default<string, "">>;
  shop: PerSession<Default<string, "">>;
  again: PerSession<Default<boolean, true>>;
}

export const choose = handler<{ cheese: Cheese }, State>(({ cheese }, s) => {
  s.selected = cheese;
  s.over = undefined;
});

export const layOver = handler<{ cheese?: Cheese }, State>(({ cheese }, s) => {
  s.over = cheese;
});

export const showAgain = handler<{ only: boolean }, State>(({ only }, s) => {
  s.onlyAgain = only;
});

export const look = handler<{ value: string }, State>(({ value }, s) => {
  s.find = value;
  s.places = 12;
});

export const showMore = handler<void, State>((_, s) => {
  s.places += 12;
});

export const startNew = handler<void, State>((_, s) => {
  s.form = "new";
  s.over = undefined;
  s.shape = even(2);
  s.name = "";
  s.words = "";
  s.shop = "";
  s.again = true;
});

export const startChange = handler<{ cheese: Cheese }, State>(
  ({ cheese }, s) => {
    s.form = "change";
    s.selected = cheese;
    s.shape = shapeOf(cheese);
    s.name = cheese.name;
    s.words = cheese.words;
    s.shop = cheese.shop;
    s.again = cheese.again;
  },
);

/** A slider sends its place as a text. */
export const setTaste = handler<{ taste: Taste; value: string }, State>(
  ({ taste, value }, s) => {
    const level = Number(value);
    if (!Number.isInteger(level) || level < 0 || level > 5) {
      throw new Error("A taste goes from 0 to 5.");
    }
    s.shape = withLevel(s.shape ?? even(2), taste, level);
  },
);

export const typeName = handler<{ value: string }, State>(({ value }, s) => {
  s.name = value;
});

export const typeWords = handler<{ value: string }, State>(({ value }, s) => {
  s.words = value;
});

export const typeShop = handler<{ value: string }, State>(({ value }, s) => {
  s.shop = value;
});

export const setAgain = handler<{ again: boolean }, State>(({ again }, s) => {
  s.again = again;
});

/**
 * Stores what the form holds, and closes it. If this is refused, the form stays
 * open with all that somebody typed. The press brings no values with it, because
 * what the page shows can lack the last key if somebody presses right after
 * typing.
 */
export const save = handler<void, State>((_, s) => {
  // The second of two quick presses finds the form closed.
  if (s.form === "closed") return;
  const name = s.name.trim();
  const words = s.words.trim();
  const shop = s.shop.trim();
  if (name === "") throw new Error("Write the name of the cheese.");
  if (name.length > 60 || words.length > 120 || shop.length > 60) {
    throw new Error("Use fewer words.");
  }
  const { salty, creamy, sharp, nutty, funky } = s.shape ?? even(2);
  if (s.form === "new") {
    s.cheeses.push({
      name,
      salty,
      creamy,
      sharp,
      nutty,
      funky,
      words,
      shop,
      again: s.again,
    });
    s.selected = s.cheeses.at(-1);
    s.form = "closed";
    return;
  }
  const cheese = s.selected;
  if (cheese === undefined) throw new Error("This cheese was removed.");
  cheese.name = name;
  cheese.salty = salty;
  cheese.creamy = creamy;
  cheese.sharp = sharp;
  cheese.nutty = nutty;
  cheese.funky = funky;
  cheese.words = words;
  cheese.shop = shop;
  cheese.again = s.again;
  // Now it is a cheese of this person.
  cheese.example = undefined;
  s.form = "closed";
});

export const cancel = handler<void, State>((_, s) => {
  s.form = "closed";
});

/** Takes the cheese of the open form, so a second press finds none. */
export const remove = handler<void, State>((_, s) => {
  const cheese = s.selected;
  if (s.form !== "change" || cheese === undefined) return;
  const { name, salty, creamy, sharp, nutty, funky } = cheese;
  const { words, shop, again, example } = cheese;
  s.removed = {
    name,
    salty,
    creamy,
    sharp,
    nutty,
    funky,
    words,
    shop,
    again,
    example,
  };
  s.form = "closed";
  s.selected = undefined;
  s.cheeses.remove(cheese);
});

/** Adds the cheese again, as the newest one. */
export const undo = handler<void, State>((_, s) => {
  const old = s.removed;
  if (old === undefined) return;
  s.cheeses.push({
    name: old.name,
    salty: old.salty,
    creamy: old.creamy,
    sharp: old.sharp,
    nutty: old.nutty,
    funky: old.funky,
    words: old.words,
    shop: old.shop,
    again: old.again,
    example: old.example,
  });
  s.selected = s.cheeses.at(-1);
  s.removed = undefined;
});

export const removeExamples = handler<void, State>((_, s) => {
  for (const cheese of s.cheeses.filter((row) => row.example === true)) {
    s.cheeses.remove(cheese);
  }
});
