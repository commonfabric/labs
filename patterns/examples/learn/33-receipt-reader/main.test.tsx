/** Plays the language model, and checks that only an approved answer is saved. */

import {
  button,
  control,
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

export const marksFractions =
  test("shows no amount that is a fraction", (t) => {
    const ada = t.owner("Ada");
    const page = Receipts({ book: [] });
    return [
      mock("model", {
        ok:
          '{"shop":"Corner Market","day":"2026-12-31","lines":[{"item":"Milk","cents":3.18,"category":"food"}],"totalCents":318}',
      }),
      ada.presses(button("Read the receipt")),
      ada.sees(page.waiting, true),
      wait(1),
      ada.sees(
        control("pre", "", page).textContent,
        "Corner Market\n2026-12-31\n\nMilk             food          ?\n\nPrinted total               3.18",
      ),
      ada.presses(button("Write into the book")).refused("handler"),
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
    ada.sees(page.total, 340),
    ada.presses(button("Count Käse again")),
    ada.sees(page.total, 745),
  ];
});

export const thousands = test("does not guess where an amount begins", (t) => {
  const ada = t.owner("Ada");
  const page = Receipts({ book: [] });
  return [
    ada.sends(page.writeDown, { line: "Oven 1 234,50", category: "home" })
      .refused("handler"),
    ada.sends(page.writeDown, { line: "Oven 1234,50", category: "home" }),
    ada.sends(page.writeDown, { line: "Oven 1: 234,50", category: "home" }),
    ada.sends(page.writeDown, { line: "Stamps 10 12.50", category: "other" }),
    ada.sees(page.book, [
      { item: "Oven", cents: 123450 },
      { item: "Oven 1:", cents: 23450 },
      { item: "Stamps 10", cents: 1250 },
    ]),
  ];
});

export const quick = test("asks once for two quick presses", (t) => {
  const ada = t.owner("Ada");
  const page = Receipts({});
  return [
    // The page still showed the first state when the second press came.
    ada.sends(page.read, { attempt: 0 }),
    ada.sends(page.read, { attempt: 0 }),
    ada.sees(page.attempt, 1),
  ];
});

export const pages = test("shows the latest 50 lines first", (t) => {
  const ada = t.owner("Ada");
  const page = Receipts({
    book: [
      { item: "1", cents: 5, category: "food", shop: "", day: "2026-12-01" },
      { item: "2", cents: 5, category: "food", shop: "", day: "2026-12-01" },
      { item: "3", cents: 5, category: "food", shop: "", day: "2026-12-02" },
      { item: "4", cents: 5, category: "food", shop: "", day: "2026-12-02" },
      { item: "5", cents: 5, category: "food", shop: "", day: "2026-12-03" },
      { item: "6", cents: 5, category: "food", shop: "", day: "2026-12-03" },
      { item: "7", cents: 5, category: "food", shop: "", day: "2026-12-04" },
      { item: "8", cents: 5, category: "food", shop: "", day: "2026-12-04" },
      { item: "9", cents: 5, category: "food", shop: "", day: "2026-12-05" },
      { item: "10", cents: 5, category: "food", shop: "", day: "2026-12-05" },
      { item: "11", cents: 5, category: "food", shop: "", day: "2026-12-06" },
      { item: "12", cents: 5, category: "food", shop: "", day: "2026-12-06" },
      { item: "13", cents: 5, category: "food", shop: "", day: "2026-12-07" },
      { item: "14", cents: 5, category: "food", shop: "", day: "2026-12-07" },
      { item: "15", cents: 5, category: "food", shop: "", day: "2026-12-08" },
      { item: "16", cents: 5, category: "food", shop: "", day: "2026-12-08" },
      { item: "17", cents: 5, category: "food", shop: "", day: "2026-12-09" },
      { item: "18", cents: 5, category: "food", shop: "", day: "2026-12-09" },
      { item: "19", cents: 5, category: "food", shop: "", day: "2026-12-10" },
      { item: "20", cents: 5, category: "food", shop: "", day: "2026-12-10" },
      { item: "21", cents: 5, category: "food", shop: "", day: "2026-12-11" },
      { item: "22", cents: 5, category: "food", shop: "", day: "2026-12-11" },
      { item: "23", cents: 5, category: "food", shop: "", day: "2026-12-12" },
      { item: "24", cents: 5, category: "food", shop: "", day: "2026-12-12" },
      { item: "25", cents: 5, category: "food", shop: "", day: "2026-12-13" },
      { item: "26", cents: 5, category: "food", shop: "", day: "2026-12-13" },
      { item: "27", cents: 5, category: "food", shop: "", day: "2026-12-14" },
      { item: "28", cents: 5, category: "food", shop: "", day: "2026-12-14" },
      { item: "29", cents: 5, category: "food", shop: "", day: "2026-12-15" },
      { item: "30", cents: 5, category: "food", shop: "", day: "2026-12-15" },
      { item: "31", cents: 5, category: "food", shop: "", day: "2026-12-16" },
      { item: "32", cents: 5, category: "food", shop: "", day: "2026-12-16" },
      { item: "33", cents: 5, category: "food", shop: "", day: "2026-12-17" },
      { item: "34", cents: 5, category: "food", shop: "", day: "2026-12-17" },
      { item: "35", cents: 5, category: "food", shop: "", day: "2026-12-18" },
      { item: "36", cents: 5, category: "food", shop: "", day: "2026-12-18" },
      { item: "37", cents: 5, category: "food", shop: "", day: "2026-12-19" },
      { item: "38", cents: 5, category: "food", shop: "", day: "2026-12-19" },
      { item: "39", cents: 5, category: "food", shop: "", day: "2026-12-20" },
      { item: "40", cents: 5, category: "food", shop: "", day: "2026-12-20" },
      { item: "41", cents: 5, category: "food", shop: "", day: "2026-12-21" },
      { item: "42", cents: 5, category: "food", shop: "", day: "2026-12-21" },
      { item: "43", cents: 5, category: "food", shop: "", day: "2026-12-22" },
      { item: "44", cents: 5, category: "food", shop: "", day: "2026-12-22" },
      { item: "45", cents: 5, category: "food", shop: "", day: "2026-12-23" },
      { item: "46", cents: 5, category: "food", shop: "", day: "2026-12-23" },
      { item: "47", cents: 5, category: "food", shop: "", day: "2026-12-24" },
      { item: "48", cents: 5, category: "food", shop: "", day: "2026-12-24" },
      { item: "49", cents: 5, category: "food", shop: "", day: "2026-12-25" },
      { item: "50", cents: 5, category: "food", shop: "", day: "2026-12-25" },
      { item: "51", cents: 5, category: "food", shop: "", day: "2026-12-26" },
      { item: "52", cents: 5, category: "food", shop: "", day: "2026-12-26" },
    ],
  });
  return [
    ada.sees(page.total, 260),
    ada.sees(button("Strike out 52").count, 1),
    ada.sees(button("Strike out 3").count, 1),
    ada.lacks(button("Strike out 2")),
    ada.presses(button("Show more")),
    ada.sees(button("Strike out 52").count, 1),
    ada.sees(button("Strike out 2").count, 1),
    ada.lacks(button("Show more")),
  ];
});
