/**
 * Plays the language model, and follows a flat from the text to the ratings.
 *
 * A test cannot search what the server sends to a browser. That was done by hand:
 * three people had the page open, one rated, and the bytes of that rating were in
 * none of the frames that reached the others.
 */

import {
  button,
  control,
  field,
  mock,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import FlatHunt from "./main.tsx";

export const checks = test("a person checks what the model found", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const hunt = FlatHunt({});
  return [
    mock("model", {
      ok:
        '{"address":"14 Linden Row\\n2nd floor","rent":1840,"good":["Balcony","Oak\\nfloors"],"bad":["No lift"]}',
    }),
    ada.sends(hunt.join, { name: "Ada" }),
    ben.sends(hunt.join, { name: "Ben" }),
    ada.fills(field("Advertisement"), "Flat, 14 Linden\nRow. 1,480 a month."),
    ada.presses(button("Read it")),
    ada.sees(hunt.waiting, true),
    wait(1),
    ada.sees(hunt.reading, { rent: 1840 }),
    ada.sees(hunt.doubt, "This rent does not stand in the text. Is it a sum?"),
    // Nothing is saved, and Ben does not see what Ada is checking.
    ada.sees(hunt.flats, []),
    ben.lacks(button("Save this flat")),
    // 148 is only a part of a number in the text.
    ada.fills(field("Rent"), "148"),
    ada.sees(hunt.doubt, "This rent does not stand in the text. Is it a sum?"),
    ada.fills(field("Rent"), "1,480"),
    ada.fills(field("Bad"), "- No lift\n\n- 4th floor"),
    ada.sees(hunt.doubt, ""),
    ada.presses(button("Save this flat")),
    ben.sees(hunt.flats, [{
      address: "14 Linden Row 2nd floor",
      rent: 1480,
      good: ["Balcony", "Oak floors"],
      bad: ["No lift", "4th floor"],
      advert: "Flat, 14 Linden\nRow. 1,480 a month.",
    }]),
    // A second press from an old page saves nothing.
    ada.sends(hunt.save, { address: "X", rent: "1", good: "", bad: "" })
      .refused("handler"),
  ];
});

export const alone = test("fills in the fields without a model", (t) => {
  const ada = t.owner("Ada");
  const hunt = FlatHunt({});
  return [
    mock("model", { error: "Timeout" }),
    ada.sends(hunt.join, { name: "Ada" }),
    ada.presses(button("Try an example")),
    ada.presses(button("Read it")),
    ada.sees(hunt.waiting, true),
    wait(1),
    ada.sees(hunt.problem, "Timeout"),
    ada.sees(hunt.doubt, "The address is missing. The rent is missing."),
    ada.fills(field("Address"), "4 Linden Row"),
    ada.sees(
      hunt.doubt,
      "This address does not stand in the text. The rent is missing.",
    ),
    ada.fills(field("Address"), "14 Linden Row"),
    // Two numbers are no rent, so nobody saves 148030 for 1480 + 30.
    ada.fills(field("Rent"), "1480 + 30"),
    ada.sees(hunt.doubt, "The rent has to be one number."),
    ada.sends(hunt.save, { address: "A", rent: "1480 + 30", good: "", bad: "" })
      .refused("handler"),
    ada.fills(field("Rent"), "€ 1.510"),
    ada.sends(hunt.save, {
      address: "A",
      rent: "",
      good: "1\n2\n3\n4\n5\n6\n7",
      bad: "",
    }).refused("handler"),
    // The fields that Ada has typed count, also if the event has older ones.
    ada.sends(hunt.save, { address: "14 Lind", rent: "1", good: "", bad: "" }),
    ada.sees(hunt.flats, [{ address: "14 Linden Row", rent: 1510 }]),
    // Alone there is nobody to keep a rating from.
    ada.sees(hunt.toRate, 0),
  ];
});

