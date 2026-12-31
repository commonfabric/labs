/** @jsxImportSource @commonfabric/pattern-language */

/** What a singer and what the conductor finds under the score. */

import {
  pattern,
  type PatternState,
  type Principal,
  TITLE,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import {
  CARD,
  H2,
  NOTE,
  PENCIL,
  PRESS,
  QUIET,
  RED,
  ROW,
  voiceName,
} from "./look.ts";
import type { Mark, Stretch } from "./schemas.ts";

const ORDINALS = "sopranos,first altos,second altos,tenors,basses";

/** Five voices to choose from. The chosen one is marked in the score. */
export const Voices = pattern((
  s: PatternState<{
    voice: number;
    name: string;
    sing: Verb<{ voice: number; name: string }>;
  }>,
) => ({
  [UI]: (
    <div style={ROW}>
      {[1, 2, 3, 4, 5].map((v) => (
        <button
          type="button"
          aria-pressed={s.voice === v}
          onClick={() => s.sing({ voice: v, name: s.name })}
          style={`min-height:44px;padding:8px 14px;border:1.5px solid #a08a3c;border-radius:4px;font-family:inherit;font-size:16.5px;cursor:pointer;color:#2b2723;font-weight:${
            s.voice === v ? "700" : "400"
          };background:${s.voice === v ? "#ffe58f" : "#fffdf7"}`}
        >
          {ORDINALS.split(",").at(v - 1) ?? ""}
        </button>
      ))}
    </div>
  ),
}));

/** The same choice under the score, for somebody who has chosen already. */
export const VoicesBelow = pattern((
  s: PatternState<{
    voice: number;
    name: string;
    sing: Verb<{ voice: number; name: string }>;
  }>,
) => ({
  [UI]: <Voices voice={s.voice} name={s.name} sing={s.sing} />,
}));

/** The bar that a singer has opened, with their own mark. */
export const MyBar = pattern((
  s: PatternState<{
    bar: number;
    marks: Mark[];
    viewer: Principal;
    conductor: string;
    write: Verb<{ at: number; words: string }>;
    learned: Verb<{ mark: Mark }>;
  }>,
) => ({
  [TITLE]: `Bar ${s.bar}`,
  [UI]: (
    <div>
      {s.marks.filter((m) =>
        m.bar === s.bar && m.singer === s.viewer && !m.sample
      ).map((m) => (
        <div>
          <p style={`${PENCIL};font-size:23px;margin:12px 0 4px`}>{m.words}</p>
          {m.reply !== "" && (
            <p style={`${RED};font-size:22px;margin:10px 0 4px`}>
              {s.conductor}: {m.reply}
            </p>
          )}
          <p style={`${ROW};margin-top:12px`}>
            <button
              type="button"
              onClick={() => s.learned({ mark: m })}
              style={PRESS}
            >
              I have it now
            </button>
          </p>
        </div>
      ))}
      <p style={`${NOTE};margin:12px 0 8px`}>What is difficult here?</p>
      <div style={ROW}>
        {[
          "I cannot find my first note here.",
          "I lose the rhythm.",
          "No breath left.",
          "Too high for me.",
          "Too low for me.",
        ].map((w) => (
          <button
            type="button"
            onClick={() => s.write({ at: s.bar, words: w })}
            style={QUIET}
          >
            {w}
          </button>
        ))}
      </div>
    </div>
  ),
}));

/** Every mark that a singer has made, to find it again. */
export const MyMarks = pattern((
  s: PatternState<{
    marks: Mark[];
    viewer: Principal;
    conductor: string;
    go: Verb<{ bar: number }>;
  }>,
) => ({
  [UI]: (
    <div>
      {s.marks.filter((m) => m.singer === s.viewer && !m.sample).map((m) => (
        <div style="border-top:1px solid #cfc4ad;padding:10px 0">
          <p style={ROW}>
            <button
              type="button"
              onClick={() => s.go({ bar: m.bar })}
              style={QUIET}
            >
              Bar {m.bar}
            </button>
            <span style={`${PENCIL};font-size:20px`}>{m.words}</span>
          </p>
          {m.reply !== "" && (
            <p style={`${RED};font-size:20px;margin:8px 0 0`}>
              {s.conductor}: {m.reply}
            </p>
          )}
        </div>
      ))}
    </div>
  ),
}));

/** Who has trouble in one bar, and an answer for each of them. */
export const Trouble = pattern((
  s: PatternState<{
    bar: number;
    marks: Mark[];
    answer: string;
    reply: Verb<{ mark: Mark; words: string }>;
  }>,
) => ({
  [UI]: (
    <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(260px, 1fr));gap:0 24px;align-items:start">
      {s.marks.filter((m) => m.bar === s.bar).toSorted((a, b) =>
        (a.sample ? 1 : 0) - (b.sample ? 1 : 0)
      ).map((m) => (
        <div style="border-top:1px solid #cfc4ad;padding:10px 0">
          <p style="margin:0">
            <strong>{m.name}</strong>
            {`, ${voiceName(m.voice)}${m.sample ? " (invented)" : ""}`}
          </p>
          <p style={`${PENCIL};font-size:21px;margin:4px 0`}>{m.words}</p>
          {m.reply !== "" && (
            <p style={`${RED};font-size:20px;margin:4px 0`}>{m.reply}</p>
          )}
          {s.answer !== "" && s.answer !== m.reply && (
            <p style={`${ROW};margin-top:8px`}>
              <button
                type="button"
                onClick={() =>
                  s.reply({ mark: m, words: s.answer })}
                style={QUIET}
              >
                Send this to {m.name} alone
              </button>
            </p>
          )}
        </div>
      ))}
    </div>
  ),
}));

