/** Imports statements and checks what is new, known or unreadable. */

import {
  button,
  control,
  field,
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
      { place: "Line 17", reason: '"see receipt" is not a clear amount.' },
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
    ada.sends(bank.save, undefined),
  ];
});

export const twoPeople = test("two people import the same statement", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const bank = BankImport({ payments: [] });
  return [
    ada.presses(button("Try it with a sample statement")),
    ben.sees(bank.found, []),
    ben.presses(button("Try it with a sample statement")),
    ada.presses(button("Save 16 payments")),
    ada.sees(bank.spent, 168815),
    // What Ben sees as new is saved now, so this adds nothing.
    ben.presses(button("Save 16 payments")),
    ben.sees(bank.found, []),
    ben.sees(bank.spent, 168815),
  ];
});

export const changedMeanwhile = test("compares again when it saves", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const bank = BankImport({
    payments: [
      { day: "2026-12-01", payee: "Zig", spent: 500, category: "Other" },
    ],
  });
  return [
    ben.fills(field("Statement"), "Date,Payee,Amount\n2026-12-09,Zig,-3"),
    ben.presses(button("Read it")),
    ben.sees(bank.found, [{ category: "Other" }]),

    // Ada imports the same payment, and there is one payment as before.
    ada.presses(button("Remove all payments")),
    ada.presses(button("Yes, remove them")),
    ada.fills(field("Statement"), "Date,Payee,Amount\n2026-12-09,Zig,-3"),
    ada.presses(button("Read it")),
    ada.presses(button("Save 1 payment")),
    ben.presses(button("Save 1 payment")),
    ben.sees(bank.payments, [{ payee: "Zig" }]),
  ];
});

export const sortedMeanwhile = test("gives a payee one category", (t) => {
  const ada = t.owner("Ada");
  const bank = BankImport({
    payments: [
      { day: "2026-12-01", payee: "Zig", spent: 500, category: "Other" },
    ],
  });
  return [
    ada.fills(field("Statement"), "Date,Payee,Amount\n2026-12-09,Zig,-3"),
    ada.presses(button("Read it")),
    ada.fills(control("combobox", "Category of Zig on Dec 1"), "Fun"),
    ada.presses(button("Save 1 payment")),
    ada.sees(bank.parts, [{ name: "Fun", spent: 800 }]),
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
      '\ufeffDate,Payee,Amount\r\n2026-12-03,"Ferro, Pizza ""& Wine""","-1,037.50"\r\n\r\n2026-12-04,"Two\nlines",-3\r\n2026-12-05,Too,many,fields\r\nTotal\r\n2026-12-06,"Never closed,-5',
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
      { place: "Line 7", reason: "It has 1 field instead of 3." },
      {
        place: "Line 8",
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
    // Another text takes the preview of the first one away.
    ada.fills(field("Statement"), "When,What\n2026-12-24,Bike"),
    ada.sees(bank.found, []),
    ada.lacks(button("Save")),
    ada.presses(button("Read it")),
    ada.sees(bank.problems, [{ place: "Line 1" }]),
    // The semicolon in quotation marks separates nothing.
    ada.fills(
      field("Statement"),
      'Date,Payee,Amount,"Reference; bank"\n2026-12-24,Bike Shop,-5,A1',
    ),
    ada.presses(button("Read it")),
    ada.sees(bank.found, [{ payee: "Bike Shop", spent: 500 }]),
  ];
});

export const readsAmounts = test("reads only amounts that are clear", (t) => {
  const ada = t.owner("Ada");
  const bank = BankImport({ payments: [] });
  return [
    ada.fills(
      field("Statement"),
      // The first amount has a minus sign that is not the one on a keyboard.
      "Date;Payee;Amount\n2026-12-01;A;\u221212.50\n2026-12-02;B;-1,234,567.89\n2026-12-03;C;-0.125\n2026-12-04;D;-1,234.567\n2026-12-05;E;-1.5.3\n2026-12-06;F;99999999999999999\n2026-12-07;G;-1.125\n2026-12-08;H;-1.234.567",
    ),
    ada.presses(button("Read it")),
    ada.sees(bank.found, [
      { payee: "A", spent: 1250 },
      { payee: "B", spent: 123456789 },
      { payee: "H", spent: 123456700 },
    ]),
    ada.sees(bank.problems, [
      { place: "Line 4", reason: '"-0.125" is not a clear amount.' },
      { place: "Line 5" },
      { place: "Line 6" },
      { place: "Line 7" },
      { place: "Line 8" },
    ]),
  ];
});

export const limitsText = test("reads eighty payments and no more", (t) => {
  const ada = t.owner("Ada");
  const bank = BankImport({ payments: [] });
  return [
    // A test cannot compute a text, so these are written out.
    ada.fills(
      field("Statement"),
      "Date,Payee,Amount\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20",
    ),
    ada.presses(button("Read it")),
    ada.presses(button("Save 80 payments")),
    ada.sees(bank.spent, 33600),
    ada.fills(
      field("Statement"),
      "Date,Payee,Amount\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20\n1.12.2026,Bus,-4.20",
    ),
    ada.presses(button("Read it")).refused("handler"),
  ];
});

export const removesPayments = test("asks before it removes all", (t) => {
  const ada = t.owner("Ada");
  const bank = BankImport({});
  return [
    ada.presses(button("Remove all payments")),
    ada.presses(button("Keep them")),
    ada.sees(bank.spent, 156690),
    ada.presses(button("Remove all payments")),
    ada.presses(button("Yes, remove them")),
    ada.sees(bank.payments, []),
  ];
});

export const readsJson = test("reads JSON and keeps the good items", (t) => {
  const ada = t.owner("Ada");
  const bank = BankImport({ payments: [] });
  return [
    ada.fills(
      field("Statement"),
      '\ufeff[{"date":"2026-12-02","payee":"Halden Market","amount":-48.1},{"date":"2026-12-03","payee":"Cafe","amount":"4"},{"date":"2026-12-04","payee":"Shop","amount":-0.29}]',
    ),
    ada.presses(button("Read it")),
    ada.sees(bank.found, [
      { payee: "Halden Market", spent: 4810 },
      { payee: "Shop", spent: 29 },
    ]),
    ada.sees(bank.problems, [{ place: "Item 2" }]),

    // A text that is no JSON at all is refused.
    ada.fills(field("Statement"), '[{"date":"2026-12-02"'),
    ada.presses(button("Read it")).refused("handler"),
    ada.sees(bank.found, []),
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
      ada.sees(bank.payments, [{ day: "2026-12-02" }, { day: "2026-12-01" }]),
      ada.fills(control("combobox", "Category of Zig on Dec 2"), "Fun"),
      ada.sees(bank.parts, [{ name: "Fun", spent: 1200 }]),
      ada.fills(field("Statement"), "Date,Payee,Amount\n2026-12-09,Zig,-3"),
      ada.presses(button("Read it")),
      ada.sees(bank.found, [{ payee: "Zig", category: "Fun" }]),
    ];
  });
