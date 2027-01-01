import { button, test, wait } from "@commonfabric/pattern-language/test";

import MikasShop from "./main.tsx";

export const buying = test("moves a thing and its coins in one step", (t) => {
  const mika = t.owner("Mika");
  const irma = t.writer("Irma");
  const theo = t.writer("Theo");
  const shop = MikasShop({});
  return [
    mika.sends(shop.keepShop, { empty: false }),
    irma.sends(shop.comeIn, { message: "Irma" }),
    theo.sends(shop.comeIn, { message: "Theo" }),
    irma.presses(button("The moon from behind., 5 coins")),
    irma.presses(button("Buy for 5 coins")),
    irma.sees(shop.customers, [
      { name: "Irma", coins: 5 },
      { name: "Theo", coins: 10 },
    ]),
    theo.sees(shop.things, (rows) => rows.length === 8),
    theo.sends(shop.buy, ({ read }) => ({
      thing: read(shop.sold)[0],
    })).refused("handler"),
    irma.sends(shop.buy, ({ read }) => ({ thing: read(shop.things)[4] })),
    irma.sends(shop.buy, ({ read }) => ({
      thing: read(shop.things)[0],
    })).refused("handler"),
  ];
});

export const owning = test("leaves a sold thing to its buyer alone", (t) => {
  const mika = t.owner("Mika");
  const irma = t.writer("Irma");
  const theo = t.writer("Theo");
  const shop = MikasShop({});
  return [
    mika.sends(shop.keepShop, { empty: false }),
    irma.sends(shop.comeIn, { message: "Irma" }),
    theo.sends(shop.comeIn, { message: "Theo" }),
    irma.sends(shop.buy, ({ read }) => ({ thing: read(shop.things)[3] })),
    mika.sends(shop.place, ({ read }) => ({
      thing: read(shop.sold)[0],
      place: 0,
    })).refused("handler"),
    theo.sends(shop.complain, ({ read }) => ({ sale: read(shop.sales)[0] })),
    theo.sends(shop.giveBack, { problem: 1 }).refused("handler"),
    theo.sends(shop.keepShop, { empty: true }).refused("handler"),
    theo.sends(shop.turnSign, undefined).refused("handler"),
  ];
});

export const closing =
  test("shows nobody else the shelf of a closed shop", (t) => {
    const mika = t.owner("Mika");
    const irma = t.writer("Irma");
    const shop = MikasShop({});
    return [
      mika.sends(shop.keepShop, { empty: false }),
      irma.sends(shop.comeIn, { message: "Irma" }),
      mika.sees(
        button("The shop is open. Close it.").all["data-pending-text"],
        ["→ 🔒"],
      ),
      mika.presses(button("The shop is open. Close it.")),
      irma.sees(shop.things, []),
      mika.sees(shop.things, (rows) => rows.length === 9),
      mika.sees(
        button("The shop is closed. Open it.").all["data-pending-text"],
        ["→ 🔓"],
      ),
      mika.presses(button("The shop is closed. Open it.")),
      irma.sees(shop.things, (rows) => rows.length === 9),
    ];
  });

export const shutOut =
  test("lets nobody write about a thing in a closed shop", (t) => {
    const mika = t.owner("Mika");
    const irma = t.writer("Irma");
    const shop = MikasShop({});
    return [
      mika.sends(shop.keepShop, { empty: false }),
      irma.sends(shop.comeIn, { message: "Irma" }),
      irma.presses(button("The moon from behind., 5 coins")),
      mika.presses(button("The shop is open. Close it.")),
      irma.sends(shop.describe, { message: "A cheese." }).refused("handler"),
      mika.presses(button("The shop is closed. Open it.")),
      irma.sends(shop.describe, { message: "The moon's neck." }),
    ];
  });

