/** Checks when a rule counts, and that only a press makes a yes. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Profile from "../../testing/profile.tsx";
import HouseRules from "./main.tsx";

export const everybody = test("a rule counts with everybody's yes", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = HouseRules({ rules: [{ text: "Shoes off." }] });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ada.sees(page.rules, [{ counts: false, missing: "Ada, Ben" }]),
    ada.presses(button("Yes to “Shoes off.”")),
    // The button stays in its place, and a second press does nothing.
    ada.presses(button("Yes to “Shoes off.”")).refused("evidence"),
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
    // Ada can also take back a yes to words that are not there now.
    ben.sends(page.reword, ({ read }) => ({
      rule: read(page.rules)[0].rule,
      was: "Quiet after eleven.",
      message: "Quiet after ten.",
    })),
    ada.presses(button("Take back my yes: Quiet after ten.")),
    ben.sends(page.reword, ({ read }) => ({
      rule: read(page.rules)[0].rule,
      was: "Quiet after ten.",
      message: "Quiet after eleven.",
    })),
    ada.sees(page.rules, [{ counts: false, missing: "Ada, Ben" }]),
  ];
});

export const together = test("new words do not replace what is typed", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = HouseRules({ rules: [{ text: "Shoes off." }] });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ada.presses(button("Change or set aside: Shoes off.")),
    ada.sees(field("New words for: Shoes off.").value, "Shoes off."),
    ada.lacks(
      control(
        "status",
        "Somebody has changed the words since you began. They are above.",
      ),
    ),
    ben.presses(button("Change or set aside: Shoes off.")),
    ben.fills(field("New words for: Shoes off."), "Shoes in the hall."),
    ben.presses(field("New words for: Shoes off.")),
    // The field of Ada has the words with which that person began.
    ada.sees(field("New words for: Shoes in the hall.").value, "Shoes off."),
    ada.sees(
      control(
        "status",
        "Somebody has changed the words since you began. They are above.",
      ).count,
      1,
    ),
    ada.fills(field("New words for: Shoes in the hall."), "No shoes."),
    ada.presses(field("New words for: Shoes in the hall.")),
    ben.sees(page.rules, [{ text: "No shoes." }]),
    // The field closes after the change.
    ada.lacks(field("New words for: No shoes.")),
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
      .refused("evidence"),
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
    ada.presses(button("Change or set aside: No cats.")),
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
    ada.sends(page.join, { name: "Ada" }),
    ada.sees(button("Yes to “Shoes off.”").count, 1),
    kim.lacks(button("Yes to “Shoes off.”")),
    kim.sees(page.rules, [{ missing: "Ada" }]),
  ];
});

export const limits = test("the page stays small enough to open", (t) => {
  const ada = t.owner("Ada");
  const page = HouseRules({
    rules: [
      { text: "Rule 1" },
      { text: "Rule 2" },
      { text: "Rule 3" },
      { text: "Rule 4" },
      { text: "Rule 5" },
      { text: "Rule 6" },
      { text: "Rule 7" },
      { text: "Rule 8" },
      { text: "Rule 9" },
      { text: "Rule 10" },
      { text: "Rule 11" },
      { text: "Rule 12" },
      { text: "Rule 13" },
      { text: "Rule 14" },
      { text: "Rule 15" },
      { text: "Rule 16" },
      { text: "Rule 17" },
      { text: "Rule 18" },
      { text: "Rule 19" },
      { text: "Rule 20" },
      { text: "Rule 21" },
      { text: "Rule 22" },
      { text: "Rule 23" },
      { text: "Rule 24" },
      { text: "Rule 25" },
      { text: "Rule 26" },
      { text: "Rule 27" },
      { text: "Rule 28" },
      { text: "Rule 29" },
      { text: "Rule 30" },
    ],
  });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.sends(page.propose, { message: "Rule 31" }).refused("handler"),
    ada.presses(button("Change or set aside: Rule 1")),
    ada.presses(button("Set aside: Rule 1")),
    ada.sends(page.propose, { message: "Rule 31" }),
    ada.presses(button("Bring back: Rule 1")).refused("handler"),
    ada.presses(button("Change or set aside: Rule 2")),
    ada.presses(button("Set aside: Rule 2")),
    // 301 characters.
    ada.sends(page.propose, {
      message:
        "and it goes on with more words and it goes on with more words and it goes on with more words and it goes on with more words and it goes on with more words and it goes on with more words and it goes on with more words and it goes on with more words and it goes on with more words and it goes on with mo",
    }).refused("handler"),
  ];
});

export const shared = test("a name that only some may read", (t) => {
  const ada = t.owner("Ada");
  const ben = t.owner("Ben");
  const cleo = t.writer("Cleo");
  const profile = Profile({ friends: [ada] });
  const page = HouseRules({
    rules: [{ text: "Shoes off." }],
    people: [{ principal: ben, name: "Ben", profile }],
  });
  return [
    ben.sends(profile.rename, { displayName: "Benno" }),
    ben.sends(profile.hide, undefined),
    ada.sees(page.rules, [{ missing: "Benno" }]),
    cleo.sees(page.rules, [{ missing: "Ben" }]),
    // The server would refuse Ada the page if a button took the private name.
    ada.sees(button("Ben has moved out", page).count, 1),
  ];
});
