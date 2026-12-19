/// <reference path="../../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Checks payment allocation, displayed counts and formatted amounts. */

import { control, test } from "@commonfabric/pattern-language/test";
import BillsThisMonth from "./main.tsx";

/** Brand prefixes alone cannot pair otherwise unrelated payments. */
export const matching = test("matches distinctive merchant words once", (t) => {
  const p = t.owner("Ada");
  const unrelated = BillsThisMonth({
    headers: [{ subject: "Your current statement", sender: "Figma" }],
    transactions: [{ merchant_name: "Rent", amount: 1200 }],
  });
  const ordinary = BillsThisMonth({
    headers: [],
    transactions: [{ merchant_name: "Current", amount: 12 }],
  });
  const gas = BillsThisMonth({
    headers: [{ subject: "Gas bill", sender: "billing@example.com" }],
    transactions: [{ merchant_name: "Gas Company", amount: 45 }],
  });
  const category = BillsThisMonth({
    headers: [],
    transactions: [{
      merchant_name: "Aster",
      amount: 42,
      category_primary: "RENT_AND_UTILITIES",
    }],
  });
  const name = BillsThisMonth({
    headers: [],
    transactions: [{
      merchant_name: "Aster",
      name: "Electric payment",
      amount: 8,
    }],
  });
  const sharedBrand = BillsThisMonth({
    headers: [
      {
        subject: "Your Sim Internet bill is ready",
        sender: "billing@example.com",
      },
      {
        subject: "Your Sim Enterprise Internet bill is ready",
        sender: "billing@example.com",
      },
      { subject: "Your Sim Gas bill is ready", sender: "billing@example.com" },
      { subject: "Your Sim statement", sender: "billing@example.com" },
    ],
    transactions: [
      { merchant_name: "Sim Enterprise Internet", amount: 80 },
      { merchant_name: "Sim Internet", amount: 60 },
      { merchant_name: "Sim Gas", amount: 45 },
      {
        merchant_name: "Sim",
        category_primary: "RENT_AND_UTILITIES",
        amount: 100,
      },
    ],
  });
  const shortNames = BillsThisMonth({
    headers: [{ subject: "Your Sim statement", sender: "billing@example.com" }],
    transactions: [
      {
        merchant_name: "Sim A",
        amount: 10,
        category_primary: "RENT_AND_UTILITIES",
      },
      {
        merchant_name: "Sim B",
        amount: 20,
        category_primary: "RENT_AND_UTILITIES",
      },
    ],
  });
  const tokenless = BillsThisMonth({
    headers: [{ subject: "Your Sim statement", sender: "billing@example.com" }],
    transactions: [
      { merchant_name: "Sim Gas", amount: 10 },
      { merchant_name: "Sim Internet", amount: 20 },
      {
        merchant_name: "A",
        amount: 30,
        category_primary: "RENT_AND_UTILITIES",
      },
    ],
  });

  return [
    p.sees(sharedBrand.name, "Bills this month (1 unpaid, 3 paid)"),
    p.sees(control("h3", "", sharedBrand).all.textContent, [
      "Unpaid (1)",
      "Paid (3)",
      "Payments with no email (1)",
    ]),
    p.sees(control("span", "", sharedBrand).all.textContent, [
      "80.00",
      "60.00",
      "45.00",
      "100.00",
    ]),
    p.sees(control("span", "", gas).textContent, "45.00"),
    p.sees(control("span", "", category).textContent, "42.00"),
    p.sees(
      control("cf-empty-state", "", ordinary).message,
      "Nothing this month reads as a bill.",
    ),
    p.sees(unrelated.paidCount, 0),
    p.sees(unrelated.unpaidCount, 1),
    p.sees(unrelated.unmatchedCount, 1),
    p.sees(ordinary.unmatchedCount, 0),
    p.sees(gas.paidCount, 1),
    p.sees(gas.paid, [{ matchedOn: "gas" }]),
    p.sees(gas.unpaidCount, 0),
    p.sees(gas.unmatchedCount, 0),
    p.sees(category.unmatchedCount, 1),
    p.sees(name.unmatchedCount, 1),
    p.sees(sharedBrand.paidCount, 3),
    p.sees(sharedBrand.unpaidCount, 1),
    p.sees(sharedBrand.unmatchedCount, 1),
    p.sees(shortNames.paidCount, 0),
    p.sees(shortNames.unpaidCount, 1),
    p.sees(shortNames.unmatchedCount, 2),
    p.sees(tokenless.paidCount, 0),
    p.sees(tokenless.unpaidCount, 1),
    p.sees(tokenless.unmatchedCount, 3),
    p.sees(
      sharedBrand.paid,
      (rows) =>
        rows.some((b) =>
          b.subject === "Your Sim Internet bill is ready" &&
          b.merchant === "Sim Internet" && b.amount === 60
        ),
    ),
    p.sees(
      sharedBrand.paid,
      (rows) =>
        rows.some((b) =>
          b.subject === "Your Sim Enterprise Internet bill is ready" &&
          b.merchant === "Sim Enterprise Internet" && b.amount === 80
        ),
    ),
  ];
});
