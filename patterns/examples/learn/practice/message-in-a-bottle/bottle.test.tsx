/**
 * Checks what one bottle lets each person do and read. A test cannot expect that
 * a read is refused, so it looks at the part of the page that shows the letter.
 */

import { control, test } from "@commonfabric/pattern-language/test";

import Bottle from "./bottle.tsx";
import Letter from "./letter.tsx";

export const seals = test("the person on the tag gets the letter", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const bottle = Bottle({ from: ada, to: ben });
  return [
    ben.sees(bottle.corked, false),
    ada.sends(bottle.cork, { text: "  I still have your blue scarf.  " }),
    ben.sees(bottle.corked, true),
    ben.sees(bottle.text, "I still have your blue scarf."),
    ada.sees(bottle.corked, true),
  ];
});

export const closed = test("nobody else reads it, not even its writer", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const kim = t.reader("Kim");
  const bottle = Bottle({ from: cleo, to: ben });
  const sheet = Letter({ bottle });
  return [
    ben.sees(
      control("note", "Cork", sheet).textContent,
      "The bottle is empty.",
    ),
    cleo.sends(bottle.cork, { text: "I miss you." }),
    ben.sees(control("note", "Letter", sheet).textContent, "I miss you."),
    cleo.sees(
      control("note", "Cork", sheet).textContent,
      "The cork does not move.",
    ),
    ada.sees(
      control("note", "Cork", sheet).textContent,
      "The cork does not move.",
    ),
    kim.sees(
      control("note", "Cork", sheet).textContent,
      "The cork does not move.",
    ),
  ];
});

export const once = test("a letter is written once, by its writer", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const bottle = Bottle({ from: ada, to: ben });
  return [
    ben.sends(bottle.cork, { text: "From Ada, really" }).refused("handler"),
    ada.sends(bottle.cork, { text: " \n " }).refused("handler"),
    ben.sees(bottle.corked, false),
    ada.sends(bottle.cork, { text: "First" }),
    ada.sends(bottle.cork, { text: "Second" }).refused("handler"),
    ben.sees(bottle.text, "First"),
    ben.sends(bottle.uncork, undefined).refused("handler"),
    ada.sends(bottle.uncork, undefined),
    ben.sees(bottle.text, ""),
    ada.sends(bottle.cork, { text: "Third" }),
    ben.sees(bottle.text, "Third"),
  ];
});
