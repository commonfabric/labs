/** Exercises what a person sees before and after writing a memory. */

import { button, test } from "@commonfabric/pattern-language/test";

import Station from "./main.tsx";

/** Week 25 begins on December 23. */
export const sealed =
  test("hides a reading until the viewer writes a memory of the week", (t) => {
    const keeper = t.owner("Ragnhild");
    const dag = t.writer("Dag");
    const unni = t.writer("Unni");
    const app = Station({});
    return [
      keeper.sends(app.record, {
        text:
          "1961-07-01 12.9 0\n1961-07-08 14.1 0\n1961-07-15 13.7 0\n1961-07-22 14.8 0\n1961-07-29 15.0 0\n1961-08-05 13.2 0\n1961-08-12 13.2 0\n1961-08-19 14.1 0\n1961-08-26 11.7 0\n1961-09-02 12.1 0\n1961-09-09 10.2 0\n1961-09-16 10.6 0\n1961-09-23 8.9 0\n1961-09-30 8.9 0\n1961-10-07 5.7 0\n1961-10-14 5.8 0\n1961-10-21 4.7 0\n1961-10-28 3.0 0\n1961-11-04 4.3 0\n1961-11-11 4.6 0\n1961-11-18 0.8 0\n1961-11-25 2.5 0\n1961-12-02 -0.0 0\n1961-12-09 2.9 0\n1961-12-16 1.8 0\n1961-12-23 -1.4 0\n1961-12-30 0.5 0\n1962-01-06 -2.1 9",
      }),
      dag.sends(app.sign, { message: "1959" }),
      unni.sends(app.sign, { message: "1963" }),
      dag.sends(app.look, { start: 1961, week: 25 }),
      unni.sends(app.look, { start: 1961, week: 25 }),
      dag.sees(app.reading, ""),
      dag.presses(button("Over the shoes 5 to 19 cm")),
      dag.sends(app.open, { kind: "week" as const, start: 1961, week: 25 })
        .refused("handler"),
      dag.sends(app.remember, { message: "Father carried me to church." }),
      dag.sees(app.reading, ""),
      dag.sees(app.confirmed, 0),
      dag.sends(app.remember, { message: "And back." }).refused("handler"),
      unni.sends(app.open, { kind: "week" as const, start: 1961, week: 25 })
        .refused("handler"),
      dag.presses(button("Open the station's book")),
      dag.sees(app.reading, "−1.4 °C, no snow"),
      dag.sees(app.total, 1),
      dag.sees(app.memories, [
        {
          name: "A visitor",
          source: "A visitor, 2: over the shoes",
          warmth: -1,
          snow: 2,
        },
      ]),
      unni.sees(app.reading, ""),
      dag.sends(app.look, { start: 1961, week: 24 }),
      dag.sees(app.reading, ""),
    ];
  });

/** An answer opens every week that it covers and nothing else. */
export const christmases =
  test("opens only Christmas to someone who answers about it", (t) => {
    const keeper = t.owner("Ragnhild");
    const kjell = t.writer("Kjell");
    const app = Station({});
    return [
      keeper.sends(app.record, {
        text:
          "1961-07-01 12.9 0\n1961-07-08 14.1 0\n1961-07-15 13.7 0\n1961-07-22 14.8 0\n1961-07-29 15.0 0\n1961-08-05 13.2 0\n1961-08-12 13.2 0\n1961-08-19 14.1 0\n1961-08-26 11.7 0\n1961-09-02 12.1 0\n1961-09-09 10.2 0\n1961-09-16 10.6 0\n1961-09-23 8.9 0\n1961-09-30 8.9 0\n1961-10-07 5.7 0\n1961-10-14 5.8 0\n1961-10-21 4.7 0\n1961-10-28 3.0 0\n1961-11-04 4.3 0\n1961-11-11 4.6 0\n1961-11-18 0.8 0\n1961-11-25 2.5 0\n1961-12-02 -0.0 0\n1961-12-09 2.9 0\n1961-12-16 1.8 0\n1961-12-23 -1.4 0\n1961-12-30 0.5 0\n1962-01-06 -2.1 9",
      }),
      kjell.sends(app.sign, { message: "1961" }),
      kjell.sends(app.look, { start: 1961, week: 25 }),
      kjell.presses(button("Every Christmas")),
      kjell.sees(app.reading, ""),
      kjell.presses(button("Every one of them")),
      kjell.sends(app.remember, { message: "Every single one." }),
      kjell.sees(app.reading, ""),
      kjell.presses(button("One week")),
      kjell.sees(app.reading, ""),
      kjell.presses(button("Open the station's book")),
      kjell.sees(app.reading, "−1.4 °C, no snow"),
      kjell.sends(app.ask, { kind: "christmas" as const }),
      kjell.sees(app.reading, "0 of 1"),
      kjell.presses(button("One week")),
      kjell.sees(app.reading, "−1.4 °C, no snow"),
      kjell.sends(app.look, { start: 1961, week: 24 }),
      kjell.sees(app.reading, ""),
      kjell.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 25,
        warmth: 1,
        snow: -1,
        guess: -1,
        text: "Now I remember it exactly.",
      }).refused("handler"),
      kjell.sends(app.tell, {
        kind: "christmas" as const,
        start: 1961,
        week: 0,
        warmth: -1,
        snow: -1,
        guess: 3,
        text: "I meant one out of three.",
      }).refused("handler"),
      kjell.sees(app.total, 1),
    ];
  });

