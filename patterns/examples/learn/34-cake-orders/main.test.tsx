/** Checks that one notice follows the last step, whoever takes it. */

import { button, test } from "@commonfabric/pattern-language/test";
import CakeOrders from "./main.tsx";

export const tells = test("tells once when the last step is done", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const shop = CakeOrders({});
  return [
    ben.presses(button("Lemon drizzle")),
    ben.sends(shop.order, { flavor: "lemon", occasion: " Picnic " }),
    ada.sees(shop.orders, [{ flavor: "lemon", occasion: "Picnic" }]),
    ada.presses(button("Cake iced")),
    ben.presses(button("Box folded")),
    ada.sees(shop.notices, []),

    // Ada happens to take the last step. Nobody presses a button for Ben.
    ada.presses(button("Card written")),
    ada.sees(shop.notices, [{ order: { occasion: "Picnic" } }]),
    ada.lacks(button("Card written")),
    ada.lacks(button("Collected")),
    ben.presses(button("Collected")),
    ada.sees(shop.notices, []),
    ada.sees(shop.orders, []),
  ];
});

export const staysOne = test("tells a single time for each cake", (t) => {
  const ada = t.owner("Ada");
  const shop = CakeOrders({});
  return [
    ada.sends(shop.order, { flavor: "chocolate", occasion: "Noor turns six" }),
    ada.presses(button("Cake iced")),
    ada.presses(button("Card written")),
    ada.presses(button("Box folded")),
    ada.sees(shop.notices, (rows) => rows.length === 1),
    // The box is unfolded and folded again. The order is ready twice.
    ada.sends(
      shop.mark,
      ({ read }) => ({ order: read(shop.orders)[0], step: "box", done: false }),
    ),
    ada.sends(
      shop.mark,
      ({ read }) => ({ order: read(shop.orders)[0], step: "box", done: true }),
    ),
    ada.sees(shop.notices, (rows) => rows.length === 1),
  ];
});

export const together = test("two people mark the same step", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const shop = CakeOrders({});
  return [
    ada.sends(shop.order, { flavor: "lemon", occasion: "Picnic" }),
    // Both pages showed the step as open when Ada and Ben pressed it.
    ada.sends(
      shop.mark,
      ({ read }) => ({ order: read(shop.orders)[0], step: "iced", done: true }),
    ),
    ben.sends(
      shop.mark,
      ({ read }) => ({ order: read(shop.orders)[0], step: "iced", done: true }),
    ),
    ada.sees(shop.orders, [{ iced: true, card: false, box: false }]),
    ben.presses(button("Cake iced")),
    ada.sees(shop.orders, [{ iced: false }]),
  ];
});

export const needsOccasion = test("asks what the cake is for", (t) => {
  const ada = t.owner("Ada");
  const shop = CakeOrders({});
  return [
    ada.sends(shop.order, { flavor: "lemon", occasion: "  " })
      .refused("handler"),
    ada.sees(shop.orders, []),
  ];
});

export const early = test("no notice before the cake is ready", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const shop = CakeOrders({});
  return [
    ada.sends(shop.order, { flavor: "lemon", occasion: "Picnic" }),
    ben.sends(shop.tell, ({ read }) => ({ order: read(shop.orders)[0] })),
    ada.sees(shop.notices, []),
    ben.presses(button("Cake iced")),
    ben.presses(button("Card written")),
    ben.presses(button("Box folded")),
    ben.sends(shop.tell, ({ read }) => ({ order: read(shop.orders)[0] })),
    ada.sees(shop.notices, (rows) => rows.length === 1),
  ];
});

export const collects = test("only the customer collects a cake", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const shop = CakeOrders({});
  return [
    ben.sends(shop.order, { flavor: "lemon", occasion: "Picnic" }),
    ada.presses(button("Cake iced")),
    ada.presses(button("Card written")),
    ada.presses(button("Box folded")),
    ada.sends(
      shop.collect,
      ({ read }) => ({ notice: read(shop.notices)[0] }),
    ).refused("handler"),
    ada.sees(shop.orders, (rows) => rows.length === 1),
    ben.sends(
      shop.collect,
      ({ read }) => ({ notice: read(shop.notices)[0] }),
    ),
    ada.sees(shop.orders, []),
  ];
});
