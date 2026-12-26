import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { NOTES } from "../notes.ts";
import { firstNote, hertz, tones } from "./tones.mts";

/** Two voices: a note over the bar line, and two notes with a rest between. */
const SHORT = "2,2,60;4,2,62|0,1,48;5,1,50";

describe("tones", () => {
  it("cuts a note where the bars begin and end", () => {
    expect(tones(SHORT, 2, 2)).toEqual([
      { voice: 1, at: 0, beats: 1, pitch: 60 },
      { voice: 1, at: 1, beats: 2, pitch: 62 },
      { voice: 2, at: 2, beats: 1, pitch: 50 },
    ]);
  });

  it("leaves no bar of the score silent", () => {
    for (let bar = 1; bar <= 56; bar++) {
      expect(tones(NOTES, bar, bar).length).toBeGreaterThan(0);
    }
    const voices = tones(NOTES, 1, 56).map((t) => t.voice);
    expect(new Set(voices)).toEqual(new Set([1, 2, 3, 4, 5]));
  });
});

describe("firstNote", () => {
  it("finds the next note after a rest", () => {
    expect(firstNote(SHORT, 1, 1)?.pitch).toBe(60);
    expect(firstNote(SHORT, 2, 2)?.pitch).toBe(50);
    expect(firstNote(SHORT, 3, 2)).toBeUndefined();
  });

  it("gives the second altos an E in bar 42", () => {
    expect(firstNote(NOTES, 42, 3)?.pitch).toBe(64);
  });
});

describe("hertz", () => {
  it("counts from the A above middle C", () => {
    expect(hertz(69)).toBe(440);
    expect(hertz(57)).toBe(220);
  });
});
