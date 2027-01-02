/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Counts the days until something that the family looks forward to. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  title: Default<string, "A day to look forward to">;
  date: Temporal.PlainDate;
}

/** Days from `utcDay`, which counts from 1970, until `date`. */
function daysUntil(date: Temporal.PlainDate, utcDay: number): number {
  const today = new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay });
  return today.until(date).days;
}

const later = handler<{ days: number }, State>(({ days }, s) => {
  s.date = s.date.add({ days });
});

export const Countdown = pattern(
  (s: PatternState<State>, { utcDay }) => {
    const days = daysUntil(s.date, utcDay);
    return {
      title: s.title,
      days,
      later: later(s),
      [TITLE]: s.title,
      [UI]: (
        <section style="display:grid;justify-items:center;gap:0.25rem;padding:1rem 0;text-align:center">
          <p style="margin:0;font-size:4rem;line-height:1;font-weight:700;color:var(--cf-theme-color-primary)">
            {days > 0 ? days : "🎉"}
          </p>
          <p style="margin:0">
            {days > 1
              ? "more sleeps"
              : days === 1
              ? "more sleep"
              : "It is here"}
          </p>
          <p style="margin:0;color:var(--cf-theme-color-text-muted)">
            {s.date.toString()}
          </p>
          <div style="display:flex;gap:0.25rem">
            <cf-button
              size="sm"
              variant="ghost"
              onClick={() => later(s)({ days: -1 })}
            >
              A day sooner
            </cf-button>
            <cf-button
              size="sm"
              variant="ghost"
              onClick={() => later(s)({ days: 1 })}
            >
              A day later
            </cf-button>
          </div>
        </section>
      ),
    };
  },
);
