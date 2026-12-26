import { button, test, wait } from "@commonfabric/pattern-language/test";
import ShadowLine from "./main.tsx";
import Profile from "./profile.fixture.tsx";

export const passage = test("the strip turns dark from west to east", (t) => {
  const ines = t.owner("Ines");
  const guest = t.writer("Guest");
  const page = ShadowLine({});
  return [
    ines.sends(page.open, undefined),
    guest.sends(page.open, undefined).refused("policy"),
    ines.sends(page.move, { to: 31200, over: 0 }),
    ines.sees(page.inDark, 0),
    // 08:47 UTC: from Cádiz to Marbella, but not yet in Málaga.
    ines.sends(page.move, { to: 31620, over: 0 }),
    ines.sees(page.inDark, 5),
    guest.sees(page.inDark, 5),
    // 10:03 UTC: Spain is light again, and the shadow is over Egypt.
    ines.sends(page.move, { to: 36180, over: 0 }),
    ines.sees(page.inDark, 4),
  ];
});

export const presses = test("a press takes the second it is made", (t) => {
  const ines = t.owner("Ines");
  const farouk = t.writer("Farouk");
  const card = Profile({});
  const page = ShadowLine({ profile: card });
  return [
    ines.sends(card.rename, { displayName: "Inés" }),
    ines.sends(page.stand, { town: "Cádiz" }),
    farouk.sends(page.stand, { town: "Luxor" }),
    ines.sees(
      page.watchers,
      (all) =>
        all.some((w) => w.name === "Inés" && w.due === 31529) &&
        all.some((w) => w.name === "Somebody" && w.due === 36134),
    ),
    // A passage in real time starts 30 seconds before the shadow.
    ines.sends(page.move, { to: 31499, over: 0 }),
    ines.presses(button("Play four minutes at real speed", page)),
    wait({ seconds: 33 }),
    ines.presses(button("It is dark", page)),
    wait({ seconds: 170 }),
    ines.presses(button("It is light again", page)),
    farouk.sees(
      page.watchers,
      (all) =>
        all.some((w) =>
          w.name === "Inés" && w.dark === 31532 && w.light === 31702
        ) && all.some((w) => w.name === "Somebody" && w.dark === 0),
    ),
    // The press came late, and only one's own times can be moved.
    ines.presses(button("1 second earlier", page)),
    farouk.sends(page.correct, { seconds: -10 }),
    farouk.sees(
      page.watchers,
      (all) => all.some((w) => w.dark === 31531 && w.light === 31701),
    ),
    farouk.sends(page.light, undefined).refused("handler"),
  ];
});

export const line = test("each person adds one line", (t) => {
  const ines = t.owner("Ines");
  const page = ShadowLine({});
  return [
    ines.sends(page.say, { words: "Too early." }).refused("handler"),
    ines.sends(page.stand, { town: "Tangier" }),
    ines.sends(page.say, { words: "  The swallows stopped. " }),
    ines.sends(page.stand, { town: "Atlantis" }).refused("handler"),
    ines.sees(
      page.watchers,
      (all) =>
        all.length === 1 &&
        all.some((w) => w.words === "The swallows stopped."),
    ),
  ];
});