/** What a press on a bar does, for the conductor. */
export const Tools = pattern((
  s: PatternState<{
    mode: number;
    start: number;
    conduct: Verb<{ mode: number }>;
  }>,
) => ({
  [UI]: (
    <div style={`${ROW};margin-bottom:10px`}>
      <span>A press on a bar</span>
      <button
        type="button"
        aria-pressed={s.mode === 0}
        data-pending-group="mode"
        data-pending-pressed="true"
        data-pending-rest="false"
        data-pending-text="Press a bar to open it."
        onClick={() => s.conduct({ mode: 0 })}
        style={`${s.mode === 0 ? PRESS : QUIET}`}
      >
        opens it
      </button>
      <button
        type="button"
        aria-pressed={s.mode === 1}
        data-pending-group="mode"
        data-pending-pressed="true"
        data-pending-rest="false"
        data-pending-text="Press the first bar."
        onClick={() => s.conduct({ mode: 1 })}
        style={`${s.mode === 1 ? PRESS : QUIET}`}
      >
        plans it
      </button>
      <button
        type="button"
        aria-pressed={s.mode === 2}
        data-pending-group="mode"
        data-pending-pressed="true"
        data-pending-rest="false"
        data-pending-text="Press a bar to show it to everybody."
        onClick={() => s.conduct({ mode: 2 })}
        style={`${s.mode === 2 ? PRESS : QUIET}`}
      >
        shows it to everybody
      </button>
      <span data-pending-output="mode">
        {s.mode === 0
          ? "Press a bar to open it."
          : s.mode === 2
          ? "Press a bar to show it to everybody."
          : s.start === 0
          ? "Press the first bar."
          : `From bar ${s.start}. Press the last bar.`}
      </span>
    </div>
  ),
}));

/** The plan and the day of the next rehearsal, for the conductor. */
export const Rehearsal = pattern((
  s: PatternState<{
    words: string;
    plan: Stretch[];
    samples: boolean;
    unplan: Verb<{ stretch: Stretch }>;
    meet: Verb<{ days: number }>;
    dismiss: Verb<{ all: boolean }>;
  }>,
) => ({
  [UI]: (
    <section style={CARD}>
      <h2 style={H2}>The next rehearsal</h2>
      <p style="margin:6px 0 10px">
        {s.words}
      </p>
      <div style={ROW}>
        {s.plan.map((p) => (
          <button
            type="button"
            onClick={() => s.unplan({ stretch: p })}
            style={QUIET}
          >
            Take out{" "}
            {p.from === p.to ? `bar ${p.from}` : `bars ${p.from} to ${p.to}`}
          </button>
        ))}
      </div>
      <p style={`${ROW};margin-top:12px`}>
        <button
          type="button"
          onClick={() => s.meet({ days: 0 })}
          style={QUIET}
        >
          It is today
        </button>
        <button
          type="button"
          onClick={() => s.meet({ days: 1 })}
          style={QUIET}
        >
          Tomorrow
        </button>
        <button
          type="button"
          onClick={() => s.meet({ days: 7 })}
          style={QUIET}
        >
          In a week
        </button>
      </p>
      {s.samples && (
        <p style={`${ROW};margin-top:12px`}>
          <button
            type="button"
            onClick={() => s.dismiss({ all: true })}
            style={QUIET}
          >
            Send the invented singers away
          </button>
        </p>
      )}
    </section>
  ),
}));
