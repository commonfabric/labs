/** Checks the times of the clicks without a sound card or a browser. */

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { type Pulse, takeBeats } from "./beats.mts";

describe("takeBeats()", () => {
  it("keeps time when its calls come at uneven moments", () => {
    const pulse: Pulse = { at: 0, place: 0 };
    const times: number[] = [];
    for (const now of [0, 0.31, 0.33, 0.9, 1.4, 1.95, 2.3]) {
      const due = takeBeats(pulse, now, now + 0.6, 120, 4);
      for (const beat of due) times.push(beat.at);
    }
    expect(times).toEqual([0, 0.5, 1, 1.5, 2, 2.5]);
  });

  it("counts the beats of each bar", () => {
    const due = takeBeats({ at: 0, place: 0 }, 0, 3.5, 60, 3);
    expect(due.map((beat) => beat.place)).toEqual([0, 1, 2, 0]);
  });

  it("leaves out the beats of a pause and stays in the same bar", () => {
    const pulse: Pulse = { at: 1, place: 1 };
    expect(takeBeats(pulse, 10, 10.5, 60, 4)).toEqual([{ at: 10, place: 2 }]);
  });
});
