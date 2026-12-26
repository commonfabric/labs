/** Exercises the guest list, whose names come from people's own profiles. */

import { button, test } from "@commonfabric/pattern-language/test";

import Station from "./main.tsx";
import { ProfileFixture } from "./profile.fixture.tsx";

/** The person writes only the year of birth, and may sign again. */
export const signed =
  test("takes the name from the profile of the person who signs", (t) => {
    const ines = t.owner("Ines");
    const card = ProfileFixture({});
    const app = Station({ profile: card });
    return [
      ines.sends(app.sign, { message: "Ines 1982" }).refused("handler"),
      ines.sends(app.sign, { message: "82" }).refused("handler"),
      ines.sends(app.sign, { message: "1982" }),
      ines.sees(app.regulars, [{ name: "A visitor" }]),
      ines.sends(card.rename, { displayName: " Ines Moen " }),
      ines.sends(app.sign, { message: "1982" }),
      ines.sees(app.regulars, [{ name: "Ines Moen" }]),
    ];
  });

/** Nobody can sign as someone else. */
export const strangers =
  test("does not take a name from another person's profile", (t) => {
    const ines = t.owner("Ines");
    const leif = t.writer("Leif");
    const card = ProfileFixture({});
    const app = Station({ profile: card });
    return [
      ines.sends(card.rename, { displayName: "Ines Moen" }),
      ines.sends(app.sign, { message: "1982" }),
      // Here the page finds a profile that does not name Leif.
      leif.sends(app.sign, { message: "1950" }),
      ines.sees(app.regulars, [{ name: "Ines Moen" }, { name: "A visitor" }]),
    ];
  });

/** The board tells people apart by who they are and not by their names. */
export const namesakes =
  test("keeps two people with the same name apart on the board", (t) => {
    const ines = t.owner("Ines");
    const leif = t.writer("Leif");
    const app = Station({});
    return [
      ines.sends(app.record, { text: "1961-07-01 12.9 0" }),
      ines.sends(app.sign, { message: "1982" }),
      leif.sends(app.sign, { message: "1950" }),
      leif.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 0,
        warmth: 4,
        snow: -1,
        guess: -1,
        text: "Shirtsleeves on the quay.",
      }),
      ines.presses(button("A visitor 1")),
      ines.sees(button("A visitor 1")["aria-pressed"], true),
      ines.sees(button("A visitor 0")["aria-pressed"], false),
    ];
  });

/** Opening the book brings the name that the profile has now. */
export const renamed =
  test("follows a new name in the profile when the book is opened", (t) => {
    const ines = t.owner("Ines");
    const card = ProfileFixture({});
    const app = Station({ profile: card });
    return [
      ines.sends(app.record, { text: "1961-07-01 12.9 0" }),
      ines.sends(card.rename, { displayName: "Ines Moen" }),
      ines.sends(app.sign, { message: "1982" }),
      ines.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 0,
        warmth: 4,
        snow: -1,
        guess: -1,
        text: "My mother says that it was warm.",
      }),
      ines.sends(card.rename, { displayName: "Ines Lund" }),
      ines.sees(app.regulars, [{ name: "Ines Moen" }]),
      ines.sends(app.open, { kind: "week" as const, start: 1961, week: 0 }),
      ines.sees(app.regulars, [{ name: "Ines Lund" }]),
      ines.sees(app.memories, [{
        name: "Ines Lund",
        source: "Ines Lund, not born yet: shirtsleeves",
        text: "My mother says that it was warm.",
      }]),
    ];
  });
