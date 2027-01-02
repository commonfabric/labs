/** Plays the language model, and checks that the book loses nothing. */

import {
  button,
  control,
  field,
  mock,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import { Hero } from "./hero.tsx";
import { LongStory } from "./long-story.fixture.tsx";
import BedtimeStory from "./main.tsx";

export const takesTurns = test("tells a story in turns", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = BedtimeStory({ book: [] });
  return [
    mock("model", { ok: " The door opened by itself. " }),
    ada.sends(page.tell, { line: " Pim knocked. ", ask: true }),
    // A second quick press adds nothing and asks nobody.
    ada.sends(page.tell, { line: "Pim knocked.", ask: true }),
    ben.sees(page.story, ["Pim knocked."]),
    ben.sees(page.attempt, 1),
    ben.sees(page.waiting, true),
    wait(1),
    // The answer is beside the book until somebody has read it.
    ben.sees(page.story, ["Pim knocked."]),
    ben.presses(button("Put it in the book")),
    ada.sees(page.story, ["Pim knocked.", "The door opened by itself."]),
    ada.sees(page.loose, undefined),
    ada.sends(page.keep, { text: "The door opened by itself.", attempt: 1 }),
    ada.sees(page.story, ["Pim knocked.", "The door opened by itself."]),
  ];
});

export const keepsTheBook = test("loses nothing when the model fails", (t) => {
  const ada = t.owner("Ada");
  const page = BedtimeStory({ book: [] });
  return [
    mock("model", { error: "Timeout" }),
    mock("model", { ok: "   " }),
    mock("model", { ok: "The door opened." }),
    ada.sends(page.tell, { line: "Pim knocked.", ask: true }),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.problem, "Timeout"),
    ada.sees(page.story, ["Pim knocked."]),
    ada.presses(button("Try again")),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.problem, "Strange"),
    ada.lacks(button("Put it in the book")),
    ada.sees(page.story, ["Pim knocked."]),
    ada.presses(button("Try again")),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.loose, "The door opened."),
  ];
});

export const twoTellers = test("keeps the lines of two people", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = BedtimeStory({ book: [] });
  return [
    mock("model", { ok: "First page" }),
    mock("model", { ok: "Second page" }),
    // Both pages showed that nothing was on its way.
    ada.sends(page.tell, { line: "Pim knocked.", ask: true }),
    ada.sees(page.waiting, true),
    ben.sends(page.tell, { line: "It rained.", ask: true }),
    ben.sees(page.waiting, true),
    ada.sees(page.story, ["Pim knocked.", "It rained."]),
    ada.sees(page.attempt, 2),
    wait(1),
    // Ada still saw the first answer when Ben asked again.
    ada.sends(page.keep, { text: "First page", attempt: 1 })
      .refused("handler"),
    // A line that comes while a page waits to be read replaces nothing.
    ben.sends(page.tell, { line: "Then the sun came out.", ask: false }),
    ada.sees(page.attempt, 2),
    ada.presses(button("Ask for another")),
    ben.sends(page.goOn, { attempt: 2 }),
    ada.sees(page.attempt, 3),
  ];
});

export const changesTheHero = test("changes who the hero is", (t) => {
  const ada = t.owner("Ada");
  const hero = Hero({ name: "Pim", animal: "hedgehog", trait: "small" });
  return [
    ada.fills(field("Name of the hero"), "  Mo \n the brave "),
    ada.presses(button("fox")),
    ada.fills(field("What the hero is like"), "sings a lot"),
    ada.sees(hero.name, "Mo the brave"),
    ada.sees(hero.animal, "fox"),
    ada.sees(hero.trait, "sings a lot"),
    ada.sends(hero.setName, { value: "  " }).refused("handler"),
  ];
});

export const tellsTheModel = test("sends the hero and the story", (t) => {
  const ada = t.owner("Ada");
  const page = BedtimeStory({ name: "Mo", animal: "fox", trait: "sings" });
  return [
    ada.presses(button("Take out the last page")),
    ada.presses(button("Let the model go on")),
    ada.sees(
      page.asked,
      "The hero is a fox named Mo: sings\n\nThe story so far:\n\nPim packed a button, a biscuit and a very small umbrella, and went down to the pond behind the garden.",
    ),
  ];
});

