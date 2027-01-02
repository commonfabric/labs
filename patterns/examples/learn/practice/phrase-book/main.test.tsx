/** Turns the pages of the book, searches it, and adds and removes a phrase. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";
import PhraseBook from "./main.tsx";

export const opens = test("shows the phrases of one situation", (t) => {
  const ada = t.owner("Ada");
  const book = PhraseBook({});
  return [
    ada.presses(button("Eating")),
    ada.presses(button("Spanish")),
    ada.sees(book.phrases, [
      { text: "Una mesa para dos, por favor" },
      { text: "¿Qué me recomienda?" },
      { text: "No como carne" },
      { text: "La cuenta, por favor" },
      { text: "Estaba delicioso" },
    ]),
    ada.presses(button("Show: The bill, please")),
    ada.sees(book.shown, "La cuenta, por favor"),
    ada.presses(button("Back to the book")),
    ada.sees(book.shown, undefined),
  ];
});

export const finds = test("finds a phrase by meaning, sound and text", (t) => {
  const ada = t.owner("Ada");
  const book = PhraseBook({});
  return [
    // "Hello" is open, and the station is in another situation.
    ada.fills(field("Search the phrases"), "stat"),
    ada.sees(book.phrases, [{ text: "駅はどこですか。" }]),
    // Nobody has to type the line above a long vowel.
    ada.fills(field("Search the phrases"), "kuko"),
    ada.sees(book.phrases, [{ meaning: "To the airport, please" }]),
    ada.fills(field("Search the phrases"), "トイレ"),
    ada.sees(book.phrases, [{ meaning: "Where is the restroom?" }]),
    // The search stays in the language on the page.
    ada.fills(field("Search the phrases"), "baño"),
    ada.sees(book.phrases, []),
    ada.presses(button("Spanish")),
    ada.sees(book.phrases, [{ meaning: "Where is the restroom?" }]),
    ada.fills(field("Search the phrases"), "  "),
    ada.sees(book.phrases, [{ text: "Buenos días" }, {}, {}, {}, {}]),
    ada.fills(field("Search the phrases"), "?!"),
    ada.sees(book.phrases, []),
    ada.presses(button("Help")),
    ada.sees(book.phrases, [{ text: "¿Me puede ayudar?" }, {}, {}, {}, {}]),
  ];
});

export const adds = test("adds a phrase to the open situation", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const book = PhraseBook({ phrases: [] });
  return [
    ada.presses(button("Spanish")),
    ada.presses(button("Travel")),
    ada.fills(field("What it means"), " Straight ahead "),
    ada.presses(button("Add the phrase")).refused("handler"),
    ada.fills(field("The phrase"), " Todo derecho "),
    ada.fills(field("Search the phrases"), "station"),
    ada.presses(button("Add the phrase")),
    // A browser submits the form with the same press, and that empties it.
    ada.presses(control("form", "New phrase")),
    // The search is over, so that the new phrase is on the page.
    ada.sees(book.phrases, [
      { meaning: "Straight ahead", text: "Todo derecho", sound: "" },
    ]),
    // The form is empty again, so it cannot add the phrase twice.
    ada.presses(button("Add the phrase")).refused("handler"),
    ben.sees(book.phrases, []),
    ben.presses(button("Spanish")),
    ben.presses(button("Travel")),
    ben.sees(book.phrases, [{ text: "Todo derecho" }]),
  ];
});

export const removes = test("takes back a removal", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const book = PhraseBook({
    phrases: [{
      language: "Japanese",
      situation: "Hello",
      meaning: "See you tomorrow",
      text: "また明日",
      sound: "Mata ashita",
    }],
  });
  return [
    ben.presses(button("Show: See you tomorrow")),
    ada.presses(button("Show: See you tomorrow")),
    ada.presses(button("Remove this phrase")),
    ada.sees(book.phrases, []),
    // Ben was showing the phrase to somebody, and that page returns to the book.
    ben.sees(book.shown, undefined),
    ben.lacks(button("Put it back")),
    ada.presses(button("Put it back")),
    ada.sees(book.phrases, [
      { meaning: "See you tomorrow", text: "また明日", sound: "Mata ashita" },
    ]),
    ada.lacks(button("Put it back")),
  ];
});

export const reads = test("lets a reader use the book", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const book = PhraseBook({});
  return [
    cleo.presses(button("Spanish")),
    cleo.fills(field("Search the phrases"), "medico"),
    cleo.presses(button("Show: I need a doctor")),
    cleo.sees(book.shown, "Necesito un médico"),
    ada.sees(book.shown, undefined),
  ];
});