export const unkept = test("lets nobody in before there is a keeper", (t) => {
  const mika = t.owner("Mika");
  const irma = t.writer("Irma");
  const shop = MikasShop({});
  return [
    irma.sends(shop.comeIn, { message: "Irma" }).refused("handler"),
    mika.sends(shop.keepShop, { empty: true }),
    irma.sends(shop.comeIn, { message: "Irma" }),
  ];
});

export const serving =
  test("serves in the order of the sales, not of a shelf", (t) => {
    const mika = t.owner("Mika");
    const irma = t.writer("Irma");
    const theo = t.writer("Theo");
    const shop = MikasShop({});
    return [
      mika.sends(shop.keepShop, { empty: false }),
      irma.sends(shop.comeIn, { message: "Irma" }),
      theo.sends(shop.comeIn, { message: "Theo" }),
      // A puddle for Irma, a box of wind for Theo, then a hole for Irma.
      irma.sends(shop.buy, ({ read }) => ({ thing: read(shop.things)[0] })),
      theo.sends(shop.buy, ({ read }) => ({ thing: read(shop.things)[0] })),
      irma.sends(shop.buy, ({ read }) => ({ thing: read(shop.things)[1] })),
      irma.sends(shop.arrange, ({ read }) => ({
        sale: read(shop.sales)[0],
        after: read(shop.sales)[2],
      })),
      irma.sees(shop.sales, [{ arrived: 2 }, { arrived: 3 }, { arrived: 1 }]),
      irma.sends(shop.tell, { message: "Who lives in it?" }),
      irma.sees(shop.sales, [
        { said: "" },
        { said: "Who lives in it?" },
        { said: "" },
      ]),
      mika.presses(button("Wave to Irma")),
      mika.presses(button("Wave to Theo")),
      mika.presses(button("Wave to Irma")),
      mika.sees(shop.sales, (rows) => rows.every((row) => row.thanked)),
    ];
  });

export const drawing =
  test("sells only what Mika has put on the shelf", (t) => {
    const mika = t.owner("Mika");
    const irma = t.writer("Irma");
    const shop = MikasShop({});
    return [
      mika.sends(shop.keepShop, { empty: true }),
      irma.sends(shop.comeIn, { message: "Irma" }),
      mika.presses(button("Draw something new")),
      mika.sends(shop.drew, { picture: "#27c12em 45em 0 3em,1em 2em #d43" }),
      irma.sees(shop.paper, ""),
      mika.sends(shop.setPrice, { price: 3 }),
      mika.presses(button("Finished. Put it into the tray.")),
      mika.sees(shop.tray, [{ price: 3, place: 0 }]),
      irma.sees(shop.tray, []),
      irma.sees(shop.things, []),
      mika.presses(button("Put on the shelf: A drawing, 3 coins")),
      mika.presses(button("Put it into compartment 7")),
      irma.sees(shop.things, [{ price: 3, place: 7 }]),
      mika.sends(shop.place, ({ read }) => ({
        thing: read(shop.things)[0],
        place: 0,
      })),
      irma.sees(shop.things, []),
      irma.sees(shop.tray, []),
    ];
  });

export const pictures = test("stores nothing but a drawing", (t) => {
  const mika = t.owner("Mika");
  const shop = MikasShop({});
  return [
    mika.sends(shop.keepShop, { empty: true }),
    mika.sends(shop.drew, {
      picture: "#27c12em 45em;background:red",
    }).refused("handler"),
    mika.sends(shop.drew, { picture: "a puddle" }).refused("handler"),
    mika.sends(shop.finish, undefined).refused("handler"),
  ];
});

export const portrait = test("hands a portrait to the customer", (t) => {
  const mika = t.owner("Mika");
  const irma = t.writer("Irma");
  const shop = MikasShop({});
  return [
    mika.sends(shop.keepShop, { empty: false }),
    irma.sends(shop.comeIn, { message: "Irma" }),
    mika.sends(shop.drew, { picture: "#27c12em 45em" }),
    mika.presses(button("Draw Irma")),
    mika.sends(shop.drew, { picture: "#99a50em 60em" }),
    mika.presses(button("Finished. Hand over the portrait.")),
    irma.sees(shop.customers, [{ name: "Irma", picture: "#99a50em 60em" }]),
    mika.sees(shop.paper, "#27c12em 45em"),
  ];
});

