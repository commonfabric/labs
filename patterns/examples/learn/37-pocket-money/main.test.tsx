/** Checks that money leaves the jar only after the press of a parent. */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import Profile from "../testing/profile.tsx";
import PocketMoney from "./main.tsx";

export const approves = test("a parent approves what a child asks", (t) => {
  const ada = t.owner("Ada");
  const milo = t.writer("Milo");
  const page = PocketMoney({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    milo.sends(page.join, { name: "Milo" }),
    milo.sees(page.left, 2350),
    milo.fills(field("What you would like"), "Comic book"),
    milo.fills(field("Amount"), "4.50"),
    milo.presses(button("Ask")),
    // A browser submits the form with the same press, and that empties it.
    milo.presses(control("form", "Ask for something")),
    milo.presses(button("Ask")),
    milo.lacks(button("Give Milo $4.50 for Comic book")),
    ada.presses(button("Give Milo $4.50 for Comic book")),
    milo.sees(page.left, 1900),
    // The wish stays in its place, and a second press does nothing.
    milo.sees(page.asks, [{ what: "Comic book", given: true }]),
    ada.presses(button("Give Milo $4.50 for Comic book")).refused("evidence"),
    milo.sees(page.purchases, [{
      what: "Comic book",
      cents: 450,
      name: "Milo",
      approvedBy: "Ada",
    }]),
    milo.sees(control("note", "Purchase").all.textContent, [
      "Comic book for Milo, approved by Ada−$4.50",
    ]),
    milo.sends(page.ask, { what: "Stickers", price: "3" }),
    milo.sees(page.asks, [{ what: "Stickers", given: false }]),
  ];
});

export const evidence = test("nobody spends without the press", (t) => {
  const ada = t.owner("Ada");
  const milo = t.writer("Milo");
  const page = PocketMoney({});
  return [
    milo.sends(page.join, { name: "Milo" }),
    milo.sends(page.ask, { what: "Drum kit", price: "20" }),
    // Milo is no parent, and the event of a parent without a press is not
    // enough either.
    milo.sends(page.approve, ({ read }) => ({ ask: read(page.asks)[0] }))
      .refused("role"),
    ada.sends(page.approve, ({ read }) => ({ ask: read(page.asks)[0] }))
      .refused("evidence"),
    // A press that was made for something else does not count.
    ada.reviews(
      page.approve,
      ({ read }) => ({ ask: read(page.asks)[0] }),
      "PutIn",
      "PocketMoney",
      ["PocketMoney"],
    ).refused("evidence"),
    ada.sees(page.left, 2350),
    ada.sees(page.purchases, []),
  ];
});

export const limits = test("the jar cannot be overdrawn", (t) => {
  const ada = t.owner("Ada");
  const milo = t.writer("Milo");
  const page = PocketMoney({
    deposits: [{ what: "Weekly money", cents: 500 }],
  });
  return [
    milo.sends(page.join, { name: "Milo" }),
    milo.sends(page.ask, { what: "Stickers", price: "3" }),
    milo.sends(page.ask, { what: "Cinema", price: "4,5" }),
    ada.presses(button("Give Milo $3.00 for Stickers")),
    ada.sees(page.left, 200),
    // The page offers no button for this, so there is nothing to press and a
    // record of a press cannot match.
    ada.lacks(button("Give Milo $4.50 for Cinema")),
    ada.reviews(
      page.approve,
      ({ read }) => ({ ask: read(page.asks)[1] }),
      "Approve",
      "PocketMoney",
      ["PocketMoney"],
    ).refused("evidence"),
    ada.presses(button("Not now")),
    milo.sees(page.asks, [
      { what: "Stickers", given: true },
      { what: "Cinema", cents: 450, declined: true },
    ]),
    milo.presses(button("Take back")),
    milo.sees(page.asks, [{ what: "Stickers" }]),
  ];
});

export const visitor = test("a reader only looks", (t) => {
  const ada = t.owner("Ada");
  const milo = t.writer("Milo");
  const kim = t.reader("Kim");
  const page = PocketMoney({});
  return [
    milo.sends(page.join, { name: "Milo" }),
    milo.sends(page.ask, { what: "Kite", price: "5" }),
    ada.sees(button("Give Milo $5.00 for Kite").count, 1),
    kim.lacks(button("Give Milo $5.00 for Kite")),
    kim.sends(page.ask, { what: "Kite", price: "5" }).refused("handler"),
    kim.sees(page.left, 2350),
  ];
});

export const deposits = test("only a parent puts money in", (t) => {
  const ada = t.owner("Ada");
  const milo = t.writer("Milo");
  const page = PocketMoney({ deposits: [] });
  return [
    ada.sends(page.join, { name: "Ada" }),
    milo.sends(page.putIn, { what: "Found it", price: "50" }).refused("role"),
    milo.sends(page.payWeek, undefined).refused("role"),
    ada.presses(button("Put in this week's $5.00")),
    ada.fills(field("Where it comes from"), "Raking the leaves"),
    ada.fills(field("Amount"), "a lot"),
    ada.presses(button("Put it in")).refused("handler"),
    ada.fills(field("Amount"), "2.5"),
    ada.presses(button("Put it in")),
    milo.sees(page.left, 750),
  ];
});

export const weekly = test("the weekly money comes once a week", (t) => {
  const ada = t.owner("Ada");
  const page = PocketMoney({ deposits: [] });
  return [
    // Two quick presses.
    ada.sends(page.payWeek, undefined),
    ada.sends(page.payWeek, undefined),
    ada.sees(page.left, 500),
    ada.lacks(button("Put in this week's $5.00")),
    wait({ days: 7 }),
    ada.presses(button("Put in this week's $5.00")),
    ada.sees(page.left, 1000),
  ];
});

export const owns = test("only the person who asked takes it back", (t) => {
  const ada = t.owner("Ada");
  const milo = t.writer("Milo");
  const page = PocketMoney({});
  return [
    milo.sends(page.join, { name: "Milo" }),
    milo.sends(page.ask, { what: "Kite", price: "5" }),
    ada.sends(page.takeBack, ({ read }) => ({ ask: read(page.asks)[0] }))
      .refused("handler"),
    milo.sees(page.asks, [{ what: "Kite" }]),
    // A child declines nothing, also not the wish of a brother or sister.
    milo.sends(page.decline, ({ read }) => ({ ask: read(page.asks)[0] }))
      .refused("role"),
    milo.sends(page.takeBack, ({ read }) => ({ ask: read(page.asks)[0] })),
    milo.sees(page.asks, []),
  ];
});

export const hidden = test("a profile can become private later", (t) => {
  const ada = t.owner("Ada");
  const profile = Profile({});
  const page = PocketMoney({ profile });
  return [
    ada.sends(profile.rename, { displayName: "Ada" }),
    ada.sends(page.join, {}),
    ada.sends(profile.hide, undefined),
    ada.sends(page.ask, { what: "Kite", price: "5" }),
    ada.presses(button("Give Ada $5.00 for Kite", page)),
    ada.sees(page.purchases, [{ name: "Ada", approvedBy: "Ada" }]),
  ];
});
