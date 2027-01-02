/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Remembers what was lent to whom, and for how many days it has been away. The
 * page looks like the cards on which a library stamps its loans.
 *
 * Practice for level 2. Uses what 04, 06, 08 and 09 show. `loans.ts` has the
 * starting rows and the look of a card.
 */

import {
  decode,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  cardStyle,
  dateText,
  dayStyle,
  gapStyle,
  lastLineStyle,
  lineStyle,
  type Loan,
  mutedStyle,
  partStyle,
  stampStyle,
  stampText,
  type StartingLoans,
  submitStyle,
  wrapStyle,
} from "./loans.ts";

interface State {
  loans: Default<Loan[], StartingLoans>;

  // What this tab has typed into the sentence at the top.
  what: PerSession<Default<string, "">>;
  to: PerSession<Default<string, "">>;

  /**
   * The card with an open date field, and the day from when it was opened. The
   * field goes on showing that day. One that comes back while somebody types
   * would make it begin the year again.
   */
  changing: PerSession<Loan | undefined>;
  shownDay: PerSession<Default<string, "">>;
}

/** The date of a day that is counted from January 1, 1970. */
function dateOf(day: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: day });
}

/**
 * The days that a thing has been away. Where the day begins before it does in
 * UTC, a person can choose a day that is still to come here. It counts as today.
 */
function daysAway(loan: Loan, today: Temporal.PlainDate): number {
  return Math.max(0, Temporal.PlainDate.from(loan.since).until(today).days);
}

const typeWhat = handler<{ value: string }, State>((e, s) => {
  s.what = e.value;
});

const typeTo = handler<{ value: string }, State>((e, s) => {
  s.to = e.value;
});

/**
 * The button sends no values. What the page shows can lack the last letter if
 * somebody presses right after typing it, and the fields in `s` have it.
 *
 * `utcDay` is the day in UTC. In the evening in America, it is the next day
 * already. The card shows the day, and the field on it changes it.
 */
const lend = handler<void, State>((_, s, ctx) => {
  const what = s.what.trim();
  const to = s.to.trim();
  // The second of two quick presses finds the sentence empty.
  if (what === "" && to === "") return;
  if (what === "") throw new Error("Write what you lent.");
  if (to === "") throw new Error("Write who has it now.");
  const since = dateOf(ctx.utcDay).toString();
  s.loans.push({ what, to, since, back: false });
});

/** Empties the sentence after `lend`, or keeps it if `lend` refuses it. */
const clearSentence = handler<void, State>((_, s) => {
  if (s.what.trim() === "" || s.to.trim() === "") return;
  s.what = "";
  s.to = "";
});

const change = handler<{ loan: Loan }, State>(({ loan }, s) => {
  s.changing = loan;
  s.shownDay = loan.since;
});

/** While a person types the year 2026, the field sends the years 2, 20 and 202. */
const setSince = handler<{ loan: Loan; date: string }, State>(
  ({ loan, date }, _, { utcDay }) => {
    // It sends "" while the day does not exist yet.
    if (date === "") return;
    const day = decode<Temporal.PlainDate>(date);
    if (day.status !== "fulfilled") throw new Error("Enter a date.");
    if (day.value.year < 1000) return;
    if (Temporal.PlainDate.compare(day.value, dateOf(utcDay + 1)) > 0) {
      throw new Error("This day is still to come.");
    }
    loan.since = day.value.toString();
  },
);

const setBack = handler<{ loan: Loan; back: boolean }, State>((e) => {
  e.loan.back = e.back;
});

const throwAway = handler<void, State>((_, s) => {
  for (const loan of s.loans.filter((loan) => loan.back)) s.loans.remove(loan);
});

