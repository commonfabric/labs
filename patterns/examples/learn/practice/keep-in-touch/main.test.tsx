/**
 * Lets time pass, calls friends and takes calls back.
 *
 * The clock of a test starts on November 14, 2023, and only `wait` moves it.
 */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import KeepInTouch from "./main.tsx";

export const drifts = test("somebody is due when the days are over", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({
    friends: [
      { name: "Mara", every: 30, day: "2023-10-17", note: "New job in March" },
      { name: "Emil", every: 7, day: "2023-11-13", note: "" },
    ],
  });
  return [
    ada.sees(page.headline, "Nobody is due"),
    ada.sees(page.circle, [
      { name: "Mara", when: "due in 2 days" },
      { name: "Emil", when: "due in 6 days" },
    ]),
    // Nobody is due, so the card shows who is next.
    ada.sees(page.card, "Mara"),
    wait({ days: 1 }),
    ada.sees(page.circle, [{ when: "due tomorrow" }, { name: "Emil" }]),
    wait({ days: 1 }),
    ada.sees(page.headline, "Time to call Mara"),
    ada.sees(page.circle, [{ when: "due today" }, { name: "Emil" }]),
    wait({ days: 7 }),
    // A week and three days are more of a week than 37 days are of a month.
    ada.sees(page.headline, "Time to call Emil and Mara"),
    ada.sees(page.circle, [
      { name: "Emil", when: "3 days late" },
      { name: "Mara", when: "7 days late" },
    ]),
  ];
});

export const calls = test("shows the line of the last call again", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({
    friends: [
      { name: "Mara", every: 30, day: "2023-10-01", note: "New job in March" },
      { name: "Emil", every: 7, day: "2023-11-01", note: "" },
    ],
  });
  return [
    ada.presses(button("Mara, 14 days late")),
    ada.sees(page.note, "New job in March"),
    ada.lacks(field("A line about this call")),
    ada.presses(button("We talked")),
    // Emil is due now, and the card still asks about Mara.
    ada.sees(page.card, "Mara"),
    ada.sees(page.note, ""),
    ada.sees(page.earlier, ["New job in March"]),
    ada.fills(field("A line about this call"), " The job is fine "),
    ada.presses(field("A line about this call")),
    // The field is there until the end of the next day.
    wait({ days: 1 }),
    ada.fills(field("A line about this call"), "Ask about Rome"),
    ada.presses(field("A line about this call")),
    wait({ days: 1 }),
    ada.lacks(field("A line about this call")),
    wait({ days: 28 }),
    ada.presses(button("Mara, due today")),
    ada.sees(page.note, "The job is fine\nAsk about Rome"),
    ada.lacks(field("A line about this call")),
  ];
});

export const wrongPress = test("takes a wrong press back", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({
    friends: [
      { name: "Mara", every: 30, day: "2023-10-01", note: "New job in March" },
    ],
  });
  return [
    ada.presses(button("In a week")),
    ada.presses(button("We talked")),
    // The button is off now. An event that comes anyway changes nothing.
    ada.sends(page.talked, ({ read }) => ({ friend: read(page.friends)[0] })),
    ada.sees(page.talks, (all) => all.length === 1),
    ada.sees(page.circle, [{ when: "due in 30 days" }]),
    ada.presses(button("Take this call back")),
    ada.sees(page.circle, [{ when: "put off until November 21" }]),
    ada.sees(page.note, "New job in March"),
    ada.sees(page.talks, []),
    ada.lacks(button("Take this call back")),
    // The second of two quick presses still names the day of the wrong call.
    ada.sends(page.takeBack, ({ read }) => ({
      friend: read(page.friends)[0],
      day: "2023-11-14",
    })),
    ada.sees(page.circle, [{ when: "put off until November 21" }]),
  ];
});

export const lateCorrection = test("takes an older call back", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({
    friends: [
      { name: "Mara", every: 30, day: "2023-10-01", note: "New job in March" },
    ],
  });
  return [
    ada.presses(button("We talked")),
    wait({ days: 5 }),
    ada.sees(page.circle, [{ when: "due in 25 days" }]),
    ada.presses(button("Change Mara")),
    ada.presses(button("The last call did not happen")),
    ada.sees(page.circle, [{ when: "19 days late" }]),
    ada.sees(field("Day of the last call").value, "2023-10-01"),
    ada.lacks(button("The last call did not happen")),
    ada.presses(button("Done")),
    // The first call has no other one before it.
    ada.presses(button("Change Mara")),
    ada.presses(button("The last call did not happen")),
    ada.sees(page.circle, [{ when: "no call yet" }]),
    ada.sees(page.headline, "Time to call Mara"),
  ];
});

