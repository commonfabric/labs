/** Writes on the open page, closes it and searches the journal. */

import { button, field, test, wait } from "@commonfabric/pattern-language/test";
import PocketJournal from "./main.tsx";

export const writes = test("files the open page under its day", (t) => {
  const ada = t.owner("Ada");
  const journal = PocketJournal({ entries: [] });
  return [
    ada.sends(journal.write, { text: "Baked bread." }),
    ada.sends(journal.write, { text: " It was flat." }),
    ada.sees(journal.page, "Baked bread. It was flat."),
    ada.presses(button("Close the page")),
    ada.sees(journal.page, ""),
    // The second of two quick presses adds nothing.
    ada.sends(journal.closePage, undefined),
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
    // While somebody types a day, the field sends early years and "".
    ada.fills(field("Day of the page"), "0202-02-28"),
    ada.sees(field("Day of the page").value, "0202-02-28"),
    ada.presses(button("Close the page")).refused("handler"),
    ada.sends(journal.setDay, { day: "" }),
    ada.sees(field("Day of the page").value, "0202-02-28"),
    ada.fills(field("Day of the page"), "2026-02-28"),
    ada.presses(button("Close the page")),
    ada.sees(journal.entries, [
      { day: "2026-02-28", text: "Too tired yesterday." },
    ]),
  ];
});

export const continues = test("writes more on the day of an entry", (t) => {
  const ada = t.owner("Ada");
  const journal = PocketJournal({
    entries: [{ day: "2026-05-01", text: "Planted beans." }],
  });
  return [
    ada.presses(button("Write more on 2026-05-01")),
    ada.sends(journal.write, { text: "Twelve of them." }),
    // The button would give the page that is open now to another day.
    ada.sees(button("Write more on 2026-05-01").disabled, true),
    ada.presses(button("Close the page")),
    ada.sees(journal.entries, [
      { day: "2026-05-01", text: "Planted beans.\n\nTwelve of them." },
    ]),
  ];
});

export const sorts = test("shows the latest day first", (t) => {
  const ada = t.owner("Ada");
  const journal = PocketJournal({
    entries: [
      { day: "2026-05-02", text: "Rain." },
      { day: "2026-05-03", text: "Sun." },
      { day: "2026-05-01", text: "Planted beans." },
    ],
  });
  return [
    ada.sees(journal.entries, [
      { day: "2026-05-03" },
      { day: "2026-05-02" },
      { day: "2026-05-01" },
    ]),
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

    // The search begins with the third letter.
    ada.fills(field("Search the journal"), "he"),
    ada.sees(journal.found, []),
    ada.fills(field("Search the journal"), "her"),
    ada.sees(journal.found, (found) => found.length >= 2),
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

export const keepsCode = test("marks no word inside a block of code", (t) => {
  const ada = t.owner("Ada");
  const journal = PocketJournal({
    entries: [{
      day: "2026-05-01",
      text: "heron\n\n~~~\nheron ~ 1\n~~~\n\n```\nheron\n```\n\nheron",
    }],
  });
  return [
    ada.fills(field("Search the journal"), "heron"),
    ada.sees(journal.found, [
      "**heron**\n\n~~~\nheron ~ 1\n~~~\n\n```\nheron\n```\n\n**heron**",
    ]),
  ];
});

export const shortens = test("shows the best 20 pages of a search", (t) => {
  const ada = t.owner("Ada");
  const journal = PocketJournal({
    entries: [
      { day: "2026-05-01", text: "Rain again." },
      { day: "2026-05-02", text: "Rain again." },
      { day: "2026-05-03", text: "Rain again." },
      { day: "2026-05-04", text: "Rain again." },
      { day: "2026-05-05", text: "Rain again." },
      { day: "2026-05-06", text: "Rain again." },
      { day: "2026-05-07", text: "Rain again." },
      { day: "2026-05-08", text: "Rain again." },
      { day: "2026-05-09", text: "Rain again." },
      { day: "2026-05-10", text: "Rain again." },
      { day: "2026-05-11", text: "Rain again." },
      { day: "2026-05-12", text: "Rain again." },
      { day: "2026-05-13", text: "Rain again." },
      { day: "2026-05-14", text: "Rain again." },
      { day: "2026-05-15", text: "Rain again." },
      { day: "2026-05-16", text: "Rain again." },
      { day: "2026-05-17", text: "Rain again." },
      { day: "2026-05-18", text: "Rain again." },
      { day: "2026-05-19", text: "Rain again." },
      { day: "2026-05-20", text: "Rain again." },
      { day: "2026-05-21", text: "Rain again." },
    ],
  });
  return [
    ada.fills(field("Search the journal"), "rain"),
    ada.sees(journal.found, (found) => found.length === 20),
  ];
});