export default pattern((s: PatternState<State>, { utcDay }) => {
  const today = dateOf(utcDay);
  const away = s.loans.filter((loan) => !loan.back);
  const home = s.loans.filter((loan) => loan.back);
  // Dates in this form have the same order as their texts.
  const longest = away.toSorted((a, b) =>
    a.since < b.since ? -1 : a.since > b.since ? 1 : 0
  )[0];
  return {
    away: away.map((loan) => ({
      what: loan.what,
      to: loan.to,
      days: daysAway(loan, today),
    })),
    home: home.map((loan) =>
      loan.what
    ),
    longest: longest?.what,
    loans: s.loans,
    setSince: setSince(s),
    [TITLE]: "Lent things",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#4b3fa3", dark: "#b9b0ff" } }}>
        <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1.5rem;box-sizing:border-box;width:100%;max-width:54rem;margin:0 auto;padding:1.5rem 1rem">
          <header>
            <h1 style="margin:0;font-size:1.5rem">
              {away.length === 0
                ? "Everything is at home"
                : away.length === 1
                ? "1 thing is away"
                : `${away.length} things are away`}
            </h1>
            {longest !== undefined && (
              <p
                role="status"
                style={`margin:0.25rem 0 0;${wrapStyle};${mutedStyle}`}
              >
                Longest away: {longest.what}, with {longest.to}
              </p>
            )}
          </header>
          <form
            role="form"
            aria-label="Lend something"
            onSubmit={clearSentence(s)}
            style="display:flex;flex-wrap:wrap;align-items:baseline;gap:0.5rem 0.75rem;font-size:1.125rem"
          >
            <div style={partStyle}>
              <span>I lent</span>
              <input
                aria-label="What you lent"
                placeholder="the long ladder"
                style={gapStyle}
                value={s.what}
                onInput={typeWhat(s)}
              />
            </div>
            <div style={partStyle}>
              <span>to</span>
              <input
                aria-label="Who has it"
                placeholder="Tom"
                style={gapStyle}
                value={s.to}
                onInput={typeTo(s)}
              />
            </div>
            <button
              type="submit"
              style={submitStyle}
              onClick={lend(s)}
            >
              Make a card
            </button>
          </form>
          <section
            aria-label="Cards"
            style="display:grid;grid-template-columns:repeat(auto-fill, minmax(15rem, 1fr));gap:1rem"
          >
            {s.loans.map((loan) => (
              <div style={cardStyle(loan.back)}>
                <strong style={`flex:1;font-size:1.125rem;${wrapStyle}`}>
                  {loan.what}
                </strong>
                <div style={lineStyle}>
                  <span style={mutedStyle}>Lent to</span>
                  <span style={wrapStyle}>{loan.to}</span>
                </div>
                <div style={lineStyle}>
                  <span style={mutedStyle}>Since</span>
                  {loan === s.changing
                    ? (
                      <input
                        aria-label={`Day when ${loan.what} left`}
                        type="date"
                        style={dayStyle}
                        value={s.shownDay}
                        onChange={(e) => setSince(s)({ loan, date: e.value })}
                      />
                    )
                    : (
                      <button
                        type="button"
                        aria-label={`${
                          dateText(loan.since)
                        }, change the day when ${loan.what} left`}
                        style={`${dayStyle};text-align:left;text-decoration:underline dotted;cursor:pointer`}
                        onClick={() => change(s)({ loan })}
                      >
                        {dateText(loan.since)}
                      </button>
                    )}
                </div>
                {/* On two sides, so a double click never presses both. */}
                {loan.back
                  ? (
                    <div style={lastLineStyle}>
                      <span style={stampStyle(0)}>Back</span>
                      <cf-button
                        variant="ghost"
                        aria-label={`${loan.what} is still away`}
                        onClick={() => setBack(s)({ loan, back: false })}
                      >
                        Still away
                      </cf-button>
                    </div>
                  )
                  : (
                    <div style={lastLineStyle}>
                      <cf-button
                        variant="outline"
                        aria-label={`${loan.what} is back`}
                        onClick={() => setBack(s)({ loan, back: true })}
                      >
                        It is back
                      </cf-button>
                      <span style={stampStyle(daysAway(loan, today))}>
                        {stampText(daysAway(loan, today))}
                      </span>
                    </div>
                  )}
              </div>
            ))}
          </section>
          {home.length > 0 && (
            <div>
              <cf-button variant="ghost" color="neutral" onClick={throwAway(s)}>
                Throw away the cards of what is back
              </cf-button>
            </div>
          )}
        </div>
      </cf-theme>
    ),
  };
});