export const several = test("keeps the calls of each friend apart", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({
    friends: [
      { name: "Mara", every: 7, day: "2023-11-01", note: "New job" },
      { name: "Emil", every: 30, day: "2023-10-01", note: "Garden" },
    ],
  });
  return [
    ada.presses(button("We talked")),
    ada.fills(field("A line about this call"), "Moving"),
    ada.presses(field("A line about this call")),
    wait({ days: 7 }),
    ada.presses(button("Mara, due today")),
    ada.presses(button("We talked")),
    ada.sees(page.earlier, ["New job", "Moving"]),
    ada.presses(button("Emil, 21 days late")),
    ada.sees(page.earlier, []),
    ada.presses(button("Mara, due in 7 days")),
    ada.presses(button("Take this call back")),
    ada.sees(page.note, "Moving"),
    ada.sees(page.earlier, ["New job"]),
  ];
});

export const waits =
  test("puts somebody off and is late again after it", (t) => {
    const ada = t.owner("Ada");
    const page = KeepInTouch({
      friends: [
        { name: "Mara", every: 30, day: "2023-10-01", note: "" },
        { name: "Emil", every: 7, day: "2023-11-05", note: "" },
      ],
    });
    return [
      ada.sees(page.card, "Mara"),
      ada.presses(button("In a month")),
      ada.presses(button("In a week")),
      ada.presses(button("In a week")),
      // Emil is the only one who is due, and the card stays with Mara.
      ada.sees(page.card, "Mara"),
      ada.sees(page.headline, "Time to call Emil"),
      ada.sees(page.circle, [{ when: "put off until November 21" }, {}]),
      wait({ days: 7 }),
      ada.sees(page.circle, [{}, { name: "Mara", when: "21 days late" }]),
      ada.presses(button("In a month")),
      ada.presses(button("Do not wait")),
      ada.sees(page.circle, [{}, { name: "Mara", when: "21 days late" }]),
    ];
  });

export const earlierDay = test("counts from a day that you enter", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({
    friends: [
      { name: "Mara", every: 30, day: "2023-10-01", note: "" },
      { name: "Emil", every: 7, day: "2023-11-05", note: "" },
    ],
  });
  return [
    // Ada called on November 12 and writes it down two days later.
    ada.presses(button("In a month")),
    ada.presses(button("Change Mara")),
    ada.fills(field("Day of the last call"), "2023-11-12"),
    ada.sees(page.circle, [{}, { name: "Mara", when: "due in 28 days" }]),
    // The page writes no day into the field while somebody types there.
    ada.sees(field("Day of the last call").value, "2023-10-01"),
    ada.presses(button("Done")),
    ada.presses(button("Change Mara")),
    ada.sees(field("Day of the last call").value, "2023-11-12"),
    // Every two weeks, the next day is November 26. Every week, it is 19.
    ada.fills(control("combobox", "How often"), "14"),
    ada.sees(page.circle, [{}, { name: "Mara", when: "due in 12 days" }]),
    ada.fills(control("combobox", "How often"), "7"),
    ada.sees(page.circle, [{}, { name: "Mara", when: "due in 5 days" }]),
    // Somebody is put off until November 21 and then needs a call later.
    ada.presses(button("Emil, 2 days late")),
    ada.presses(button("In a week")),
    ada.presses(button("Change Emil")),
    ada.fills(control("combobox", "How often"), "30"),
    ada.sees(page.circle, [{ name: "Emil", when: "due in 21 days" }, {}]),
  ];
});