export const talking = test("lets a customer speak until Mika waves", (t) => {
  const mika = t.owner("Mika");
  const irma = t.writer("Irma");
  const shop = MikasShop({});
  return [
    mika.sends(shop.keepShop, { empty: false }),
    irma.sends(shop.comeIn, { message: "Irma" }),
    irma.sends(shop.buy, ({ read }) => ({ thing: read(shop.things)[3] })),
    irma.sends(shop.tell, { message: "Who lives in it?" }),
    mika.sees(shop.sales, [{ said: "Who lives in it?", thanked: false }]),
    mika.presses(button("Wave to Irma")),
    irma.sees(shop.sales, [{ thanked: true }]),
    irma.sends(shop.tell, { message: "Hello?" }).refused("handler"),
  ];
});

export const returning =
  test("takes a sleeping thing back and mends it", (t) => {
    const mika = t.owner("Mika");
    const irma = t.writer("Irma");
    const theo = t.writer("Theo");
    const shop = MikasShop({});
    return [
      mika.sends(shop.keepShop, { empty: false }),
      irma.sends(shop.comeIn, { message: "Irma" }),
      theo.sends(shop.comeIn, { message: "Theo" }),
      irma.sends(shop.buy, ({ read }) => ({ thing: read(shop.things)[6] })),
      irma.sends(shop.complain, ({ read }) => ({ sale: read(shop.sales)[0] })),
      irma.sends(shop.giveBack, { problem: 2 }),
      irma.sends(shop.explain, { message: "Even at noon." }),
      irma.sends(shop.explain, { message: "Again." }).refused("handler"),
      irma.sees(shop.customers, [{ coins: 10 }, { coins: 10 }]),
      irma.sees(shop.sales, []),
      mika.sees(shop.tray, [{ place: 0, price: 3 }]),
      mika.sees(shop.returns, [{
        problem: 2,
        words: "Even at noon.",
        mended: false,
      }]),
      mika.sends(shop.place, ({ read }) => ({
        thing: read(shop.tray)[0],
        place: 12,
      })),
      theo.sees(shop.returns, [{ problem: 2, mended: true }]),
      theo.sends(shop.buy, ({ read }) => ({ thing: read(shop.things)[8] })),
    ];
  });

export const describing = test("writes down what Mika says", (t) => {
  const mika = t.owner("Mika");
  const irma = t.writer("Irma");
  const shop = MikasShop({});
  return [
    mika.sends(shop.keepShop, { empty: false }),
    irma.sends(shop.comeIn, { message: "Irma" }),
    irma.presses(
      button("Half a rainbow. He is keeping the other half., 4 coins"),
    ),
    irma.sends(shop.describe, { message: "The half with the purple." }),
    mika.sees(
      shop.things,
      (rows) =>
        rows.some((row) =>
          row.called === "The half with the purple." && row.calledBy === "Irma"
        ),
    ),
  ];
});

export const pocketMoney = test("pays ten coins once a week", (t) => {
  const mika = t.owner("Mika");
  const irma = t.writer("Irma");
  const shop = MikasShop({});
  return [
    mika.sends(shop.keepShop, { empty: false }),
    irma.sends(shop.comeIn, { message: "Irma" }),
    irma.sends(shop.collect, undefined).refused("handler"),
    wait({ days: 7 }),
    irma.presses(button("Collect this week's ten coins")),
    irma.sees(shop.customers, [{ coins: 20 }]),
    irma.sends(shop.collect, undefined).refused("handler"),
  ];
});
