/** Knitters appear by the names in their own profiles. */

import { including, test } from "@commonfabric/pattern-language/test";

import TwoSleeves from "./main.tsx";
import { ProfileFixture } from "./profile.fixture.tsx";

/** Nobody chooses or types a name on this page. */
export const names = test("a knitter appears by their profile name", (t) => {
  const solveig = t.owner("Solveig");
  const callum = t.writer("Callum");
  const mari = t.reader("Mari");
  const card = ProfileFixture({});
  const sweater = TwoSleeves({ profile: card });
  return [
    solveig.sends(card.rename, { displayName: " Solveig Aas " }),
    solveig.sends(sweater.sit, { side: "left" }),
    mari.sees(sweater.sleeves, [
      { side: "left", knitter: "Solveig Aas", example: "Tiril" },
      { side: "right", knitter: "", example: "Ingunn" },
    ]),
    solveig.sends(sweater.addNote, { round: 47, text: "Count twice." }),
    mari.sees(
      sweater.notes,
      including([{ round: 47, by: "Solveig Aas", text: "Count twice." }]),
    ),

    // Taking the same sleeve again brings a new name from the profile.
    solveig.sends(card.rename, { displayName: "Solveig Berg" }),
    solveig.sends(sweater.sit, { side: "left" }),
    mari.sees(sweater.sleeves, [{ knitter: "Solveig Berg" }, { knitter: "" }]),

    callum.sends(sweater.leave, { side: "left" }).refused("handler"),
    solveig.sends(sweater.leave, { side: "left" }),
    mari.sees(sweater.sleeves, [{ knitter: "" }, { knitter: "" }]),
  ];
});

/** Someone else's profile must not lend its name. */
export const strangers = test("only one's own profile gives a name", (t) => {
  const solveig = t.owner("Solveig");
  const callum = t.writer("Callum");
  const card = ProfileFixture({});
  const sweater = TwoSleeves({ profile: card });
  return [
    solveig.sends(card.rename, { displayName: "Solveig Aas" }),
    // The page finds Solveig's profile here, which does not name Callum.
    callum.sends(sweater.sit, { side: "right" }),
    solveig.sees(sweater.sleeves, [
      { knitter: "" },
      { knitter: "Someone without a profile" },
    ]),
    // Without a profile a person still knits.
    callum.sends(sweater.finishRound, { round: 63 }),
    solveig.sees(sweater.sleeves, [{ done: 46 }, { done: 63 }]),
  ];
});
