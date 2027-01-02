/** Writes on the open page, closes it and searches the journal. */

import { button, field, test, wait } from "@commonfabric/pattern-language/test";
import PocketJournal from "./main.tsx";

export const writes = test("files the open page under its day", (t) => {
  const ada = t.owner("Ada");
  const journal = PocketJournal({ entries: [] });
  return [
    ada.sends(journal.closePage, undefined).refused("handler"),
    ada.sends(journal.write, { text: "Baked bread." }),
    ada.sends(journal.write, { text: " It was flat." }),
    ada.sees(journal.page, "Baked bread. It was flat."),
    ada.presses(button("Close the page")),
    ada.sees(journal.page, ""),
    ada.sees(journal.entries, [{ text: "Baked bread. It was flat." }]),

    // A second page on the same day continues the first one.
    ada.sends(journal.write, { text: "We ate it anyway." }),
    ada.presses(button("Close the page")),
    ada.sees(journal.entries, [
      { text: "Baked bread. It was flat.\n\nWe ate it anyway." },
    ]),
    wait({ days: 1 }),
    ada.sends(journal.write, { text: "Bought a scale." }),
    ada.presses(button("Close the page")),
    ada.sees(journal.entries, (entries) => entries.length === 2),
  ];
});

export const writesLater = test("keeps a page for another day", (t) => {
  const ada = t.owner("Ada");
  const journal = PocketJournal({ entries: [] });
  return [
    ada.sends(journal.write, { text: "Too tired yesterday." }),
    ada.sends(journal.setDay, { day: "2026-02-30" }).refused("handler"),
    ada.sends(journal.setDay, { day: "2026-02-28" }),
    ada.sends(journal.setDay, { day: "0202-02-28" }),
    ada.sends(journal.setDay, { day: "" }),
    ada.sends(journal.setDay, { day: "2026-02-28" }),
    ada.sends(journal.setDay, { day: "0202-02-28" }),
    ada.presses(button("Close the page")),
    ada.sees(journal.entries, [
      { day: "2026-02-28", text: "Too tired yesterday." },
    ]),
  ];
});

export const continues = test("opens an entry again on its own day", (t) => {
  const ada = t.owner("Ada");
  const journal = PocketJournal({
    entries: [{ day: "2026-05-01", text: "Planted beans." }],
  });
  return [
    ada.presses(button("Write more on 2026-05-01")),
    ada.sees(journal.entries, []),
    ada.sends(journal.write, { text: " Twelve of them." }),
    ada.presses(button("Close the page")),
    ada.sees(journal.entries, [
      { day: "2026-05-01", text: "Planted beans. Twelve of them." },
    ]),
  ];
});

export const keepsOpenPage = test("does not replace an open page", (t) => {
  const ada = t.owner("Ada");
  const journal = PocketJournal({
    entries: [{ day: "2026-05-01", text: "Planted beans." }],
  });
  return [
    ada.sends(journal.write, { text: "Half a thought" }),
    ada.presses(button("Write more on 2026-05-01")).refused("handler"),
    ada.sees(journal.page, "Half a thought"),
  ];
});

export const finds = test("marks the words that a search found", (t) => {
  const ada = t.owner("Ada");
  const journal = PocketJournal({});
  return [
    ada.fills(field("Search the journal"), "heron"),
    ada.sees(journal.found, (found) => found.length === 2),
    ada.fills(field("Search the journal"), "aunt oars"),
    ada.sees(journal.found, [
      "**Aunt** Ilse wrote back. Four pages. She still has the **oars**.",
    ]),
    ada.fills(field("Search the journal"), "submarine"),
    ada.sees(journal.found, []),
  ];
});

export const keepsMarkdown = test("marks no word inside an address", (t) => {
  const ada = t.owner("Ada");
  const journal = PocketJournal({
    entries: [{
      day: "2026-05-01",
      text: "A heron, see [heron facts](https://heron.example/heron), " +
        "https://heron.example and `heron`. Café Zürich. 日本語の日記。",
    }],
  });
  return [
    ada.fills(field("Search the journal"), "heron"),
    ada.sees(journal.found, [
      "A **heron**, see [**heron** facts](https://heron.example/heron), " +
      "https://heron.example and `heron`. Café Zürich. 日本語の日記。",
    ]),
    // A search reads past accents and punctuation.
    ada.fills(field("Search the journal"), "zurich, cafe!"),
    ada.sees(journal.found, [
      "A heron, see [heron facts](https://heron.example/heron), " +
      "https://heron.example and `heron`. **Café** **Zürich**. 日本語の日記。",
    ]),
    // Each character of a Chinese or Japanese text is a word of its own.
    ada.fills(field("Search the journal"), "日記"),
    ada.sees(journal.found, [
      "A heron, see [heron facts](https://heron.example/heron), " +
      "https://heron.example and `heron`. Café Zürich. **日**本語の**日記**。",
    ]),
  ];
});
