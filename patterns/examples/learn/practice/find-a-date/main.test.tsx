/**
 * Plays a host, Ada, and friends. The clock of a test starts on Tuesday,
 * November 14, 2023. `cf test` does not draw parts, so these tests read the
 * names from the exports and not from the page.
 */

import { button, field, test, wait } from "@commonfabric/pattern-language/test";

import Profile from "../../testing/profile.tsx";
import FindADate from "./main.tsx";

export const finds = test("friends find the evening that suits most", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const page = FindADate({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    cleo.sends(page.join, { name: "Cleo" }),
    // A tap on a new day proposes it and says yes.
    ben.presses(button("Propose: Saturday, November 18")),
    ada.presses(button("Propose: Friday, November 17")),
    ben.sees(page.best, "Friday, November 17 or Saturday, November 18"),
    // A tap on a proposed day says yes too.
    ada.presses(button("I can: Saturday, November 18")),
    cleo.presses(button("No: Saturday, November 18")),
    ben.presses(button("If need be: Friday, November 17")),
    cleo.sees(page.evenings, [
      {
        when: "Friday, November 17",
        yes: "Ada",
        maybe: "Ben",
        no: "",
        waiting: "Cleo",
      },
      {
        when: "Saturday, November 18",
        yes: "Ada, Ben",
        maybe: "",
        no: "Cleo",
        waiting: "",
      },
    ]),
    // Two people can come on both evenings. Two plain yeses count more.
    cleo.sees(page.best, "Saturday, November 18"),
    ada.presses(button("If need be: Saturday, November 18")),
    // Now only the no makes a difference.
    cleo.sees(page.best, "Friday, November 17"),
    ada.presses(button("I can: Saturday, November 18")),
    cleo.sees(page.best, "Saturday, November 18"),
    // Three people count more than two.
    cleo.presses(button("If need be: Friday, November 17")),
    ada.sees(page.best, "Friday, November 17"),
  ];
});

export const changes = test("people change their own minds", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = FindADate({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ada.presses(button("Propose: Friday, November 17")),
    // The second of two quick presses finds the evening of the first.
    ada.sends(page.answer, { day: 19678, can: "yes" }),
    ben.presses(button("No: Friday, November 17")),
    ben.presses(button("No: Friday, November 17")),
    ada.sees(page.answers, [{ can: "yes" }, { can: "no" }]),
    ben.presses(button("If need be: Friday, November 17")),
    ada.presses(button("No: Friday, November 17")),
    // Each of them has changed only their own row.
    ada.sees(page.answers, [{ can: "no" }, { can: "maybe" }]),
    ben.sees(page.evenings, [{ yes: "", maybe: "Ben", no: "Ada" }]),
  ];
});

export const nobody = test("an evening for nobody suits nobody", (t) => {
  const ada = t.owner("Ada");
  const page = FindADate({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.sees(page.best, ""),
    ada.presses(button("Propose: Friday, November 17")),
    ada.presses(button("No: Friday, November 17")),
    ada.sees(page.best, ""),
    ada.sends(page.settle, { day: 19678 }).refused("handler"),
  ];
});

export const takesOff = test("an evening goes, and its answers wait", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = FindADate({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ben.presses(button("Propose: Friday, November 17")),
    ben.presses(button("Take back: Friday, November 17")),
    ada.sees(page.evenings, []),
    ben.presses(button("Propose: Friday, November 17")),
    ada.presses(button("If need be: Friday, November 17")),
    // Ada has answered, so Ben cannot take it back any more. The host can.
    ben.lacks(button("Take back: Friday, November 17")),
    ben.sends(page.takeBack, { day: 19678 }).refused("handler"),
    ben.sends(page.takeOff, { day: 19678 }).refused("role"),
    ada.presses(button("Take off the list: Friday, November 17")),
    ben.sees(page.evenings, []),
    ben.sends(page.answer, { day: 19678, can: "no" }).refused("handler"),
    ben.presses(button("Propose: Friday, November 17")),
    ben.sees(page.evenings, [{ yes: "Ben", maybe: "Ada" }]),
  ];
});

export const odd = test("the page takes only days that can be", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = FindADate({});
  return [
    // Somebody without a name cannot answer.
    ben.sends(page.answer, { day: 19678, can: "yes" }).refused("handler"),
    ben.sends(page.join, { name: "Ben" }),
    ben.sends(page.answer, { day: 19678.5, can: "yes" }).refused("handler"),
    ben.sends(page.answer, { day: 19673, can: "yes" }).refused("handler"),
    ben.sends(page.answer, { day: 99999, can: "yes" }).refused("handler"),
    ben.sends(page.answer, { day: -1, can: "yes" }).refused("handler"),
    // Yesterday in UTC can still be today in America.
    ben.sends(page.answer, { day: 19674, can: "yes" }),
    ben.sends(page.takeBack, { day: 19690 }),
    ada.sends(page.join, { name: "Ada" }),
    ada.sends(page.takeBack, { day: 19674 }).refused("handler"),
    ada.sees(page.evenings, [{ when: "Monday, November 13" }]),
  ];
});

