/** Exercises the station's book and its doubters. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Station from "./main.tsx";

/** The third person who says so strikes the reading for everyone. */
export const doubted =
  test("confirms everyone when three people doubt a reading", (t) => {
    const keeper = t.owner("Ragnhild");
    const dag = t.writer("Dag");
    const bjarne = t.writer("Bjarne");
    const unni = t.writer("Unni");
    const app = Station({});
    return [
      keeper.sends(app.record, {
        text:
          "1961-07-01 12.9 0\n1961-07-08 14.1 0\n1961-07-15 13.7 0\n1961-07-22 14.8 0\n1961-07-29 15.0 0\n1961-08-05 13.2 0\n1961-08-12 13.2 0\n1961-08-19 14.1 0\n1961-08-26 11.7 0\n1961-09-02 12.1 0\n1961-09-09 10.2 0\n1961-09-16 10.6 0\n1961-09-23 8.9 0\n1961-09-30 8.9 0\n1961-10-07 5.7 0\n1961-10-14 5.8 0\n1961-10-21 4.7 0\n1961-10-28 3.0 0\n1961-11-04 4.3 0\n1961-11-11 4.6 0\n1961-11-18 0.8 0\n1961-11-25 2.5 0\n1961-12-02 -0.0 0\n1961-12-09 2.9 0\n1961-12-16 1.8 0\n1961-12-23 -1.4 0\n1961-12-30 0.5 0\n1962-01-06 -2.1 9",
      }),
      dag.sends(app.sign, { message: "1959" }),
      bjarne.sends(app.sign, { message: "1955" }),
      unni.sends(app.sign, { message: "1963" }),
      unni.sends(app.doubt, { start: 1961, week: 25 }).refused("handler"),
      dag.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 25,
        warmth: 5,
        snow: -1,
        guess: -1,
        text: "We swam at Christmas.",
      }),
      bjarne.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 25,
        warmth: 5,
        snow: -1,
        guess: -1,
        text: "Dag dared me.",
      }),
      unni.sends(app.tell, {
        kind: "week" as const,
        start: 1961,
        week: 25,
        warmth: 5,
        snow: -1,
        guess: -1,
        text: "I held the towels.",
      }),
      dag.sends(app.open, { kind: "week" as const, start: 1961, week: 25 }),
      bjarne.sends(app.open, { kind: "week" as const, start: 1961, week: 25 }),
      unni.sends(app.open, { kind: "week" as const, start: 1961, week: 25 }),
      dag.sends(app.doubt, { start: 1961, week: 25 }),
      dag.sends(app.doubt, { start: 1961, week: 25 }),
      bjarne.sends(app.look, { start: 1961, week: 25 }),
      bjarne.sees(app.struck, false),
      bjarne.presses(button("The station was wrong")),
      bjarne.sees(app.confirmed, 0),
      unni.sends(app.doubt, { start: 1961, week: 25 }),
      bjarne.sees(app.struck, true),
      bjarne.sees(app.confirmed, 1),
      dag.sees(app.confirmed, 1),
      keeper.sends(app.record, { text: "1961-12-23 4.5 0" }),
      bjarne.sees(app.struck, false),
      bjarne.sees(app.reading, "4.5 °C, no snow"),
      bjarne.sees(app.confirmed, 0),
    ];
  });

/** Weeks continue the book without a gap, and only its keeper adds them. */
export const recorded =
  test("extends the chart with the lines that the keeper pastes", (t) => {
    const keeper = t.owner("Ragnhild");
    const dag = t.writer("Dag");
    const app = Station({});
    return [
      dag.sends(app.record, {
        text:
          "1961-07-01 12.9 0\n1961-07-08 14.1 0\n1961-07-15 13.7 0\n1961-07-22 14.8 0\n1961-07-29 15.0 0\n1961-08-05 13.2 0\n1961-08-12 13.2 0\n1961-08-19 14.1 0\n1961-08-26 11.7 0\n1961-09-02 12.1 0\n1961-09-09 10.2 0\n1961-09-16 10.6 0\n1961-09-23 8.9 0\n1961-09-30 8.9 0\n1961-10-07 5.7 0\n1961-10-14 5.8 0\n1961-10-21 4.7 0\n1961-10-28 3.0 0\n1961-11-04 4.3 0\n1961-11-11 4.6 0\n1961-11-18 0.8 0\n1961-11-25 2.5 0\n1961-12-02 -0.0 0\n1961-12-09 2.9 0\n1961-12-16 1.8 0\n1961-12-23 -1.4 0\n1961-12-30 0.5 0\n1962-01-06 -2.1 9",
      }).refused("policy"),
      keeper.sends(app.record, {
        text:
          "1961-07-01 12.9 0\n1961-07-08 14.1 0\n1961-07-15 13.7 0\n1961-07-22 14.8 0\n1961-07-29 15.0 0\n1961-08-05 13.2 0\n1961-08-12 13.2 0\n1961-08-19 14.1 0\n1961-08-26 11.7 0\n1961-09-02 12.1 0\n1961-09-09 10.2 0\n1961-09-16 10.6 0\n1961-09-23 8.9 0\n1961-09-30 8.9 0\n1961-10-07 5.7 0\n1961-10-14 5.8 0\n1961-10-21 4.7 0\n1961-10-28 3.0 0\n1961-11-04 4.3 0\n1961-11-11 4.6 0\n1961-11-18 0.8 0\n1961-11-25 2.5 0\n1961-12-02 -0.0 0\n1961-12-09 2.9 0\n1961-12-16 1.8 0\n1961-12-23 -1.4 0\n1961-12-30 0.5 0\n1962-01-06 -2.1 9",
      }),
      dag.sees(app.shelves, [{ start: 1961, weeks: 28 }]),
      keeper.fills(field("New measurements"), "1962-01-20 -4 10"),
      keeper.sees(
        control("status", "Lines").textContent,
        "Weeks are missing between the book and these lines.",
      ),
      keeper.sends(app.record, { text: "1962-01-20 -4 10" }).refused("handler"),
      keeper.sends(app.record, { text: "1962-01-13 cold 10" })
        .refused("handler"),
      keeper.fills(field("New measurements"), "1962-01-13 -4 10"),
      keeper.presses(button("Copy into the book")),
      keeper.lacks(field("New measurements")),
      keeper.presses(button("Paste more")),
      keeper.sees(field("New measurements").value, ""),
      dag.sees(app.shelves, [{ start: 1961, weeks: 29 }]),
      dag.lacks(field("New measurements")),
    ];
  });