/** The station measures on after someone has seen the entire book. */
export const later =
  test("hides new weeks from someone who has opened the entire book", (t) => {
    const keeper = t.owner("Ragnhild");
    const petter = t.writer("Petter");
    const app = Station({});
    return [
      keeper.sends(app.record, {
        text:
          "1961-07-01 12.9 0\n1961-07-08 14.1 0\n1961-07-15 13.7 0\n1961-07-22 14.8 0\n1961-07-29 15.0 0\n1961-08-05 13.2 0\n1961-08-12 13.2 0\n1961-08-19 14.1 0\n1961-08-26 11.7 0\n1961-09-02 12.1 0\n1961-09-09 10.2 0\n1961-09-16 10.6 0\n1961-09-23 8.9 0\n1961-09-30 8.9 0\n1961-10-07 5.7 0\n1961-10-14 5.8 0\n1961-10-21 4.7 0\n1961-10-28 3.0 0\n1961-11-04 4.3 0\n1961-11-11 4.6 0\n1961-11-18 0.8 0\n1961-11-25 2.5 0\n1961-12-02 -0.0 0\n1961-12-09 2.9 0\n1961-12-16 1.8 0\n1961-12-23 -1.4 0\n1961-12-30 0.5 0\n1962-01-06 -2.1 9",
      }),
      petter.sends(app.sign, { message: "1999" }),
      petter.sends(app.tell, {
        kind: "winters" as const,
        start: 1961,
        week: 0,
        warmth: -1,
        snow: -1,
        guess: 2,
        text: "I looked it up.",
      }),
      petter.sends(app.open, {
        kind: "winters" as const,
        start: 1961,
        week: 0,
      }),
      petter.sends(app.look, { start: 1961, week: 27 }),
      petter.sees(app.reading, "−2.1 °C, 9 cm of snow"),
      petter.presses(button("Look closer")),
      keeper.sends(app.record, { text: "1962-01-13 -9.9 61" }),
      petter.sends(app.look, { start: 1961, week: 28 }),
      petter.sees(app.reading, ""),
      petter.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 28,
        warmth: 0,
        snow: 4,
        guess: -1,
        text: "The ferry stood still.",
      }),
      petter.sees(app.reading, ""),
      petter.sees(app.confirmed, 0),
      petter.sends(app.open, { kind: "week" as const, start: 1961, week: 28 }),
      petter.sees(app.reading, "−9.9 °C, 61 cm of snow"),
      petter.sees(app.confirmed, 1),
    ];
  });

/** One line that cannot be read keeps the others out of the book as well. */
export const unclear = test("refuses a line without a real year", (t) => {
  const keeper = t.owner("Ragnhild");
  const leif = t.writer("Leif");
  const app = Station({});
  return [
    keeper.sends(app.record, { text: "1961-07-01 12.9 0\n19x1-07-08 14.1 0" })
      .refused("handler"),
    keeper.sends(app.record, { text: "1961-07-01 12.9 0\n1961-07-08 14.1 0" }),
    leif.sees(app.total, 0),
  ];
});

/** Each refusal leaves the memories as they were. */
export const refusals =
  test("refuses incomplete memories and weeks without a reading", (t) => {
    const keeper = t.owner("Ragnhild");
    const leif = t.writer("Leif");
    const app = Station({});
    return [
      keeper.sends(app.record, {
        text:
          "1961-07-01 12.9 0\n1961-07-08 14.1 0\n1961-07-15 13.7 0\n1961-07-22 14.8 0\n1961-07-29 15.0 0",
      }),
      leif.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 3,
        warmth: 1,
        snow: -1,
        guess: -1,
        text: "Cold.",
      })
        .refused("handler"),
      leif.sends(app.sign, { message: "1950" }),
      leif.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 3,
        warmth: 1,
        snow: -1,
        guess: -1,
        text: "  ",
      })
        .refused("handler"),
      leif.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 3,
        warmth: 1,
        snow: 6,
        guess: -1,
        text: "Cold.",
      })
        .refused("handler"),
      leif.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 3.5,
        warmth: 1,
        snow: -1,
        guess: -1,
        text: "Cold.",
      })
        .refused("handler"),
      leif.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 40,
        warmth: 1,
        snow: -1,
        guess: -1,
        text: "Cold.",
      })
        .refused("handler"),
      leif.sees(app.total, 0),
      leif.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 3,
        warmth: 1,
        snow: -1,
        guess: -1,
        text: "Cold.",
      }),
      leif.sees(app.total, 1),
      leif.sees(app.confirmed, 0),
    ];
  });
