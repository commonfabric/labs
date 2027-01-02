/** Plays the language model, and checks that only an approved answer is saved. */

import {
  button,
  field,
  mock,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import Receipts from "./main.tsx";

export const approves = test("saves the lines after an approval", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = Receipts({ book: [] });
  return [
    mock("model", {
      ok:
        '{"shop":"Corner Market","day":"2026-12-31","lines":[{"item":"Milk","cents":318,"category":"food"},{"item":"Dish soap","cents":195,"category":"home"}],"totalCents":513}',
    }),
    ada.fills(field("Text of the receipt"), "MILK 3.18 SOAP 1.95"),
    ada.presses(button("Read the receipt")),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.reading, { shop: "Corner Market" }),
    ada.sees(page.difference, 0),
    ada.sees(page.book, []),
    ben.sees(page.waiting, false),
    ben.sees(page.reading, undefined),
    ada.sees(page.text, "MILK 3.18 SOAP 1.95"),
    ada.presses(button("Write into the book")),
    ben.sees(page.book, [
      { item: "Milk", cents: 318, category: "food", shop: "Corner Market" },
      { item: "Dish soap", cents: 195, category: "home", day: "2026-12-31" },
    ]),
    ada.sees(page.reading, undefined),
    ada.sees(page.text, ""),
    // The same proposal cannot be saved twice.
    ada.sends(page.approve, {
      reading: {
        shop: "Corner Market",
        day: "2026-12-31",
        lines: [{ item: "Milk", cents: 318, category: "food" }],
        totalCents: 318,
      },
    }).refused("handler"),
  ];
});

export const showsWhatItSaves =
  test("a name cannot look like other lines", (t) => {
    const ada = t.owner("Ada");
    const page = Receipts({ book: [] });
    return [
      mock("model", {
        ok:
          '{"shop":"Corner\\nMarket","day":"2026-12-31","lines":[{"item":"Milk\\n\\nPrinted total 3.18","cents":99900,"category":"food"}],"totalCents":318}',
      }),
      ada.presses(button("Read the receipt")),
      ada.sees(page.waiting, true),
      wait(1),
      ada.sees(page.difference, 318 - 99900),
      ada.presses(button("Write into the book")),
      ada.sees(page.book, [
        {
          item: "Milk Printed total 3.18",
          cents: 99900,
          shop: "Corner Market",
        },
      ]),
    ];
  });

export const compares = test("compares the lines with the total", (t) => {
  const ada = t.owner("Ada");
  const page = Receipts({ book: [] });
  return [
    mock("model", {
      ok:
        '{"shop":"Corner Market","day":"2026-12-31","lines":[{"item":"Milk","cents":318,"category":"food"}],"totalCents":513}',
    }),
    ada.presses(button("Read the receipt")),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.difference, 195),
    ada.presses(button("Back to the text")),
    ada.sees(page.reading, undefined),
    ada.sees(page.book, []),
  ];
});

export const reportsFailure =
  test("keeps the text when the model fails", (t) => {
    const ada = t.owner("Ada");
    const page = Receipts({ book: [] });
    return [
      mock("model", { ok: '{"shop":"Corner Market"}' }),
      mock("model", { error: "Timeout" }),
      ada.fills(field("Text of the receipt"), "MILK 3.18"),
      ada.presses(button("Read the receipt")),
      ada.sees(page.waiting, true),
      wait(1),
      ada.sees(page.problem, "Decode"),
      ada.presses(button("Read the receipt")),
      ada.sees(page.waiting, true),
      wait(1),
      ada.sees(page.problem, "Timeout"),
    ];
  });

export const checksAgain =
  test("refuses a proposal that cannot be right", (t) => {
    const ada = t.owner("Ada");
    const page = Receipts({ book: [] });
    return [
      ada.presses(button("Read the receipt")),
      ada.sends(page.approve, {
        reading: { shop: "A", day: "last week", lines: [], totalCents: 0 },
      }).refused("handler"),
      ada.sends(page.approve, {
        reading: { shop: "A", day: "2026-12-31", lines: [], totalCents: 0 },
      }).refused("handler"),
      ada.sends(page.approve, {
        reading: {
          shop: "A",
          day: "2026-02-30",
          lines: [{ item: "Milk", cents: 318, category: "food" }],
          totalCents: 318,
        },
      }).refused("handler"),
      ada.sends(page.approve, {
        reading: {
          shop: "A",
          day: "2026-12-31",
          lines: [{ item: "Milk", cents: 3.18, category: "food" }],
          totalCents: 318,
        },
      }).refused("handler"),
      ada.sees(page.book, []),
    ];
  });

export const byHand = test("takes a line without a model", (t) => {
  const ada = t.owner("Ada");
  const page = Receipts({ book: [] });
  return [
    ada.sends(page.writeDown, { line: "Bread", category: "food" })
      .refused("handler"),
    ada.sends(page.writeDown, { line: "Rye bread 3.40", category: "food" }),
    ada.sees(page.book, [{ item: "Rye bread", cents: 340 }]),
    // A comma works too, and a separator of thousands is not guessed at.
    ada.sends(page.writeDown, { line: "Käse 4,05", category: "food" }),
    ada.sends(page.writeDown, { line: "Oven 1.234,50", category: "home" })
      .refused("handler"),
    ada.sees(page.book, [{ item: "Rye bread" }, { item: "Käse", cents: 405 }]),
    ada.presses(button("Strike out Käse")),
    ada.presses(button("Strike out Rye bread")),
    ada.sees(page.book, []),
  ];
});
