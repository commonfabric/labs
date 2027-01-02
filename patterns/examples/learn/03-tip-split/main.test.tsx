/** Changes the bill, the tip and the table, and checks what each person pays. */

import { button, field, test } from "@commonfabric/pattern-language/test";
import TipSplit from "./main.tsx";

export const splits = test("splits the bill and the tip", (t) => {
  const ada = t.owner("Ada");
  const table = TipSplit({});
  return [
    ada.sees(table.share, "$33.24"),
    ada.fills(field("Bill in dollars"), "120"),
    ada.presses(button("20% tip")),
    ada.presses(button("One person more")),
    ada.sees(table.share, "$36.00"),
  ];
});

export const roundsUp = test("rounds each share up to a cent", (t) => {
  const ada = t.owner("Ada");
  const table = TipSplit({});
  return [
    ada.fills(field("Bill in dollars"), "10"),
    ada.presses(button("15% tip")),
    ada.sees(table.share, "$3.84"),
  ];
});

export const needsAmount = test("prints nothing for other text", (t) => {
  const ada = t.owner("Ada");
  const table = TipSplit({});
  return [
    ada.fills(field("Bill in dollars"), "a lot"),
    ada.sees(table.share, undefined),
    ada.fills(field("Bill in dollars"), ""),
    ada.sees(table.share, undefined),
    ada.fills(field("Bill in dollars"), "-20"),
    ada.sees(table.share, undefined),
    ada.fills(field("Bill in dollars"), "0.001"),
    ada.sees(table.share, undefined),
    ada.fills(field("Bill in dollars"), "30"),
    ada.sees(table.share, "$11.80"),
  ];
});

export const ownNumbers =
  test("keeps the numbers of each person apart", (t) => {
    const ada = t.owner("Ada");
    const ben = t.reader("Ben");
    const table = TipSplit({});
    return [
      ada.fills(field("Bill in dollars"), "30"),
      ada.sees(table.share, "$11.80"),
      ben.sees(table.share, "$33.24"),
      ben.presses(button("One person less")),
      ben.sees(table.share, "$49.86"),
      ada.sees(table.share, "$11.80"),
    ];
  });

export const needsSomebody = test("keeps one person at the table", (t) => {
  const ada = t.owner("Ada");
  const table = TipSplit({});
  return [
    ada.presses(button("One person less")),
    ada.presses(button("One person less")),
    ada.presses(button("One person less")),
    ada.sees(table.share, "$99.71"),
  ];
});
