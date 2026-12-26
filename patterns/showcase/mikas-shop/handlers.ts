/** Everything that anybody can do in the shop. */

import {
  handler,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

import type { Customer, Sale, Shop, Thing } from "./schemas.ts";

/** What a customer gets on the first day and every seven days after it. */
export const POCKET_MONEY = 10;

type Keeping = Pick<Shop, "keepers">;

function requireKeeper(state: PatternState<Keeping>, issuer: Principal): void {
  if (state.keepers.at(0)?.principal !== issuer) {
    throw new Error("Only the shopkeeper can do this.");
  }
}

function customerOf(
  state: PatternState<Pick<Shop, "customers">>,
  issuer: Principal,
): Customer {
  const customer = state.customers.find((c) => c.principal === issuer);
  if (customer === undefined) throw new Error("Come in first.");
  return customer;
}

/**
 * The paper frame writes a picture, and its layers go into a style. A check of
 * every character would cost more than one event may, so this looks only for
 * what could end the style, and for the longest drawing.
 */
function requirePicture(picture: string): void {
  if (picture === "") throw new Error("Draw something first.");
  if (
    !picture.startsWith("#") || picture.length > 32000 ||
    picture.includes(";")
  ) throw new Error("This is not a drawing.");
}

/** The first person to press this keeps the shop from then on. */
export const keepShop = handler<
  { empty: boolean },
  Pick<Shop, "keepers" | "things">
>(({ empty }, state, { issuer }) => {
  if (state.keepers.length > 0) {
    throw new Error("Somebody already keeps this shop.");
  }
  state.keepers.push({ principal: issuer });
  if (empty) {
    for (const thing of state.things.slice()) state.things.remove(thing);
  }
});

export const turnSign = handler<void, Keeping & Pick<Shop, "open">>(
  (_, state, { issuer }) => {
    requireKeeper(state, issuer);
    state.open = !state.open;
  },
);

type Desk = Pick<
  Shop,
  "paper" | "sheet" | "mending" | "sitter" | "price" | "drawing" | "undone"
>;

/** Goes back to the new drawing on the desk, or to an empty sheet. */
export const sitDown = handler<void, Keeping & Desk>(
  (_, state, { issuer }) => {
    requireKeeper(state, issuer);
    state.mending = undefined;
    state.sitter = undefined;
    state.drawing = true;
  },
);

/** Takes a thing from the tray to the desk. */
export const mend = handler<{ thing: Thing }, Keeping & Desk>(
  ({ thing }, state, { issuer }) => {
    requireKeeper(state, issuer);
    if (thing.place !== 0) throw new Error("Take it off the shelf first.");
    if (state.mending !== thing) {
      state.sheet = thing.picture;
      state.price = thing.price;
    }
    state.mending = thing;
    state.sitter = undefined;
    state.drawing = true;
  },
);

/** Draws a customer, over the last portrait if there is one. */
export const portray = handler<{ customer: Customer }, Keeping & Desk>(
  ({ customer }, state, { issuer }) => {
    requireKeeper(state, issuer);
    if (state.sitter !== customer) state.sheet = customer.picture;
    state.mending = undefined;
    state.sitter = customer;
    state.drawing = true;
  },
);

/** Leaves the drawing on the desk for later. */
export const standUp = handler<void, Pick<Shop, "drawing">>((_, state) => {
  state.drawing = false;
});

export const drew = handler<{ picture: string }, Desk>(
  ({ picture }, state) => {
    if (picture !== "") requirePicture(picture);
    if (state.mending === undefined && state.sitter === undefined) {
      state.paper = picture;
    } else state.sheet = picture;
  },
);

export const takeCrayon = handler<{ ink: string }, Pick<Shop, "ink">>(
  ({ ink }, state) => {
    state.ink = ink;
  },
);

export const takeWidth = handler<{ spread: number }, Pick<Shop, "spread">>(
  ({ spread }, state) => {
    state.spread = spread;
  },
);

export const undo = handler<void, Pick<Shop, "undone">>((_, state) => {
  state.undone = state.undone + 1;
});

export const setPrice = handler<{ price: number }, Pick<Shop, "price">>(
  ({ price }, state) => {
    if (price < 1 || price > 6 || price % 1 !== 0) {
      throw new Error("A thing costs one to six coins.");
    }
    state.price = price;
  },
);

/** Puts the drawing into the tray, or hands the portrait over. */
export const finish = handler<
  void,
  Keeping & Desk & Pick<Shop, "things" | "customers">
>((_, state, { issuer, utcDay }) => {
  requireKeeper(state, issuer);
  const { mending, sitter } = state;
  if (mending !== undefined) {
    if (mending.place !== 0) throw new Error("It is no longer in the tray.");
    requirePicture(state.sheet);
    mending.picture = state.sheet;
    mending.price = state.price;
  } else if (sitter !== undefined) {
    requirePicture(state.sheet);
    sitter.picture = state.sheet;
  } else {
    requirePicture(state.paper);
    state.things.push({
      picture: state.paper,
      price: state.price,
      place: 0,
      called: "",
      calledBy: "",
      day: utcDay,
    });
    state.paper = "";
  }
  state.sheet = "";
  state.price = 2;
  state.mending = undefined;
  state.sitter = undefined;
  state.drawing = false;
});

type Stock = Keeping & Pick<Shop, "things" | "sales" | "returns" | "held">;

/** Moves a thing that is still Mika's. A sold thing is out of his hands. */
function put(
  state: PatternState<Stock>,
  issuer: Principal,
  thing: Thing,
  place: number,
): void {
  requireKeeper(state, issuer);
  if (place < 0 || place > 12 || place % 1 !== 0) {
    throw new Error("There is no such compartment.");
  }
  if (!state.things.includes(thing)) throw new Error("There is no such thing.");
  if (state.sales.some((sale) => sale.thing === thing)) {
    throw new Error("It belongs to the customer who bought it.");
  }
  if (
    place > 0 &&
    state.things.some((other) =>
      other !== thing && other.place === place &&
      !state.sales.some((sale) => sale.thing === other)
    )
  ) throw new Error("Something is already there.");
  thing.place = place;
  if (place > 0) {
    for (const back of state.returns.filter((r) => r.thing === thing)) {
      back.mended = true;
    }
  }
  state.held = undefined;
}

export const place = handler<{ thing: Thing; place: number }, Stock>(
  ({ thing, place }, state, { issuer }) => {
    put(state, issuer, thing, place);
  },
);

/** Puts down the thing in Mika's hand. A drag puts it there, and so does a press. */
export const putDown = handler<{ place: number }, Stock>(
  ({ place }, state, { issuer }) => {
    const { held } = state;
    if (held !== undefined) put(state, issuer, held, place);
  },
);

export const hold = handler<{ thing: Thing }, Pick<Shop, "held">>(
  ({ thing }, state) => {
    state.held = thing;
  },
);

/** Takes a thing in the hand by a press. The next press lets go of it. */
export const pick = handler<{ thing: Thing }, Pick<Shop, "held">>(
  ({ thing }, state) => {
    state.held = state.held === thing ? undefined : thing;
  },
);

export const letGo = handler<void, Pick<Shop, "held">>((_, state) => {
  state.held = undefined;
});

/** Mika waves goodbye, and the coins fall into his jar. */
export const wave = handler<{ sale: Sale }, Keeping & Pick<Shop, "sales">>(
  ({ sale }, state, { issuer }) => {
    requireKeeper(state, issuer);
    if (!state.sales.includes(sale)) throw new Error("The customer has left.");
    sale.thanked = true;
  },
);

/** The message is the name, whether from a profile or a message field. */
export const comeIn = handler<
  { message: string },
  Pick<Shop, "customers" | "keepers">
>(({ message }, state, { issuer, utcDay }) => {
  const name = message.trim();
  if (name === "" || name.length > 40) {
    throw new Error("Tell Mika your name first.");
  }
  const keeper = state.keepers.at(0);
  if (keeper === undefined) throw new Error("Nobody keeps this shop yet.");
  if (keeper.principal === issuer) {
    throw new Error("The shopkeeper cannot be a customer.");
  }
  if (state.customers.some((c) => c.principal === issuer)) return;
  state.customers.push({
    principal: issuer,
    name,
    coins: POCKET_MONEY,
    collected: utcDay,
    picture: "",
  });
});

export const collect = handler<void, Pick<Shop, "customers">>(
  (_, state, { issuer, utcDay }) => {
    const customer = customerOf(state, issuer);
    if (utcDay - customer.collected < 7) {
      throw new Error("Pocket money comes once a week.");
    }
    customer.coins = customer.coins + POCKET_MONEY;
    customer.collected = utcDay;
  },
);

/** Pays and takes the thing in one step, so only one of two buyers gets it. */
export const buy = handler<
  { thing: Thing },
  Pick<Shop, "customers" | "things" | "sales" | "open" | "held">
>(({ thing }, state, { issuer }) => {
  const customer = customerOf(state, issuer);
  if (!state.open) throw new Error("The shop is closed.");
  if (
    !state.things.includes(thing) || thing.place === 0 ||
    state.sales.some((sale) => sale.thing === thing)
  ) throw new Error("It is no longer on the shelf.");
  if (customer.coins < thing.price) throw new Error("You need more coins.");
  customer.coins = customer.coins - thing.price;
  const last = state.sales.reduce((n, sale) => Math.max(n, sale.arrived), 0);
  state.sales.push({
    thing,
    buyer: customer,
    said: "",
    thanked: false,
    arrived: last + 1,
  });
  state.held = undefined;
});

/** Finds a purchase of the person who presses. */
function requireMine(
  state: PatternState<Pick<Shop, "sales">>,
  issuer: Principal,
  sale: Sale,
): void {
  if (!state.sales.includes(sale) || sale.buyer.principal !== issuer) {
    throw new Error("This belongs to somebody else.");
  }
}

/** Speaks to Mika about the last purchase, before he has waved goodbye. */
export const tell = handler<{ message: string }, Pick<Shop, "sales">>(
  ({ message }, state, { issuer }) => {
    const sale = state.sales.filter((s) =>
      s.buyer.principal === issuer && !s.thanked
    ).toSorted((a, b) => a.arrived - b.arrived).at(-1);
    if (sale === undefined) throw new Error("Mika has already waved.");
    const said = message.trim();
    if (said === "" || said.length > 200) {
      throw new Error("Say something short.");
    }
    sale.said = said;
  },
);

/** Writes down what Mika says the thing in the customer's hand is. */
export const describe = handler<
  { message: string },
  Pick<Shop, "customers" | "things" | "sales" | "open" | "held">
>(({ message }, state, { issuer }) => {
  const customer = customerOf(state, issuer);
  const thing = state.held;
  if (thing === undefined) throw new Error("Pick a thing up first.");
  if (!state.things.includes(thing) || thing.place === 0) {
    throw new Error("There is no such thing.");
  }
  const sale = state.sales.find((s) => s.thing === thing);
  if (sale !== undefined && sale.buyer !== customer) {
    throw new Error("This belongs to somebody else.");
  }
  if (sale === undefined && !state.open) {
    throw new Error("The shop is closed.");
  }
  const called = message.trim();
  if (called === "" || called.length > 120) {
    throw new Error("Write one short sentence.");
  }
  thing.called = called;
  thing.calledBy = customer.name;
});

/**
 * Opens the six pictures of what can be wrong with a thing. `giveBack` checks
 * whose thing it is. An event that reads shared rows runs on the server, and
 * the event after it does not see what the first one wrote for this tab.
 */
export const complain = handler<
  { sale: Sale },
  Pick<Shop, "complaint">
>(({ sale }, state) => {
  state.complaint = sale;
});

export const keepIt = handler<void, Pick<Shop, "complaint">>((_, state) => {
  state.complaint = undefined;
});

/** Gives a thing back. The coins return, and the thing goes to Mika's tray. */
export const giveBack = handler<
  { problem: number },
  Pick<Shop, "sales" | "returns" | "customers" | "complaint">
>(({ problem }, state, { issuer }) => {
  const { complaint: sale } = state;
  if (sale === undefined) throw new Error("Choose what to give back.");
  requireMine(state, issuer, sale);
  if (problem < 1 || problem > 6 || problem % 1 !== 0) {
    throw new Error("Choose what is wrong with it.");
  }
  const { thing, buyer } = sale;
  buyer.coins = buyer.coins + thing.price;
  thing.place = 0;
  state.returns.push({ thing, by: buyer, problem, words: "", mended: false });
  state.sales.remove(sale);
  state.complaint = undefined;
});

/** Adds words to the thing that this person gave back last. */
export const explain = handler<{ message: string }, Pick<Shop, "returns">>(
  ({ message }, state, { issuer }) => {
    const words = message.trim();
    if (words === "" || words.length > 200) {
      throw new Error("Say something short.");
    }
    const back = state.returns.findLast((r) =>
      r.by.principal === issuer && !r.mended && r.words === ""
    );
    if (back === undefined) throw new Error("You gave nothing back.");
    back.words = words;
  },
);

/** Puts one purchase behind another on the buyer's own shelf. */
export const arrange = handler<
  { sale: Sale; after: Sale },
  Pick<Shop, "sales">
>(({ sale, after }, state, { issuer }) => {
  requireMine(state, issuer, sale);
  requireMine(state, issuer, after);
  if (sale !== after) state.sales.moveAfter(sale, after);
});

/** Does by a press what a drag to the last thing does. */
export const moveToEnd = handler<{ sale: Sale }, Pick<Shop, "sales">>(
  ({ sale }, state, { issuer }) => {
    requireMine(state, issuer, sale);
    const last = state.sales.findLast((s) => s.buyer === sale.buyer);
    if (last !== undefined && last !== sale) state.sales.moveAfter(sale, last);
  },
);

/** Remembers which purchase its owner drags. */
export const lift = handler<{ sale: Sale }, Pick<Shop, "lifted">>(
  ({ sale }, state) => {
    state.lifted = sale;
  },
);

export const dropAfter = handler<
  { sale: Sale },
  Pick<Shop, "sales" | "lifted">
>(({ sale }, state, { issuer }) => {
  const { lifted } = state;
  if (lifted === undefined) return;
  requireMine(state, issuer, lifted);
  requireMine(state, issuer, sale);
  if (lifted !== sale) state.sales.moveAfter(lifted, sale);
  state.lifted = undefined;
});