export const settles = test("the host settles the date", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = FindADate({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ada.presses(button("Propose: Friday, November 17")),
    ben.presses(button("Propose: Saturday, November 18")),
    ben.lacks(button("Settle on Friday, November 17")),
    ben.sends(page.settle, { day: 19678 }).refused("role"),
    ada.fills(field("Title"), "  Soup night "),
    ada.fills(field("Time and place"), "7 pm, at our place"),
    ada.presses(button("Settle on Friday, November 17")),
    ben.sees(page.settled, "Friday, November 17"),
    ben.sees(page.title, "Soup night"),
    ben.sees(page.where, "7 pm, at our place"),
    // The second of two quick presses does not move the date.
    ada.sends(page.settle, { day: 19679 }),
    ben.sees(page.settled, "Friday, November 17"),
    ben.sends(page.answer, { day: 19679, can: "no" }).refused("handler"),
    ben.sends(page.takeBack, { day: 19679 }).refused("handler"),
    ada.sends(page.takeOff, { day: 19678 }).refused("handler"),
    ben.sends(page.reopen, undefined).refused("role"),
    ben.sends(page.setTitle, { text: "Mine" }).refused("role"),
    ada.sends(page.setTitle, { text: " " }).refused("handler"),
    // The search goes on with the answers from before.
    ada.presses(button("Look for another evening")),
    ben.sees(page.settled, ""),
    ben.sees(page.evenings, [{ yes: "Ada" }, { yes: "Ben" }]),
  ];
});

export const replies = test("friends answer on the invitation", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const page = FindADate({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ada.presses(button("Propose: Friday, November 17")),
    ada.presses(button("Settle on Friday, November 17")),
    ben.presses(button("If need be: Friday, November 17")),
    // Cleo joins only now, and Ada cannot come after all.
    cleo.lacks(button("Yes: Friday, November 17")),
    cleo.sends(page.join, { name: "Cleo" }),
    cleo.presses(button("Yes: Friday, November 17")),
    ada.presses(button("No: Friday, November 17")),
    ben.sees(page.evenings, [{ yes: "Cleo", maybe: "Ben", no: "Ada" }]),
    // The date stays when everybody leaves who has answered.
    ben.presses(button("Take me off")),
    cleo.presses(button("Take me off")),
    ada.presses(button("Take me off")),
    ben.sends(page.join, { name: "Ben" }),
    ben.presses(button("No: Friday, November 17")),
    ada.sees(page.evenings, [{ when: "Friday, November 17", no: "Ben" }]),
    // Three days after the dinner, there is nothing to answer.
    wait({ hours: 144 }),
    ben.lacks(button("Yes: Friday, November 17")),
    ben.sends(page.answer, { day: 19678, can: "yes" }).refused("handler"),
  ];
});

export const withdraws = test("a proposal goes with its answer", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const page = FindADate({});
  return [
    ben.sends(page.join, { name: "Ben" }),
    cleo.sends(page.join, { name: "Cleo" }),
    ben.presses(button("Propose: Friday, November 17")),
    ben.presses(button("Take back: Friday, November 17")),
    cleo.presses(button("Propose: Friday, November 17")),
    ada.sees(page.evenings, [{ yes: "Cleo", waiting: "Ben" }]),
  ];
});

export const passes = test("an evening passes during the search", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = FindADate({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ada.presses(button("Propose: Friday, November 17")),
    ben.presses(button("I can: Friday, November 17")),
    ada.presses(button("Month after")),
    ada.presses(button("Month after")),
    ada.presses(button("Propose: Friday, January 5")),
    ada.sees(page.best, "Friday, November 17"),
    wait({ hours: 120 }),
    ada.sees(page.best, "Friday, January 5"),
    ada.sees(page.evenings, [{ when: "Friday, January 5" }]),
    // The next answer removes what is stored about the evening that is over.
    ben.presses(button("If need be: Friday, January 5")),
    ada.sees(page.answers, [{ can: "yes" }, { can: "maybe" }]),
    // A page that was open all night could still send this.
    ada.sends(page.settle, { day: 19678 }).refused("handler"),
    ada.presses(button("Settle on Friday, January 5")),
    ben.sees(page.settled, "Friday, January 5"),
  ];
});

