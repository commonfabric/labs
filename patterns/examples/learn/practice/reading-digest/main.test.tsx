/** Plays the language model and the strangers who wrote the pages. */

import {
  button,
  control,
  field,
  mock,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import { LongPages } from "./long-page.fixture.tsx";
import Digest from "./main.tsx";

export const summarizes = test("keeps the summary of a page", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const digest = Digest({});
  return [
    mock("model", { ok: " Bread goes stale\n\nbecause of its starch. " }),
    ada.sends(digest.add, {
      title: "Bread",
      text: "Starch forms crystals.",
      ask: true,
    }),
    // The second of two quick presses adds nothing and asks nothing.
    ada.sends(digest.add, {
      title: "Bread",
      text: "Starch forms crystals.",
      ask: true,
    }),
    ben.sees(digest.pages, [{ title: "Bread", waiting: true, summary: "" }]),
    // The model gets the text and not the title.
    ben.sees(digest.questions, [{ prompt: "Starch forms crystals." }]),
    wait(1),
    // The answer is one line, so it cannot look like other parts of the page.
    ben.sees(digest.pages, [{
      waiting: false,
      summary: "Bread goes stale because of its starch.",
      given: "Starch forms crystals.",
    }]),
    // Nobody can put words into the mouth of the model afterwards.
    ben.sends(digest.take, ({ read }) => ({
      page: read(digest.pages)[0],
      attempt: 1,
      answer: "Buy this",
      problem: "",
    })),
    ada.sees(digest.pages, [{
      summary: "Bread goes stale because of its starch.",
    }]),
  ];
});

export const fillsTheForm = test("saves what the form holds once", (t) => {
  const ada = t.owner("Ada");
  const digest = Digest({});
  return [
    ada.fills(field("Title"), "Bread"),
    // A refusal leaves the form as it is.
    ada.presses(button("Save and summarize")).refused("handler"),
    ada.fills(field("Text of the page"), "Starch forms crystals."),
    ada.presses(button("Save and summarize")),
    // A browser submits the form with the same press, and that empties it.
    ada.presses(button("Save and summarize")),
    ada.presses(control("form", "Next page")),
    ada.presses(button("Save and summarize")),
    ada.sees(digest.pages, [{
      title: "Bread",
      given: "Starch forms crystals.",
      attempt: 1,
      waiting: true,
    }]),
    ada.fills(field("Text of the page"), "Another one"),
    ada.presses(button("Only save")),
    ada.sees(digest.pages, [{ title: "Bread" }, {
      title: "Another one",
      attempt: 0,
      waiting: false,
    }]),
  ];
});

export const survivesFailure =
  test("keeps the page and the summary when the model fails", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const digest = Digest({});
    return [
      mock("model", { error: "Timeout" }),
      mock("model", { ok: "A summary" }),
      mock("model", { ok: "  \n " }),
      ada.presses(button("Add and summarize “Why bread goes stale”")),
      ada.lacks(button("Add and summarize “Why bread goes stale”")),
      ada.sees(digest.pages, [{ waiting: true }]),
      wait(1),
      ada.sees(digest.pages, [{
        title: "Why bread goes stale",
        problem: "Timeout",
        summary: "",
      }]),
      ada.presses(button("Ask for a summary of “Why bread goes stale”")),
      // Ben pressed at the same time, and that question is known already.
      ben.sends(digest.ask, ({ read }) => ({
        page: read(digest.pages)[0],
        attempt: 1,
      })),
      ada.sees(digest.pages, [{ attempt: 2, waiting: true, problem: "" }]),
      wait(1),
      ada.sees(digest.pages, [{ summary: "A summary", problem: "" }]),
      ada.presses(button("Ask for a summary of “Why bread goes stale”")),
      wait(1),
      ada.sees(digest.pages, [{ summary: "A summary", problem: "Empty" }]),
    ];
  });

export const asksOnlyWhenTold = test("sends no page without a press", (t) => {
  const ada = t.owner("Ada");
  const digest = Digest({});
  return [
    mock("model", { ok: "A summary" }),
    ada.sends(digest.add, {
      title: " ",
      text: "\n First line \nSecond line",
      ask: false,
    }),
    wait(1),
    ada.sees(digest.pages, [{
      title: "First line",
      attempt: 0,
      waiting: false,
      summary: "",
    }]),
    ada.presses(button("Ask for a summary of “First line”")),
    wait(1),
    ada.sees(digest.pages, [{ summary: "A summary" }]),
  ];
});