export const goesOn = test("goes on with the next evening", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = BedtimeStory({});
  return [
    ada.presses(button("Good night, until tomorrow")),
    ben.sends(page.setEvening, { evening: 2 }),
    ben.sees(page.evening, 2),
    ben.presses(button("Not asleep yet, go back")),
    ada.sees(page.evening, 1),
    ada.presses(button("Good night, until tomorrow")),
    ada.sends(page.setEvening, { evening: 9 }),
    ada.sees(page.evening, 2),
    ada.sends(page.tell, { line: "Pim woke up.", ask: false }),
    ada.sees(page.story, (story) => story.length === 3),
    ada.presses(button("Take out the last page")),
    ada.sees(page.story, (story) => story.length === 2),
    ada.presses(button("Put back: Pim woke up.")),
    ada.sees(page.story, (story) => story[2] === "Pim woke up."),
  ];
});

export const onlyLooks = test("a reader can read the story", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const page = BedtimeStory({});
  return [
    ada.sees(page.evening, 1),
    cleo.sees(page.story, (story) => story.length === 2),
    cleo.lacks(button("Let the model go on")),
    cleo.lacks(control("textbox", "What happens next")),
    cleo.sends(page.tell, { line: "Mine", ask: false }).refused("role"),
  ];
});

export const startsAnew = test("keeps the pages of the old book", (t) => {
  const ada = t.owner("Ada");
  const page = BedtimeStory({});
  return [
    ada.presses(button("Good night, until tomorrow")),
    ada.presses(button("Start an empty book")),
    ada.sees(page.story, []),
    ada.sees(page.evening, 1),
    ada.lacks(button("Start an empty book")),
    ada.presses(
      button(
        "Put back: Pim packed a button, a biscuit and a very small umbrella, and went down to the pond behind the garden.",
      ),
    ),
    ada.sees(page.story, (story) => story.length === 1),
  ];
});

export const longStories = test("sends the end of a long story", (t) => {
  const ada = t.owner("Ada");
  const short = LongStory({ length: 1200, pagesTonight: 5 });
  const long = LongStory({ length: 9000, pagesTonight: 6 });
  return [
    ada.sees(short.fits, true),
    ada.sees(short.endsWithLastPage, true),
    ada.sees(long.fits, false),
    ada.sees(long.sentLength, (length) => length < 4200),
    // After the sixth page of an evening the story gets quiet.
    ada.sees(short.asksForQuietEnd, false),
    ada.sees(long.asksForQuietEnd, true),
  ];
});

export const manyPages = test("sends the last pages of a long book", (t) => {
  const ada = t.owner("Ada");
  const page = BedtimeStory({
    name: "Mo",
    animal: "fox",
    trait: "sings",
    evening: 2,
    book: [
      { text: "1", teller: "family", evening: 1, out: false },
      { text: "2", teller: "family", evening: 1, out: false },
      { text: "3", teller: "family", evening: 1, out: false },
      { text: "4", teller: "family", evening: 1, out: false },
      { text: "5", teller: "family", evening: 1, out: false },
      { text: "6", teller: "family", evening: 1, out: false },
      { text: "7", teller: "family", evening: 1, out: false },
      { text: "8", teller: "family", evening: 1, out: false },
      { text: "9", teller: "family", evening: 1, out: false },
      { text: "10", teller: "family", evening: 1, out: false },
      { text: "11", teller: "family", evening: 1, out: false },
      { text: "12", teller: "family", evening: 1, out: false },
      { text: "13", teller: "family", evening: 1, out: false },
    ],
  });
  return [
    ada.presses(button("Let the model go on")),
    ada.sees(
      page.asked,
      "The hero is a fox named Mo: sings\n\nThe story so far:\n\n2\n\n3\n\n4\n\n5\n\n6\n\n7\n\n8\n\n9\n\n10\n\n11\n\n12\n\n13",
    ),
  ];
});

export const strange = test("takes only the next evening or the last", (t) => {
  const ada = t.owner("Ada");
  const page = BedtimeStory({});
  return [
    ada.sends(page.setEvening, { evening: 1.5 }),
    ada.sends(page.setEvening, { evening: 0 }),
    ada.sends(page.setEvening, { evening: 1000 }),
    ada.sees(page.evening, 1),
    // Nobody has asked the model, so there is no answer to keep.
    ada.sends(page.goOn, { attempt: -1 }),
    ada.sends(page.keep, { text: "Mine", attempt: 0 }),
    ada.sees(page.story, (pages) => pages.length === 2),
  ];
});
