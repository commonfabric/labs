/** Everything that a singer or the conductor can do with the score. */

import { handler, type RequiresOwner } from "@commonfabric/pattern-language";

import { EACH } from "./plan.ts";
import { SAMPLES } from "./samples.ts";
import type { Choir, Mark, Stretch } from "./schemas.ts";

/** How many bars the piece has. */
export const BARS = 56;

const LONGEST = 160;

/** The first bar of the line that a bar stands in. */
export function lineOf(bar: number): number {
  return Math.floor((bar - 1) / 4) * 4 + 1;
}

function inPiece(bar: number): number {
  if (!Number.isInteger(bar) || bar < 1 || bar > BARS) {
    throw new Error("The piece has no such bar.");
  }
  return bar;
}

/** Chooses the voice whose line is colored. */
export const sing = handler<
  { voice: number; name: string },
  Pick<Choir, "voice" | "signature">
>(({ voice, name }, state) => {
  if (!Number.isInteger(voice) || voice < 1 || voice > 5) {
    throw new Error("The choir has five voices.");
  }
  state.voice = voice;
  if (name !== "") state.signature = name;
});

/** Signs later marks of somebody without a profile. */
export const sign = handler<
  { detail: { value: string } },
  Pick<Choir, "signature">
>(({ detail }, state) => {
  state.signature = detail.value.trim().slice(0, 40);
});

/** Turns the page. The next tap of the conductor turns it again. */
export const turn = handler<
  { from: number },
  Pick<Choir, "turned" | "turnedAt" | "taps">
>(({ from }, state) => {
  state.turned = from;
  state.turnedAt = state.taps + 0;
});

/** Opens a bar, or closes the open one if the bar is zero. */
export const choose = handler<
  { bar: number },
  Pick<Choir, "chosen" | "words" | "answer">
>(({ bar }, state) => {
  state.chosen = bar === 0 ? 0 : inPiece(bar);
  state.words = "";
  state.answer = "";
});

/** Turns to a bar and opens it. */
export const go = handler<
  { bar: number },
  Pick<
    Choir,
    | "chosen"
    | "words"
    | "answer"
    | "turned"
    | "turnedAt"
    | "taps"
  >
>(({ bar }, state) => {
  state.chosen = inPiece(bar);
  state.words = "";
  state.answer = "";
  state.turned = lineOf(bar);
  state.turnedAt = state.taps + 0;
});

/** Writes at a bar where the singer has trouble. */
export const mark = handler<
  { at: number; words: string },
  Pick<Choir, "marks" | "voice" | "words" | "signature">
>(({ at, words }, state, { issuer }) => {
  const bar = inPiece(at);
  const text = words.trim();
  if (text === "") throw new Error("Write what is difficult.");
  if (text.length > LONGEST) throw new Error("Make it shorter.");
  if (state.voice === 0) throw new Error("Choose your voice first.");
  const before = state.marks.find((m) =>
    m.singer === issuer && m.bar === bar && !m.sample
  );
  if (before === undefined) {
    state.marks.push({
      singer: issuer,
      name: state.signature === "" ? "A singer" : state.signature,
      bar,
      voice: state.voice,
      words: text,
      reply: "",
      sample: false,
    });
  } else {
    before.words = text;
    before.reply = "";
  }
  state.words = "";
});

export const writeWords = handler<
  { detail: { value: string } },
  Pick<Choir, "words">
>(({ detail }, state) => {
  state.words = detail.value;
});

/** The singer has learned the bar. */
export const learned = handler<{ mark: Mark }, Pick<Choir, "marks">>(
  ({ mark }, state, { issuer }) => {
    if (mark.singer !== issuer || mark.sample) {
      throw new Error("This is somebody else's mark.");
    }
    state.marks.remove(mark);
  },
);

export const writeAnswer = handler<
  { detail: { value: string } },
  Pick<Choir, "answer">
>(({ detail }, state) => {
  state.answer = detail.value;
});

/** Answers one singer. The same words can then go to the next one. */
export const reply = handler<
  RequiresOwner<{ mark: Mark; words: string }>,
  Pick<Choir, "answer">
>(({ mark, words }, state) => {
  const text = words.trim();
  if (text === "") throw new Error("Write an answer first.");
  if (text.length > LONGEST) throw new Error("Make it shorter.");
  mark.reply = text;
  state.answer = text;
});

/** Shows a bar on every open page. */
export const tap = handler<
  RequiresOwner<{ bar: number }>,
  Pick<Choir, "now" | "taps">
>(({ bar }, state) => {
  state.now = inPiece(bar);
  state.taps += 1;
});

/** Ends what `tap` began. */
export const rest = handler<
  RequiresOwner<{ over: boolean }>,
  Pick<Choir, "now">
>(
  (_, state) => {
    state.now = 0;
  },
);

/** Decides what a press on a bar does. */
export const conduct = handler<{ mode: number }, Pick<Choir, "mode" | "start">>(
  ({ mode }, state) => {
    state.mode = mode;
    state.start = 0;
  },
);

/** Takes the first bar of a stretch, with `first` zero, and then the last one. */
export const plan = handler<
  RequiresOwner<{ bar: number; first: number }>,
  Pick<Choir, "plan" | "start">
>(({ bar, first }, state) => {
  inPiece(bar);
  if (first === 0) {
    state.start = bar;
    return;
  }
  inPiece(first);
  if (state.plan.length >= 6) throw new Error("That is a long rehearsal.");
  state.plan.push({ from: Math.min(first, bar), to: Math.max(first, bar) });
  state.start = 0;
});

export const unplan = handler<
  RequiresOwner<{ stretch: Stretch }>,
  Pick<Choir, "plan">
>(({ stretch }, state) => {
  state.plan.remove(stretch);
});

/** Sets the rehearsal so many days from today. */
export const meet = handler<
  RequiresOwner<{ days: number }>,
  Pick<Choir, "day">
>(({ days }, state, { utcDay }) => {
  state.day = utcDay + days;
});

/** Fills a new score with a plan and with the marks of invented singers. */
export const prepare = handler<
  RequiresOwner<{ conductor: string }>,
  Pick<Choir, "bars" | "marks" | "day" | "conductor">
>(({ conductor }, state, { issuer, utcDay }) => {
  if (state.conductor !== "") throw new Error("The score is ready.");
  state.conductor = conductor === "" ? "The conductor" : conductor;
  state.day = utcDay + 1;
  for (const bar of EACH.split(" ")) state.bars.push({ number: Number(bar) });
  for (const line of SAMPLES.split("\n")) {
    state.marks.push({
      singer: issuer,
      name: line.split("|").at(0) ?? "",
      bar: Number(line.split("|").at(2) ?? "1"),
      voice: Number(line.split("|").at(1) ?? "1"),
      words: line.split("|").at(3) ?? "",
      reply: "",
      sample: true,
    });
  }
});

/** Removes the marks of the invented singers. */
export const dismiss = handler<
  RequiresOwner<{ all: boolean }>,
  Pick<Choir, "marks">
>((_, state) => {
  for (const m of state.marks.filter((x) => x.sample)) state.marks.remove(m);
});