export const begins = test("the first friend replaces the examples", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({});
  return [
    ada.sees(page.headline, "Time to call Mara and Grandpa Emil"),
    ada.presses(button("We talked")),
    ada.sees(page.headline, "Time to call Grandpa Emil"),
    ada.presses(button("Take this call back")),
    ada.sees(page.headline, "Time to call Mara and Grandpa Emil"),
    ada.presses(button("We talked")),
    ada.fills(field("Name of a friend"), "  Lea "),
    ada.presses(field("Name of a friend")),
    ada.sees(page.circle, [{ name: "Lea", when: "no call yet" }]),
    ada.sees(page.talks, []),
    ada.sees(page.card, "Lea"),
    ada.fills(control("combobox", "How often"), "7"),
    ada.fills(field("Day of the last call"), "2023-11-10"),
    ada.sees(page.circle, [{ when: "due in 3 days" }]),
    ada.presses(button("Done")),
    ada.lacks(field("Name")),
    // The second one leaves the first one alone.
    ada.sends(page.add, { name: "Noor" }),
    ada.sees(page.friends, [{ name: "Lea" }, { name: "Noor" }]),
  ];
});

export const keepsExample = test("an example with a new name stays", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({});
  return [
    ada.presses(button("Change Mara")),
    ada.fills(field("Name"), "Martha"),
    ada.sends(page.add, { name: "Noor" }),
    ada.sees(page.circle, [
      { name: "Martha", when: "11 days late" },
      { name: "Noor" },
    ]),
    // Time stands still for an example, and goes on for a friend.
    wait({ days: 1 }),
    ada.sees(page.circle, [{ name: "Martha", when: "12 days late" }, {}]),
  ];
});

export const exampleCall = test("takes the call of an example back", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({});
  return [
    ada.presses(button("Change Mara")),
    ada.presses(button("The last call did not happen")),
    ada.sees(page.note, ""),
    ada.presses(button("Mara, no call yet")),
  ];
});

export const lines = test("leaves out a blank line", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({
    friends: [{ name: "Mara", every: 30, day: "2023-11-14", note: "New job" }],
  });
  return [
    ada.fills(field("A line about this call"), "  "),
    ada.presses(field("A line about this call")),
    ada.sees(page.note, "New job"),
  ];
});

export const removes = test("removes somebody after a question", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({
    friends: [
      { name: "Mara", every: 30, day: "2023-10-01", note: "New job in March" },
      { name: "Emil", every: 7, day: "2023-11-05", note: "" },
    ],
  });
  return [
    ada.presses(button("We talked")),
    ada.presses(button("Change Mara")),
    ada.presses(button("Remove")),
    ada.presses(button("Keep")),
    ada.presses(button("Remove")),
    ada.presses(button("Yes, remove")),
    ada.sees(page.friends, [{ name: "Emil" }]),
    ada.sees(page.talks, []),
    // A second quick press must not meet this button on the card of Emil.
    ada.lacks(button("We talked")),
    ada.presses(button("Emil, 2 days late")),
    ada.sees(page.card, "Emil"),
  ];
});

export const empty = test("opens without anybody", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({ friends: [] });
  return [
    ada.sees(page.headline, "Nobody is due"),
    ada.lacks(button("We talked")),
  ];
});

export const names = test("refuses a name that is no help", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({
    friends: [{ name: "Mara", every: 30, note: "" }],
  });
  return [
    ada.sends(page.add, { name: "   " }).refused("handler"),
    ada.sends(page.add, { name: " Mara " }).refused("handler"),
    ada.sends(page.add, {
      name: "Somebody with a name that does not fit on a card",
    }).refused("handler"),
    ada.sees(page.friends, [{ name: "Mara" }]),
  ];
});

export const full = test("has room for 24 friends", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({
    friends: [
      { name: "1", every: 30, note: "" },
      { name: "2", every: 30, note: "" },
      { name: "3", every: 30, note: "" },
      { name: "4", every: 30, note: "" },
      { name: "5", every: 30, note: "" },
      { name: "6", every: 30, note: "" },
      { name: "7", every: 30, note: "" },
      { name: "8", every: 30, note: "" },
      { name: "9", every: 30, note: "" },
      { name: "10", every: 30, note: "" },
      { name: "11", every: 30, note: "" },
      { name: "12", every: 30, note: "" },
      { name: "13", every: 30, note: "" },
      { name: "14", every: 30, note: "" },
      { name: "15", every: 30, note: "" },
      { name: "16", every: 30, note: "" },
      { name: "17", every: 30, note: "" },
      { name: "18", every: 30, note: "" },
      { name: "19", every: 30, note: "" },
      { name: "20", every: 30, note: "" },
      { name: "21", every: 30, note: "" },
      { name: "22", every: 30, note: "" },
      { name: "23", every: 30, note: "" },
    ],
  });
  return [
    ada.sees(page.headline, "Time to call 1, 2 and 21 more"),
    ada.sends(page.add, { name: "24" }),
    ada.sends(page.add, { name: "25" }).refused("handler"),
    ada.presses(button("Change 24")),
    ada.presses(button("Remove")),
    ada.presses(button("Yes, remove")),
    ada.sends(page.add, { name: "25" }),
    ada.sees(page.friends, (all) => all.length === 24),
  ];
});

