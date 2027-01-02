/** Plays the language model, and checks that it changes nothing by itself. */

import {
  button,
  field,
  mock,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import KindWords from "./main.tsx";

export const suggests =
  test("keeps the note until the letter is taken", (t) => {
    const ada = t.owner("Ada");
    const page = KindWords({});
    return [
      ada.fills(field("Your note"), "Bring my ladder back."),
      ada.sees(page.waiting, false),
      mock("model", { ok: "Dear Jo, could I have the ladder back?" }),
      ada.presses(button("Suggest a kinder letter")),
      ada.sees(page.waiting, true),
      ada.lacks(button("Use this letter")),
      wait(1),
      ada.sees(page.suggestion, "Dear Jo, could I have the ladder back?"),
      ada.sees(page.letter, "Bring my ladder back."),
      // Another tone counts from the next question on.
      ada.presses(button("formal")),
      ada.sees(page.suggestion, "Dear Jo, could I have the ladder back?"),
      ada.presses(button("Use this letter")),
      ada.sees(page.letter, "Dear Jo, could I have the ladder back?"),
      ada.sees(page.suggestion, undefined),
      ada.presses(button("Put my own words back")),
      ada.sees(page.letter, "Bring my ladder back."),
    ];
  });

export const keepsOwnWords =
  test("keeps the person's words through two suggestions", (t) => {
    const ada = t.owner("Ada");
    const page = KindWords({});
    return [
      ada.fills(field("Your note"), "Bring my ladder back."),
      mock("model", { ok: "First letter" }),
      mock("model", { ok: "Second letter" }),
      ada.presses(button("Suggest a kinder letter")),
      ada.sees(page.waiting, true),
      wait(1),
      ada.presses(button("Use this letter")),
      ada.presses(button("Suggest a kinder letter")),
      ada.sees(page.waiting, true),
      wait(1),
      ada.presses(button("Use this letter")),
      ada.sees(page.letter, "Second letter"),
      ada.presses(button("Put my own words back")),
      ada.sees(page.letter, "Bring my ladder back."),
    ];
  });

export const triesAgain = test("asks again with the same note", (t) => {
  const ada = t.owner("Ada");
  const page = KindWords({});
  return [
    mock("model", { error: "Timeout" }),
    mock("model", { ok: "First letter" }),
    mock("model", { ok: "Second letter" }),
    ada.presses(button("Suggest a kinder letter")),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.problem, "Timeout"),
    ada.presses(button("Try again")),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.suggestion, "First letter"),
    ada.presses(button("Write another")),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.suggestion, "Second letter"),
    ada.presses(button("Keep my note")),
    ada.sees(page.suggestion, undefined),
  ];
});

export const advises = test("finds harsh words without a model", (t) => {
  const ada = t.owner("Ada");
  const page = KindWords({});
  return [
    ada.sees(page.phrases, ["never", "have to", "ridiculous", "third time"]),
    ada.fills(field("Your note"), "You ALWAYS forget."),
    ada.sees(page.phrases, ["always"]),
    ada.fills(field("Your note"), "Nevertheless, mustard… You MUST\nhave to!"),
    ada.sees(page.phrases, ["have to", "must"]),
    ada.fills(
      field("Your note"),
      "You ‘never’ ask—obviously. You must’ve seen.",
    ),
    ada.sees(page.phrases, ["never", "must", "obviously"]),
    ada.fills(field("Your note"), "  "),
    ada.sends(page.ask, { attempt: 0 }).refused("handler"),
  ];
});

export const quick = test("asks once for two quick presses", (t) => {
  const ada = t.owner("Ada");
  const page = KindWords({});
  return [
    // The page still showed the first state when the second press came.
    ada.sends(page.ask, { attempt: 0 }),
    ada.sends(page.ask, { attempt: 0 }),
    ada.sees(page.attempt, 1),
  ];
});

export const twoPeople =
  test("gives each person a letter of their own", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const page = KindWords({});
    return [
      ada.fills(field("Your note"), "Bring my ladder back."),
      mock("model", { ok: "A letter for Ada" }),
      ada.presses(button("Suggest a kinder letter")),
      ada.sees(page.waiting, true),
      wait(1),
      ada.sees(page.suggestion, "A letter for Ada"),
      // Nobody asked for Ben, who neither waits nor sees the letter.
      ben.sees(page.waiting, false),
      ben.sees(page.suggestion, undefined),
      ben.sees(page.phrases, ["never", "have to", "ridiculous", "third time"]),
    ];
  });

export const asksInTone = test("asks for the chosen tone", (t) => {
  const ada = t.owner("Ada");
  const page = KindWords({});
  return [
    ada.presses(button("formal")),
    ada.sees(page.askedTone, "warm"),
    ada.presses(button("Suggest a kinder letter")),
    ada.sees(page.askedTone, "formal"),
  ];
});
