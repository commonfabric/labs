/** What two people receive of the same envelope. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import Envelope from "./envelope.tsx";
import GiftExchange from "./main.tsx";

export const sealed = test("only the giver receives the name", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const envelope = Envelope({ giver: ben, receiver: ada });
  const gifts = GiftExchange({
    people: [
      { principal: ada, name: "Ada" },
      { principal: ben, name: "Ben" },
    ],
    matches: [{ giver: ben, envelope }],
  });
  return [
    ben.presses(button("Open your envelope", gifts)),
    ben.sees(control("status", "Your match", gifts).textContent, "Ada"),
    // Ada owns the space, and the page asks for the name here too.
    ada.sees(
      control("note", "Envelope of Ben", gifts).textContent,
      "✉️ Sealed",
    ),
    ada.lacks(button("Open your envelope", gifts)),
  ];
});

export const emptied = test("only an owner empties an envelope", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const envelope = Envelope({ giver: ben, receiver: ada });
  const gifts = GiftExchange({
    people: [
      { principal: ada, name: "Ada" },
      { principal: ben, name: "Ben" },
    ],
    matches: [{ giver: ben, envelope }],
  });
  return [
    ben.sends(envelope.empty, undefined).refused("role"),
    ben.sees(button("Open your envelope", gifts).count, 1),
    ada.sends(envelope.empty, undefined),
    ben.lacks(button("Open your envelope", gifts)),
  ];
});