export const opens = test("the last rating opens all of them", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const hunt = FlatHunt({
    flats: [{
      address: "14 Linden Row",
      rent: 1480,
      good: ["Balcony"],
      bad: [],
      advert: "",
      gone: false,
      rated: [],
      votes: [],
      before: [],
      mine: 0,
    }],
  });
  return [
    ada.sends(hunt.join, { name: "Ada" }),
    ben.sends(hunt.join, { name: "Ben" }),
    ada.sends(
      hunt.rate,
      ({ read }) => ({ flat: read(hunt.flats)[0], stars: 2 }),
    ),
    ben.sends(
      hunt.rate,
      ({ read }) => ({ flat: read(hunt.flats)[0], stars: 3 }),
    ),
    wait(1),
    // Cleo is still missing, and only the friends can know that.
    ben.sees(hunt.flats, (f) => f[0].rated.length === 2),
    ada.sends(hunt.open, ({ read }) => ({ flat: read(hunt.flats)[0] })),
    ben.sees(hunt.flats, [{ votes: [] }]),
    cleo.sends(hunt.join, { name: "Cleo" }),
    ada.presses(button("Everybody is here")),
    wait(1),
    // Nobody reads anything yet, the owner neither, and not with a command.
    ada.sees(hunt.flats, [{ votes: [] }]),
    ada.sends(hunt.open, ({ read }) => ({ flat: read(hunt.flats)[0] })),
    ada.sees(hunt.flats, [{ votes: [] }]),
    ben.sends(hunt.open, ({ read }) => ({ flat: read(hunt.flats)[0] }))
      .refused("role"),
    ben.sees(hunt.toRate, 0),
    cleo.sees(hunt.toRate, 1),
    // Ben rates again. That is still one rating, and the last one counts.
    ben.sends(
      hunt.rate,
      ({ read }) => ({ flat: read(hunt.flats)[0], stars: 5 }),
    ),
    ben.sees(hunt.flats, [{ mine: 5 }]),
    ada.sees(hunt.flats, [{ mine: 2 }]),
    cleo.sends(
      hunt.rate,
      ({ read }) => ({ flat: read(hunt.flats)[0], stars: 2 }),
    ),
    wait(1),
    cleo.sees(hunt.flats, [
      { votes: [{ stars: 2 }, { stars: 5 }, { stars: 2 }] },
    ]),
    ben.sees(
      control("note", "Best").textContent,
      "The best so far is 14 Linden Row, with 3.0 of 5.",
    ),
    // Now nobody can follow the others any more.
    ada.sends(hunt.rate, ({ read }) => ({
      flat: read(hunt.flats)[0],
      stars: 5,
    })).refused("handler"),
    // A new round begins closed.
    ben.sends(
      hunt.startAgain,
      ({ read }) => ({ flat: read(hunt.flats)[0] }),
    ),
    ben.sees(hunt.flats, [{ votes: [], rated: [] }]),
    ada.sees(hunt.toRate, 1),
    ada.sends(
      hunt.rate,
      ({ read }) => ({ flat: read(hunt.flats)[0], stars: 1 }),
    ),
    ben.sends(
      hunt.rate,
      ({ read }) => ({ flat: read(hunt.flats)[0], stars: 1 }),
    ),
    wait(1),
    ben.sees(hunt.flats, [{ votes: [] }]),
    cleo.sends(
      hunt.rate,
      ({ read }) => ({ flat: read(hunt.flats)[0], stars: 1 }),
    ),
    wait(1),
    cleo.sees(hunt.flats, [{
      votes: [{}, {}, { stars: 1 }],
      before: [{}, { stars: 5 }, {}],
    }]),
  ];
});

