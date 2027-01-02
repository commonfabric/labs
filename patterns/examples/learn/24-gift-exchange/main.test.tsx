/**
 * Who can take part and who can draw.
 *
 * `cf test` creates at most one instance for an event, so no test here draws the
 * names. `envelope.test.tsx` checks what two people receive of one envelope, and
 * the comment in `main.tsx` shows how to check all of them with `cf read`.
 */

import { button, field, test } from "@commonfabric/pattern-language/test";

import Profile from "../testing/profile.tsx";
import Envelope from "./envelope.tsx";
import GiftExchange from "./main.tsx";

export const three = test("only the owner draws, from three names", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const gifts = GiftExchange({});
  return [
    ada.sends(gifts.join, { name: "Ada" }),
    ben.sends(gifts.join, { name: "Ben" }),
    ada.lacks(button("Draw the names")),
    ada.sends(gifts.draw, undefined).refused("handler"),
    cleo.sends(gifts.join, { name: "Cleo" }),
    ben.lacks(button("Draw the names")),
    ben.sends(gifts.draw, undefined).refused("role"),
    ben.sends(gifts.startOver, undefined).refused("role"),
    ada.sees(button("Draw the names").textContent, "Draw the names"),
  ];
});

export const again = test("asks before a draw goes", (t) => {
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
    ben.lacks(button("Put all names back in the hat", gifts)),
    ada.presses(button("Put all names back in the hat", gifts)),
    ada.presses(button("Keep this draw", gifts)),
    ada.sees(gifts.matches, (m) => m.length === 1),
    ada.presses(button("Put all names back in the hat", gifts)),
    ada.presses(button("Yes, take all envelopes back", gifts)),
    ada.sees(gifts.matches, (m) => m.length === 0),
    ben.lacks(button("Open your envelope", gifts)),
  ];
});

export const wishes = test("everybody sees a wish, from a participant", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const gifts = GiftExchange({});
  return [
    ben.sends(gifts.wish, { text: "Tea" }).refused("handler"),
    ben.sends(gifts.join, { name: "Ben" }),
    ben.sends(gifts.wish, { text: " Tea " }),
    ada.sees(gifts.wishes, (w) => w[0].text === "Tea"),
    // A second wish replaces the first one.
    ben.sends(gifts.wish, { text: "Socks" }),
    ada.sees(gifts.wishes, (w) => w.length === 1 && w[0].text === "Socks"),
  ];
});

export const typed = test("offers a typed name beside a profile", (t) => {
  const ada = t.owner("Ada");
  const card = Profile({});
  const gifts = GiftExchange({ profile: card });
  return [
    ada.sends(card.rename, { displayName: "Ada Lovelace" }),
    ada.sees(button("Put my name in the hat: Ada Lovelace", gifts).count, 1),
    ada.sees(field("Your name", gifts).count, 1),
    ada.sends(gifts.join, { name: "Countess" }),
    ada.sees(gifts.people, [{ name: "Countess" }]),
  ];
});
