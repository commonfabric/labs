/** The clock of a test starts on November 14, 2023, which is day 19675. */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import QuoteJar from "./main.tsx";

export const daily = test("shows another sentence each day", (t) => {
  const ada = t.owner("Ada");
  const jar = QuoteJar({
    quotes: [
      { text: "One", by: "", out: false },
      { text: "Two", by: "", out: true },
      { text: "Three", by: "", out: false },
    ],
  });
  return [
    ada.sees(jar.shown, "Three"),
    wait({ days: 1 }),
    ada.sees(jar.shown, "One"),
  ];
});

export const draws = test("never draws the slip on the table", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const jar = QuoteJar({
    quotes: [
      { text: "One", by: "", out: false },
      { text: "Two", by: "", out: true },
      { text: "Three", by: "", out: false },
    ],
  });
  return [
    // With two slips in the jar, chance has no choice.
    ada.presses(button("Draw a slip")),
    ada.sees(jar.shown, "One"),
    ben.sees(jar.shown, "Three"),
    ada.presses(button("Draw a slip")),
    ada.sees(jar.shown, "Three"),
    ada.presses(button("Take this one out of the jar")),
    ada.sees(jar.shown, "One"),
    ben.sees(jar.shown, "One"),
    ada.presses(button("Draw a slip")).refused("handler"),
  ];
});

export const writes = test("keeps, takes out and puts back a slip", (t) => {
  const ada = t.owner("Ada");
  const jar = QuoteJar({ quotes: [] });
  return [
    ada.fills(field("Who said it"), "My father"),
    ada.presses(control("form", "Write a slip")).refused("handler"),
    ada.fills(field("A sentence worth keeping"), " Measure twice. "),
    ada.presses(control("form", "Write a slip")),
    // Both fields are empty again, so a second press adds nothing.
    ada.presses(control("form", "Write a slip")),
    ada.sees(jar.count, 1),
    ada.sees(jar.shown, "Measure twice."),
    ada.presses(button("Take this one out of the jar")),
    ada.sees(jar.count, 0),
    ada.lacks(button("Take this one out of the jar")),
    ada.presses(button("Put back: Measure twice.")),
    ada.sees(jar.shown, "Measure twice."),
    ada.presses(button("Take this one out of the jar")),
    ada.presses(button("Throw away: Measure twice.")),
    ada.sees(jar.outside, []),
  ];
});

export const limits = test("refuses a text that fits on no slip", (t) => {
  const ada = t.owner("Ada");
  const jar = QuoteJar({ quotes: [] });
  return [
    // 301 characters.
    ada.fills(
      field("A sentence worth keeping"),
      "When the snow came in March, she carried the chairs back into the kitchen, lit the stove, set out four cups although there were only two of us, and said that whoever was still on the road tonight would be glad of the light in our window, and that soup, like good news, is always better with somebody!!",
    ),
    ada.presses(control("form", "Write a slip")).refused("handler"),
    ada.sees(jar.count, 0),
  ];
});

export const showsNew = test("lays a new slip on the table", (t) => {
  const ada = t.owner("Ada");
  const jar = QuoteJar({
    quotes: [
      { text: "One", by: "", out: false },
      { text: "Two", by: "", out: false },
    ],
  });
  return [
    ada.fills(field("A sentence worth keeping"), "Three"),
    ada.presses(control("form", "Write a slip")),
    // The sentence of today is the second of three.
    ada.sees(jar.shown, "Three"),
  ];
});
