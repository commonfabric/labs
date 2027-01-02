/** Imports statements and checks what is new, known or unreadable. */

import {
  button,
  control,
  field,
  including,
  test,
} from "@commonfabric/pattern-language/test";
import BankImport from "./main.tsx";

export const readsTheSample = test("previews a statement and saves it", (t) => {
  const ada = t.owner("Ada");
  const bank = BankImport({});
  return [
    ada.sees(bank.month, "2026-11"),
    ada.sees(bank.spent, 156690),
    ada.lacks(button("Save")),

    ada.presses(button("Try it with a sample statement")),
    ada.sees(bank.known, 2),
    ada.sees(bank.problems, [
      { place: "Line 13", reason: '"2026-12-32" is not a date.' },
      { place: "Line 17", reason: '"see receipt" is not an amount.' },
    ]),
    // The preview has changed nothing yet.
    ada.sees(bank.spent, 156690),

    ada.presses(button("Save 14 payments")),
    ada.sees(bank.month, "2026-12"),
    ada.sees(bank.spent, 168815),
    ada.sees(bank.received, 284000),
    ada.sees(bank.found, []),
    ada.sees(bank.problems, []),

    ada.presses(button("Earlier month")),
    ada.sees(bank.month, "2026-11"),
    ada.sees(bank.spent, 156690),
  ];
});

export const skipsKnown = test("does not save a statement twice", (t) => {
  const ada = t.owner("Ada");
  const bank = BankImport({ payments: [] });
  return [
    ada.presses(button("Try it with a sample statement")),
    ada.presses(button("Save 16 payments")),
    ada.presses(button("Try it with a sample statement")),
    ada.sees(bank.known, 16),
    ada.sees(bank.found, []),
    ada.lacks(button("Save")),
    ada.sends(bank.save, undefined).refused("handler"),
  ];
});

export const countsEqual =
  test("keeps equal payments of one day apart", (t) => {
    const ada = t.owner("Ada");
    const bank = BankImport({ payments: [] });
    return [
      ada.fills(
        field("Statement"),
        "Date,Payee,Amount\n2026-12-05,Cafe,-4.20\n2026-12-05,Cafe,-4.20",
      ),
      ada.presses(button("Read it")),
      ada.presses(button("Save 2 payments")),
      ada.fills(
        field("Statement"),
        "Date,Payee,Amount\n2026-12-05,Cafe,-4.20\n2026-12-05,Cafe,-4.20\n2026-12-05,Cafe,-4.20",
      ),
      ada.presses(button("Read it")),
      ada.sees(bank.known, 2),
      ada.presses(button("Save 1 payment")),
      ada.sees(bank.spent, 1260),
    ];
  });

export const readsQuotes = test("reads fields in quotation marks", (t) => {
  const ada = t.owner("Ada");
  const bank = BankImport({ payments: [] });
  return [
    ada.fills(
      field("Statement"),
      'Date,Payee,Amount\r\n2026-12-03,"Ferro, Pizza ""& Wine""","-1,037.50"\r\n\r\n2026-12-04,"Two\nlines",-3\r\n2026-12-05,Too,many,fields\r\n2026-12-06,"Never closed,-5',
    ),
    ada.presses(button("Read it")),
    ada.sees(bank.found, [
      {
        day: "2026-12-03",
        payee: 'Ferro, Pizza "& Wine"',
        spent: 103750,
        category: "Eating out",
      },
      { day: "2026-12-04", payee: "Two\nlines", spent: 300 },
    ]),
    ada.sees(bank.problems, [
      { place: "Line 6", reason: "It has 4 fields instead of 3." },
      {
        place: "Line 7",
        reason: "A quotation mark opens here and never closes.",
      },
    ]),
  ];
});

export const readsOtherForms = test("reads semicolons and commas", (t) => {
  const ada = t.owner("Ada");
  const bank = BankImport({ payments: [] });
  return [
    ada.fills(
      field("Statement"),
      "Amount;Date;Payee\n-1.234,50;24.12.2026;Bike Shop\n0,5;1.2.2026;Refund\n-3;31.02.2026;No such day",
    ),
    ada.presses(button("Read it")),
    ada.sees(bank.found, [
      { day: "2026-12-24", spent: 123450, category: "Transport" },
      { day: "2026-02-01", spent: -50, category: "Income" },
    ]),
    ada.sees(bank.problems, [{ reason: '"31.02.2026" is not a date.' }]),
    ada.fills(field("Statement"), "When,What\n2026-12-24,Bike"),
    ada.presses(button("Read it again")),
    ada.sees(bank.found, []),
    ada.sees(bank.problems, [{ place: "Line 1" }]),
  ];
});

export const readsJson = test("reads JSON and keeps the good items", (t) => {
  const ada = t.owner("Ada");
  const bank = BankImport({ payments: [] });
  return [
    ada.fills(
      field("Statement"),
      '[{"date":"2026-12-02","payee":"Halden Market","amount":-48.1},{"date":"2026-12-03","payee":"Cafe","amount":"4"},{"date":"2026-12-04","payee":"Shop","amount":-0.29}]',
    ),
    ada.presses(button("Read it")),
    ada.sees(bank.found, [
      { payee: "Halden Market", spent: 4810 },
      { payee: "Shop", spent: 29 },
    ]),
    ada.sees(bank.problems, [{ place: "Item 2" }]),

    // A text that is no JSON at all is refused, and the preview stays.
    ada.fills(field("Statement"), '[{"date":"2026-12-02"'),
    ada.presses(button("Read it again")).refused("handler"),
    ada.sees(bank.found, including([{ payee: "Shop" }])),
  ];
});

export const learnsCategories =
  test("remembers the category of a payee", (t) => {
    const ada = t.owner("Ada");
    const bank = BankImport({
      payments: [
        { day: "2026-12-01", payee: "Zig", spent: 500, category: "Other" },
        { day: "2026-12-02", payee: "Zig", spent: 700, category: "Other" },
      ],
    });
    return [
      ada.fills(control("combobox", "Category of Zig on Dec 2"), "Fun"),
      ada.sees(bank.parts, [{ name: "Fun", spent: 1200 }]),
      ada.fills(field("Statement"), "Date,Payee,Amount\n2026-12-09,Zig,-3"),
      ada.presses(button("Read it")),
      ada.sees(bank.found, [{ payee: "Zig", category: "Fun" }]),
    ];
  });
