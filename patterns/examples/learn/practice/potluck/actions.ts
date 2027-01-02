/** What the page stores, and what a guest and the host can do. */

import {
  type Default,
  handler,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import type { People } from "../../people.ts";
import type { Dish, EmptyHands, Offer, WishList } from "./dishes.ts";

export interface State extends People {
  when: Default<string, "Saturday at 5, in the garden behind number 12">;
  dishes: WishList;
  offers: Default<Offer[], []>;
  emptyHands: Default<EmptyHands[], []>;

  /** What the host took off the table last, so that it can come back. */
  dropped?: { title: string; icon: string };
}

/**
 * When two people offer the same dish at once, the server runs one event after
 * the other. The second one finds the offer of the first and is refused.
 */
export const offer = handler<{ dish: Dish }, State>(
  ({ dish }, s, { issuer }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Say who you are first.");
    }
    if (!s.dishes.includes(dish)) {
      throw new Error("That is not needed any more.");
    }
    const taken = s.offers.find((o) => o.dish === dish);
    if (taken !== undefined) {
      // The second of two quick presses finds the sender's own offer.
      if (taken.by === issuer) return;
      throw new Error("Somebody else has just offered this.");
    }
    s.offers.push({ dish, by: issuer, note: "" });
  },
);

/** Offers something that the host did not ask for. */
export const bringOther = handler<{ title: string }, State>(
  ({ title }, s, { issuer }) => {
    const trimmed = title.trim();
    if (trimmed === "") throw new Error("What do you bring?");
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Say who you are first.");
    }
    s.dishes.push({ title: trimmed, icon: "🍲", wanted: false });
    const dish = s.dishes.at(-1);
    if (dish !== undefined) s.offers.push({ dish, by: issuer, note: "" });
  },
);

export const setNote = handler<{ offer: Offer; note: string }, State>(
  ({ offer, note }, _, { issuer }) => {
    if (offer.by !== issuer) throw new Error("Somebody else brings this.");
    offer.note = note.trim();
  },
);

export const withdraw = handler<{ offer: Offer }, State>(
  ({ offer }, s, { issuer }) => {
    if (offer.by !== issuer) throw new Error("Somebody else brings this.");
    const dish = offer.dish;
    s.offers.remove(offer);
    if (!dish.wanted) s.dishes.remove(dish);
  },
);

/** Says that the sender brings nothing. It counts until they offer a dish. */
export const comeEmpty = handler<void, State>((_, s, { issuer }) => {
  if (!s.people.some((p) => p.principal === issuer)) {
    throw new Error("Say who you are first.");
  }
  if (s.emptyHands.some((e) => e.by === issuer)) return;
  s.emptyHands.push({ by: issuer });
});

/** Takes the sender off the page. What the host asked for is missing again. */
export const stayHome = handler<void, State>((_, s, { issuer }) => {
  for (const o of s.offers.filter((o) => o.by === issuer)) {
    const dish = o.dish;
    s.offers.remove(o);
    if (!dish.wanted) s.dishes.remove(dish);
  }
  for (const e of s.emptyHands.filter((e) => e.by === issuer)) {
    s.emptyHands.remove(e);
  }
  for (const p of s.people.filter((p) => p.principal === issuer)) {
    s.people.remove(p);
  }
});

export const setWhen = handler<RequiresOwner<{ when: string }>, State>(
  ({ when }, s) => {
    if (when.trim() === "") throw new Error("When and where is it?");
    s.when = when.trim();
  },
);

export const ask = handler<RequiresOwner<{ title: string }>, State>(
  ({ title }, s) => {
    const trimmed = title.trim();
    if (trimmed === "") throw new Error("What is missing?");
    s.dishes.push({ title: trimmed, icon: "🍽️", wanted: true });
  },
);

/**
 * The next dish moves up, so the second of two quick presses can take that one
 * off too. `askAgain` is for that one.
 */
export const askNoMore = handler<RequiresOwner<{ dish: Dish }>, State>(
  ({ dish }, s) => {
    if (s.offers.some((o) => o.dish === dish)) {
      throw new Error("Somebody brings this.");
    }
    s.dropped = { title: dish.title, icon: dish.icon };
    s.dishes.remove(dish);
  },
);

export const askAgain = handler<RequiresOwner<void>, State>((_, s) => {
  if (s.dropped === undefined) return;
  const { title, icon } = s.dropped;
  s.dishes.push({ title, icon, wanted: true });
  s.dropped = undefined;
});
