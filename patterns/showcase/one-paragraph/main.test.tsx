import { button, field, test } from "@commonfabric/pattern-language/test";
import Page from "./main.tsx";
import Profile from "./profile.fixture.tsx";

export const moves = test("words with more names take the place", (t) => {
  const anouk = t.owner("Anouk");
  const mats = t.writer("Mats");
  const pietro = t.writer("Pietro");
  const card = Profile({});
  const page = Page({ neighbors: [anouk, mats, pietro], profile: card });
  return [
    anouk.sends(card.rename, { displayName: "Anouk" }),
    mats.sends(card.rename, { displayName: "Mats" }),
    pietro.sends(card.rename, { displayName: "Pietro" }),
    anouk.sends(page.open, undefined),
    anouk.sends(page.turnTo, { place: 3 }),
    anouk.presses(button("Agree to these words", page)),
    anouk.sees(page.signatures, [{
      name: "Anouk",
      words: "Dogs are on a lead at all times.",
    }]),
    // Eight invented neighbors want the new words. Two real ones join them.
    mats.sends(page.turnTo, { place: 3 }),
    pietro.sends(page.turnTo, { place: 3 }),
    mats.sees(
      page.wordings,
      (all) =>
        all.some((w) =>
          w.text === "Dogs are on a lead at all times." && w.stands
        ),
    ),
    mats.presses(
      button(
        "Sign other words: Dogs are on a lead when children are present.",
        page,
      ),
    ),
    pietro.presses(
      button(
        "Sign other words: Dogs are on a lead when children are present.",
        page,
      ),
    ),
    mats.sees(
      page.wordings,
      (all) =>
        all.some((w) =>
          w.text === "Dogs are on a lead when children are present." && w.stands
        ) &&
        all.some((w) =>
          w.text === "Dogs are on a lead at all times." && !w.stands
        ),
    ),
    // The signature of Anouk is still for the words that Anouk read.
    anouk.sees(
      page.signatures,
      (all) =>
        all.some((g) =>
          g.name === "Anouk" && g.words === "Dogs are on a lead at all times."
        ),
    ),
    anouk.lacks(button("Take my name off", page)),
    anouk.presses(button("Agree to these words", page)),
    anouk.sees(
      page.signatures,
      (all) =>
        all.some((g) =>
          g.name === "Anouk" &&
          g.words === "Dogs are on a lead when children are present."
        ),
    ),
  ];
});

export const gestures = test("nobody signs for somebody else", (t) => {
  const anouk = t.owner("Anouk");
  const mats = t.writer("Mats");
  const guest = t.writer("Guest");
  const card = Profile({});
  const page = Page({ neighbors: [anouk, mats], profile: card });
  return [
    anouk.sends(card.rename, { displayName: "Anouk" }),
    guest.sends(card.rename, { displayName: "Guest" }),
    anouk.sends(page.open, undefined),
    // A program can call the verb, but it has no press to show for it.
    anouk.sends(page.agree, ({ read }) => ({
      wording: read(page.wordings)[0],
      words: read(page.wordings)[0].text,
    })).refused("evidence"),
    // Mats has no profile, and the guest is not on the list.
    mats.lacks(button("Agree to these words", page)),
    guest.lacks(button("Agree to these words", page)),
    anouk.sees(page.signatures, []),
  ];
});

export const objects = test("an objection brings its own words", (t) => {
  const anouk = t.owner("Anouk");
  const card = Profile({});
  const page = Page({ neighbors: [anouk], profile: card });
  return [
    anouk.sends(card.rename, { displayName: "Anouk" }),
    anouk.sends(page.open, undefined),
    anouk.presses(button("I cannot agree", page)),
    anouk.presses(button("Sign and offer these words", page)).refused(
      "handler",
    ),
    anouk.fills(
      field("Change the words until you could agree", page),
      "Dogs and their people are welcome in the courtyard.",
    ),
    anouk.presses(button("Sign and offer these words", page)),
    anouk.sees(
      page.signatures,
      (all) =>
        all.length === 1 &&
        all[0].words === "Dogs and their people are welcome in the courtyard.",
    ),
    anouk.sees(
      page.wordings,
      (all) =>
        all.some((w) =>
          w.text === "Dogs and their people are welcome in the courtyard." &&
          w.author === "Anouk"
        ),
    ),
  ];
});

export const finishes = test("all names open the gate", (t) => {
  const anouk = t.owner("Anouk");
  const card = Profile({});
  const page = Page({ neighbors: [anouk], profile: card });
  return [
    anouk.sends(card.rename, { displayName: "Anouk" }),
    anouk.sends(page.open, undefined),
    // Each invented neighbor starts with some words for this sentence, but not
    // all of them with the ones in the paragraph.
    anouk.sends(page.turnTo, { place: 1 }),
    anouk.presses(button("Let six more invented neighbors agree", page)),
    anouk.lacks(button("Let six more invented neighbors agree", page)),
    anouk.presses(button("Agree to these words", page)),
    anouk.sends(page.turnTo, { place: 2 }),
    anouk.presses(button("Agree to these words", page)),
    anouk.sends(page.turnTo, { place: 3 }),
    anouk.presses(button("Let six more invented neighbors agree", page)),
    anouk.presses(button("Let six more invented neighbors agree", page)),
    anouk.presses(button("Agree to these words", page)),
    anouk.sends(page.askInvented, { place: 4 }),
    anouk.sends(page.turnTo, { place: 4 }),
    anouk.presses(button("Agree to these words", page)),
    anouk.sees(page.done, true),
    // Signed words cannot be taken back. They can be replaced by everybody.
    anouk.lacks(button("Take my name off", page)),
  ];
});