export const leaves = test("somebody leaves with their answers", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = FindADate({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ben.presses(button("Propose: Friday, November 17")),
    ben.presses(button("Propose: Saturday, November 18")),
    ada.presses(button("I can: Friday, November 17")),
    ben.presses(button("Take me off")),
    // Nobody else has answered for Saturday, so it goes too.
    ada.sees(page.people, [{ name: "Ada" }]),
    ada.sees(page.evenings, [{ yes: "Ada", waiting: "" }]),
    ben.sees(button("No: Friday, November 17").disabled, true),
    ben.sends(page.join, { name: "Ben" }),
    ada.sees(page.evenings, [{ yes: "Ada", waiting: "Ben" }]),
  ];
});

export const others = test("only its proposer takes an evening back", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const page = FindADate({});
  return [
    ben.sends(page.join, { name: "Ben" }),
    cleo.sends(page.join, { name: "Cleo" }),
    ben.presses(button("Propose: Friday, November 17")),
    cleo.presses(button("I can: Friday, November 17")),
    ben.presses(button("Take me off")),
    // Now only Cleo has answered, but it was Ben's proposal.
    cleo.lacks(button("Take back: Friday, November 17")),
    cleo.sends(page.takeBack, { day: 19678 }).refused("handler"),
    ada.sees(page.evenings, [{ yes: "Cleo" }]),
  ];
});

export const full = test("the list takes 20 evenings", (t) => {
  const ada = t.owner("Ada");
  const page = FindADate({
    people: [{ principal: ada, name: "Ada" }],
    evenings: [
      { day: 19680, by: ada },
      { day: 19681, by: ada },
      { day: 19682, by: ada },
      { day: 19683, by: ada },
      { day: 19684, by: ada },
      { day: 19685, by: ada },
      { day: 19686, by: ada },
      { day: 19687, by: ada },
      { day: 19688, by: ada },
      { day: 19689, by: ada },
      { day: 19690, by: ada },
      { day: 19691, by: ada },
      { day: 19692, by: ada },
      { day: 19693, by: ada },
      { day: 19694, by: ada },
      { day: 19695, by: ada },
      { day: 19696, by: ada },
      { day: 19697, by: ada },
      { day: 19698, by: ada },
    ],
  });
  return [
    ada.presses(button("Propose: Friday, November 17")),
    ada.sees(page.evenings, (e) => e.length === 20),
    ada.sends(page.answer, { day: 19679, can: "yes" }).refused("handler"),
    // An evening on the full list still takes answers.
    ada.sends(page.answer, { day: 19680, can: "yes" }),
    ada.sends(page.takeOff, { day: 19680 }),
    ada.sends(page.answer, { day: 19679, can: "yes" }),
  ];
});

export const named = test("the name comes from the own profile", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const profile = Profile({});
  const page = FindADate({ profile });
  return [
    ada.sends(profile.rename, { displayName: "Ada L." }),
    ada.sends(page.join, {}),
    ada.presses(button("Propose: Friday, November 17", page)),
    ben.sees(page.evenings, [{ yes: "Ada L." }]),
  ];
});

export const reads = test("a reader only looks", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  // Cleo joined as a writer and became a reader later.
  const page = FindADate({ people: [{ principal: cleo, name: "Cleo" }] });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.presses(button("Propose: Friday, November 17")),
    cleo.sees(page.evenings, [{ yes: "Ada" }]),
    cleo.lacks(button("Take me off")),
    cleo.sends(page.join, { name: "Cleo" }).refused("role"),
    cleo.sees(button("No: Friday, November 17").disabled, true),
    cleo.sends(page.answer, { day: 19678, can: "no" }).refused("role"),
    cleo.lacks(button("Settle on Friday, November 17")),
  ];
});

export const later = test("what is over goes away", (t) => {
  const ada = t.owner("Ada");
  const page = FindADate({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.presses(button("Propose: Friday, November 17")),
    ada.presses(button("Settle on Friday, November 17")),
    // Ten days later.
    wait({ hours: 240 }),
    ada.sees(page.settled, "Friday, November 17"),
    ada.presses(button("Look for another evening")),
    ada.sees(page.evenings, []),
    ada.sees(page.answers, []),
    // Late in a month, the calendar shows the next one.
    ada.sees(page.month, "December 2023"),
    ada.presses(button("Month before")),
    ada.presses(button("Propose: Thursday, November 30")),
    ada.sees(page.best, "Thursday, November 30"),
  ];
});

export const turns = test("each person turns their own calendar", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = FindADate({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    // Two quick presses both come from the page that shows November.
    ada.sends(page.turn, { shown: 24286, by: 1 }),
    ada.sends(page.turn, { shown: 24286, by: 1 }),
    ada.sees(page.month, "January 2024"),
    ben.sees(page.month, "November 2023"),
    ada.presses(button("Propose: Monday, January 1")),
    ben.sees(page.evenings, [{ when: "Monday, January 1" }]),
  ];
});