export const madeUp = test("refuses an event that no button sends", (t) => {
  const ada = t.owner("Ada");
  const page = KeepInTouch({
    friends: [{ name: "Mara", every: 30, day: "2023-10-01", note: "" }],
  });
  return [
    ada.sends(page.setEvery, ({ read }) => ({
      friend: read(page.friends)[0],
      value: "0",
    })).refused("handler"),
    ada.sends(page.putOff, ({ read }) => ({
      friend: read(page.friends)[0],
      days: 1.5,
    })).refused("handler"),
    ada.sends(page.putOff, ({ read }) => ({
      friend: read(page.friends)[0],
      days: 100000000,
    })).refused("handler"),
    ada.sends(page.setDay, ({ read }) => ({
      friend: read(page.friends)[0],
      value: "last week",
    })).refused("handler"),
    // November 15 has begun in Sydney, and November 16 nowhere.
    ada.sends(page.setDay, ({ read }) => ({
      friend: read(page.friends)[0],
      value: "2023-11-16",
    })).refused("handler"),
    ada.sees(page.circle, [{ when: "14 days late" }]),
    ada.sends(page.setDay, ({ read }) => ({
      friend: read(page.friends)[0],
      value: "2023-11-15",
    })),
    ada.sees(page.circle, [{ when: "due in 30 days" }]),
  ];
});

export const shares =
  test("a second person looks, a reader cannot write", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const kim = t.reader("Kim");
    const page = KeepInTouch({
      friends: [
        { name: "Mara", every: 30, day: "2023-10-01", note: "" },
        { name: "Emil", every: 7, day: "2023-11-05", note: "" },
      ],
    });
    return [
      // Each of them has a card of their own.
      ben.presses(button("Emil, 2 days late")),
      ben.sees(page.card, "Emil"),
      ada.sees(page.card, "Mara"),
      ben.presses(button("We talked")),
      ada.sees(page.headline, "Time to call Mara"),
      kim.presses(button("Emil, due in 7 days")),
      kim.sees(page.card, "Emil"),
      kim.presses(button("Take this call back")).refused("role"),
      kim.sends(page.add, { name: "Lea" }).refused("role"),
      ada.sees(page.friends, [{ name: "Mara" }, { name: "Emil" }]),
    ];
  });

export const together = test("two people do not undo each other", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = KeepInTouch({
    friends: [
      { name: "Mara", every: 30, day: "2023-11-14", note: "Hello" },
      { name: "Emil", every: 7, day: "2023-11-05", note: "" },
    ],
  });
  return [
    ada.presses(button("Mara, due in 30 days")),
    ada.presses(button("Change Mara")),
    // Ada begins to write, and Ben saves a line before Ada is done.
    ada.sends(
      page.beginNote,
      ({ read }) => ({ friend: read(page.friends)[0] }),
    ),
    ben.presses(button("Mara, due in 30 days")),
    ben.fills(field("A line about this call"), "From Ben"),
    ben.presses(field("A line about this call")),
    ada.sends(page.setNote, ({ read }) => ({
      friend: read(page.friends)[0],
      value: "Hello from Ada",
    })),
    ada.sees(page.note, "Hello\nFrom Ben\nHello from Ada"),
    // Alone, a person can change and remove all of it.
    ada.sends(page.setNote, ({ read }) => ({
      friend: read(page.friends)[0],
      value: "Hello",
    })),
    ada.sees(page.note, "Hello"),
    // The fields of Mara do not become the fields of Emil.
    ben.presses(button("Change Mara")),
    ben.presses(button("Remove")),
    ben.presses(button("Yes, remove")),
    ada.sees(page.card, "Emil"),
    ada.lacks(field("Name")),
  ];
});
