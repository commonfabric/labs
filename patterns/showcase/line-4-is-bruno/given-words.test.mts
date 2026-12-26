import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type { GivenStop } from "./given-state.ts";
import { explainedLater, laterWords } from "./given-words.ts";

const TIMETABLE = `4 | Bruno | orange | 2026 | Carmen
2026-01-03 | Ice rink |
No service | I called eleven times.
2026-02-02 | Drill |
No service |
2026-03-02 | Paella |
No service |
2026-04-02 | Choir |`;

function stop(date: string, name: string, closed?: string): GivenStop {
  return { date, name, note: "", origin: `${date} ${name}`, closed };
}

const RINK = stop("2026-01-03", "Ice rink");

describe("explainedLater()", () => {
  it("leaves out what the text of the line said", () => {
    const stops = [RINK, stop("2026-02-02", "Drill", "I called eleven times.")];
    expect(explainedLater(stops, TIMETABLE)).toEqual([]);
  });

  it("returns a text that was changed or added, by date", () => {
    const drill = stop("2026-02-02", "Drill", "I was ill.");
    const paella = stop("2026-03-02", "Paella", "No rice.");
    expect(explainedLater([paella, RINK, drill], TIMETABLE))
      .toEqual([drill, paella]);
  });
});

describe("laterWords()", () => {
  it("holds the two earliest texts", () => {
    const text = laterWords(
      [
        RINK,
        stop("2026-04-02", "Choir", "Third"),
        stop("2026-02-02", "Drill", "First"),
        stop("2026-03-02", "Paella", "Second"),
      ],
      TIMETABLE,
      2026,
    );
    expect(text.length).toBe(400);
    expect(text.slice(8, 200).trim()).toBe("First");
    expect(text.slice(208, 400).trim()).toBe("Second");
  });
});
