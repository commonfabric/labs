/** Checks when a rule counts, and that only a press makes a yes. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import HouseRules from "./main.tsx";

export const everybody = test("a rule counts with everybody's yes", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = HouseRules({ rules: [{ text: "Shoes off." }] });
  return [
    ada.fills(field("Your name"), "Ada"),
    ada.presses(field("Your name")),
    ben.sends(page.join, { name: "Ben" }),
    ada.sees(page.rules, [{ counts: false, missing: "Ada, Ben" }]),
    ada.presses(button("Yes to “Shoes off.”")),
    ada.lacks(button("Yes to “Shoes off.”")),
    ada.sees(page.rules, [{ counts: false, missing: "Ben" }]),
    ada.sees(control("note", "Rule").count, 0),
    ben.sees(control("status", "One proposal waits for your yes.").count, 1),
    ben.presses(button("Yes to “Shoes off.”")),
    ada.sees(page.rules, [{ counts: true, missing: "" }]),
    ada.sees(control("note", "Rule").textContent, "Shoes off."),
    ben.presses(button("Take back my yes: Shoes off.")),
    ada.sees(page.rules, [{ counts: false, missing: "Ben" }]),
    ben.presses(button("Yes to “Shoes off.”")),
    ada.sees(page.rules, [{ counts: true }]),
  ];
});

export const arrives = test("somebody who moves in is asked too", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = HouseRules({ rules: [{ text: "Shoes off." }] });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.presses(button("Yes to “Shoes off.”")),
    ada.sees(page.rules, [{ counts: true }]),
    ben.sends(page.join, { name: "Ben" }),
    ada.sees(page.rules, [{ counts: false, missing: "Ben" }]),
    ben.presses(button("Yes to “Shoes off.”")),
    ada.sees(page.rules, [{ counts: true }]),
    // A new name does not make a new person.
    ben.sends(page.join, { name: "Benno" }),
    ada.sees(page.rules, [{ counts: true }]),
  ];
});

export const leaves = test("nobody waits for somebody who moved out", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const page = HouseRules({ rules: [{ text: "Shoes off." }] });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    cleo.sends(page.join, { name: "Cleo" }),
    ada.presses(button("Yes to “Shoes off.”")),
    ben.presses(button("Yes to “Shoes off.”")),
    ada.sees(page.rules, [{ counts: false, missing: "Cleo" }]),
    ben.sends(
      page.hasMovedOut,
      ({ read }) => ({ person: read(page.people)[2] }),
    )
      .refused("role"),
    ada.presses(button("Cleo has moved out")),
    ada.sees(page.rules, [{ counts: true }]),
    ben.presses(button("Take my key with me")),
    ada.sees(page.people, [{ name: "Ada" }]),
    ada.sees(page.rules, [{ counts: true }]),
    // Whoever comes back has not agreed to anything yet.
    ben.sends(page.join, { name: "Ben" }),
    ada.sees(page.rules, [{ counts: false, missing: "Ben" }]),
    ada.presses(button("Ben has moved out")),
    ada.presses(button("Take my key with me")),
    ada.sees(page.rules, [{ counts: false }]),
  ];
});

export const words = test("new words need a new yes", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = HouseRules({ rules: [{ text: "Quiet after eleven." }] });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ada.presses(button("Yes to “Quiet after eleven.”")),
    ben.presses(button("Yes to “Quiet after eleven.”")),
    ben.sends(
      page.takeBack,
      ({ read }) => ({ rule: read(page.rules)[0].rule }),
    ),
    ben.sends(page.reword, ({ read }) => ({
      rule: read(page.rules)[0].rule,
      was: "Quiet after eleven.",
      message: "Quiet after nine.",
    })),
    ada.sees(page.rules, [{ text: "Quiet after nine.", missing: "Ada, Ben" }]),
    ben.presses(button("Yes to “Quiet after nine.”")),
    ada.sees(page.rules, [{ counts: false, missing: "Ada" }]),
    // Ada still had the old words in front of her.
    ada.sends(page.reword, ({ read }) => ({
      rule: read(page.rules)[0].rule,
      was: "Quiet after eleven.",
      message: "Quiet after ten.",
    })).refused("handler"),
    // The old words come back, and with them the yes that Ada gave them.
    ada.sends(page.reword, ({ read }) => ({
      rule: read(page.rules)[0].rule,
      was: "Quiet after nine.",
      message: "Quiet after eleven.",
    })),
    ada.sees(page.rules, [{ counts: false, missing: "Ben" }]),
  ];
});

export const press = test("only a press of that person makes a yes", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = HouseRules({ rules: [{ text: "Shoes off." }] });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.sayYes, ({ read }) => ({ rule: read(page.rules)[0].rule }))
      .refused("handler"),
    ada.sends(page.sayYes, ({ read }) => ({ rule: read(page.rules)[0].rule }))
      .refused("policy"),
    ada.sees(page.rules, [{ counts: false, missing: "Ada" }]),
  ];
});

export const proposals = test("people propose and set aside", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = HouseRules({ rules: [] });
  return [
    ben.sends(page.propose, { message: "No cats." }).refused("handler"),
    ben.sends(page.join, { name: "Ben" }),
    ben.sends(page.propose, { message: "  " }).refused("handler"),
    ben.sends(page.propose, { message: " No cats. " }),
    ada.sees(page.rules, [{ text: "No cats.", counts: false }]),
    ada.lacks(button("Yes to “No cats.”")),
    ada.sends(page.join, { name: "Ada" }),
    ada.presses(button("Set aside: No cats.")),
    ben.lacks(button("Yes to “No cats.”")),
    ben.presses(button("Bring back: No cats.")),
    ben.presses(button("Yes to “No cats.”")),
    ada.presses(button("Yes to “No cats.”")),
    ada.sees(page.rules, [{ counts: true }]),
    ada.sends(page.setAside, ({ read }) => ({
      rule: read(page.rules)[0].rule,
      aside: true,
    })).refused("handler"),
  ];
});

export const visitor = test("a reader only reads", (t) => {
  const ada = t.owner("Ada");
  const kim = t.reader("Kim");
  const page = HouseRules({ rules: [{ text: "Shoes off." }] });
  return [
    ada.sees(field("Your name").count, 1),
    kim.sees(field("Your name").count, 0),
    ada.sends(page.join, { name: "Ada" }),
    kim.lacks(button("Yes to “Shoes off.”")),
    kim.sees(page.rules, [{ missing: "Ada" }]),
  ];
});