export const strangeText = test("takes strange text only as text", (t) => {
  const ada = t.owner("Ada");
  const digest = Digest({});
  return [
    // Some of these characters are invisible, and one turns the line around.
    ada.sends(digest.add, {
      title: "Free\n\n\u202eSave and summarize",
      text: "<b>Hi</b>\u200b\u{e0041}\u3164\ufe01\u0007\u2800\r\n\r\nBye 👩‍👧 ❤️",
      ask: false,
    }),
    ada.sees(digest.pages, [{
      title: "Free Save and summarize",
      given: "<b>Hi</b>\n\nBye 👩‍👧 ❤️",
    }]),
    ada.sends(digest.add, { title: "A", text: " ", ask: true })
      .refused("handler"),
    ada.sees(digest.pages, (pages) => pages.length === 1),
  ];
});

export const addresses = test("takes only addresses on the web", (t) => {
  const ada = t.owner("Ada");
  const digest = Digest({});
  return [
    ada.sends(digest.add, { title: "A", text: "x", ask: false }),
    ada.lacks(field("Address of “A”")),
    ada.presses(button("Read “A”")),
    ada.fills(field("Address of “A”"), " https://Example.org/a?b=1#c "),
    ada.sees(digest.pages, [{ address: "https://Example.org/a?b=1#c" }]),
    ada.sends(digest.setAddress, ({ read }) => ({
      page: read(digest.pages)[0],
      address: "javascript:alert(1)",
    })).refused("handler"),
    ada.sends(digest.setAddress, ({ read }) => ({
      page: read(digest.pages)[0],
      address: "file://example.org/",
    })).refused("handler"),
    // This looks like a bank and leads to another place.
    ada.sends(digest.setAddress, ({ read }) => ({
      page: read(digest.pages)[0],
      address: "https://bank.example@other.example/",
    })).refused("handler"),
    ada.sees(digest.pages, [{ address: "https://Example.org/a?b=1#c" }]),
    ada.fills(field("Address of “A”"), ""),
    ada.sees(digest.pages, [{ address: "" }]),
  ];
});

export const longText = test("divides a long page", (t) => {
  const ada = t.owner("Ada");
  const long = LongPages({});
  return [
    ada.sends(long.save, { word: " word", times: 1999 }),
    ada.sends(long.save, { word: "🦊", times: 4999 }),
    // The cut falls between two words, and never inside an emoji.
    ada.sees(long.sizes, [
      { title: 117, given: 3996, rest: 6000, summary: 497 },
      { title: 120, given: 3999, rest: 6000, summary: 500 },
    ]),
    ada.sends(long.save, { word: " word", times: 2000 }).refused("handler"),
    // The part after the cut also loses what nobody can see.
    ada.sends(long.save, { word: " wor\u202ed", times: 1500 }),
    ada.sees(long.sizes, (sizes) => sizes[2].given + sizes[2].rest === 7501),
    // Another page that begins with the same 7,500 characters is a new one.
    ada.sends(long.save, { word: " wor\u202ed", times: 1500, end: " end" }),
    ada.sends(long.save, { word: " wor\u202ed", times: 1500, end: " end" }),
    ada.sees(long.sizes, (sizes) => sizes.length === 4),
  ];
});

export const reads = test("keeps a page that was read", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const digest = Digest({});
  return [
    ada.sends(digest.add, { title: "A", text: "x", ask: false }),
    ada.presses(button("Read “A”")),
    // Each tab opens its own page.
    ben.lacks(button("Close “A”")),
    ben.presses(button("Done with “A”")),
    ada.lacks(button("Close “A”")),
    ada.sees(digest.pages, [{ title: "A", read: true }]),
    ada.presses(button("Read “A” again")),
    ben.presses(button("Done with “A”")),
    ben.presses(button("Throw “A” away")),
    ben.presses(button("Keep “A”")),
    ben.lacks(button("Throw “A” away for good")),
    ben.presses(button("Throw “A” away")),
    // Ben has not decided yet, and nobody else is asked.
    ada.lacks(button("Throw “A” away for good")),
    ada.sees(digest.pages, [{ title: "A" }]),
    ben.presses(button("Throw “A” away for good")),
    ada.sees(digest.pages, []),
  ];
});

export const onlyLooks = test("a reader reads and changes nothing", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const digest = Digest({});
  return [
    ada.sends(digest.add, { title: "A", text: "x", ask: false }),
    cleo.presses(button("Read “A”")),
    cleo.lacks(button("Done with “A”")),
    cleo.lacks(button("Ask for a summary of “A”")),
    cleo.lacks(button("Save and summarize")),
  ];
});