export const leaves = test("somebody leaves, and somebody never rates", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const dan = t.writer("Dan");
  const hunt = FlatHunt({
    flats: [{
      address: "14 Linden Row",
      rent: 1480,
      good: ["Balcony"],
      bad: [],
      advert: "",
      gone: false,
      rated: [],
      votes: [],
      before: [],
      mine: 0,
    }],
  });
  return [
    ada.sends(hunt.join, { name: "Ada" }),
    ben.sends(hunt.join, { name: "Ben" }),
    cleo.sends(hunt.join, { name: "Cleo" }),
    dan.sends(hunt.join, { name: "Dan" }),
    ada.sends(hunt.allHere, undefined),
    ada.sends(
      hunt.rate,
      ({ read }) => ({ flat: read(hunt.flats)[0], stars: 4 }),
    ),
    ben.sends(
      hunt.rate,
      ({ read }) => ({ flat: read(hunt.flats)[0], stars: 2 }),
    ),
    cleo.sends(
      hunt.rate,
      ({ read }) => ({ flat: read(hunt.flats)[0], stars: 1 }),
    ),
    // The rating of Cleo goes with them.
    cleo.presses(button("Leave the hunt")),
    cleo.presses(button("Yes, leave")),
    wait(1),
    ben.sees(hunt.flats, [{ votes: [] }]),
    ben.lacks(button("Go on without Dan")),
    ben.sends(
      hunt.goOnWithout,
      ({ read }) => ({ person: read(hunt.people)[2] }),
    ).refused("role"),
    ada.presses(button("Go on without Dan")),
    ada.presses(button("No")),
    ben.sees(hunt.flats, [{ votes: [] }]),
    ada.presses(button("Go on without Dan")),
    ada.presses(button("Yes, go on")),
    wait(1),
    ben.sees(hunt.flats, [{ votes: [{ stars: 4 }, { stars: 2 }] }]),
    // Dan comes back. They read what is open, and cannot rate it any more.
    dan.sends(hunt.join, { name: "Dan" }),
    dan.sends(hunt.rate, ({ read }) => ({
      flat: read(hunt.flats)[0],
      stars: 5,
    })).refused("handler"),
    dan.sees(hunt.toRate, 0),
    dan.sees(hunt.flats, (f) => f[0].votes.length === 2),
  ];
});

export const strangers =
  test("only friends rate, and a flat goes in two steps", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const kim = t.reader("Kim");
    const hunt = FlatHunt({
      flats: [{
        address: "14 Linden Row",
        rent: 1480,
        good: ["Balcony"],
        bad: [],
        advert: "",
        gone: false,
        rated: [],
        votes: [],
        before: [],
        mine: 0,
      }],
    });
    return [
      ada.sends(hunt.join, { name: "Ada" }),
      ben.sends(hunt.rate, ({ read }) => ({
        flat: read(hunt.flats)[0],
        stars: 3,
      })).refused("handler"),
      ada.sends(hunt.rate, ({ read }) => ({
        flat: read(hunt.flats)[0],
        stars: 4.5,
      })).refused("handler"),
      // Ben leaves, and Ada is alone. Her own rating alone does not open.
      ben.sends(hunt.join, { name: "Ben" }),
      ada.sends(hunt.allHere, undefined),
      ada.sends(
        hunt.rate,
        ({ read }) => ({ flat: read(hunt.flats)[0], stars: 4 }),
      ),
      ben.sends(hunt.leave, undefined),
      wait(1),
      ada.sees(hunt.flats, [{ votes: [] }]),
      kim.lacks(button("Leave the hunt")),
      kim.sees(hunt.flats, [{ address: "14 Linden Row" }]),
      ada.sends(
        hunt.removeFlat,
        ({ read }) => ({ flat: read(hunt.flats)[0] }),
      ).refused("handler"),
      ada.sends(
        hunt.setGone,
        ({ read }) => ({ flat: read(hunt.flats)[0], gone: true }),
      ),
      ada.sends(
        hunt.removeFlat,
        ({ read }) => ({ flat: read(hunt.flats)[0] }),
      ),
      ada.sees(hunt.flats, []),
    ];
  });

export const strange = test("takes only whole stars from 1 to 5", (t) => {
  const ada = t.owner("Ada");
  const hunt = FlatHunt({
    flats: [{
      address: "A 1",
      rent: 5,
      good: [],
      bad: [],
      advert: "",
      gone: false,
      rated: [],
      votes: [],
      before: [],
      mine: 0,
    }],
  });
  return [
    ada.sends(hunt.join, { name: "Ada" }),
    ada.sends(hunt.rate, ({ read }) => ({
      flat: read(hunt.flats)[0],
      stars: 2.5,
    })).refused("handler"),
    ada.sends(hunt.rate, ({ read }) => ({
      flat: read(hunt.flats)[0],
      stars: 0,
    })).refused("handler"),
  ];
});
