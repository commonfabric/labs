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
  gapStyle,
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
 * `utcDay` is the day in UTC. In the evening in America, it is the next day
 * already. The card shows the day, and the field on it changes it.
 */
const lend = handler<void, State>((_, s, { utcDay }) => {
  const what = s.what.trim();
  const to = s.to.trim();
  // The second of two quick presses finds the sentence empty.
  if (what === "" && to === "") return;
  if (what === "") throw new Error("Write what you lent.");
  if (to === "") throw new Error("Write who has it now.");
  s.loans.push({ what, to, since: dateOf(utcDay).toString(), back: false });
  s.what = "";
  s.to = "";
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

const forget = handler<{ loan: Loan }, State>(({ loan }, s) => {
  s.loans.remove(loan);
});

export default pattern((s: PatternState<State>, { utcDay }) => {
  const today = dateOf(utcDay);
  const away = s.loans.filter((loan) => !loan.back);
  const home = s.loans.filter((loan) => loan.back);
  // Dates in this form have the same order as their texts.
  const longest = away.toSorted((a, b) => a.since < b.since ? -1 : 1)[0];
  return {
    away: away.map((loan) => ({
      what: loan.what,
      to: loan.to,
      days: daysAway(loan, today),
    })),
    home: home.map((loan) => loan.what),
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
          {/* With two fields, Enter needs a submit button. A cf-button is none. */}
          <form
            role="form"
            aria-label="Lend something"
            onSubmit={lend(s)}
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
            <button type="submit" style={submitStyle}>Make a card</button>
          </form>
          <section
            aria-label="Away"
            style="display:grid;grid-template-columns:repeat(auto-fill, minmax(15rem, 1fr));gap:1rem"
          >
            {away.map((loan) => (
              <div style={cardStyle}>
                <strong style={`flex:1;font-size:1.125rem;${wrapStyle}`}>
                  {loan.what}
                </strong>
                <div style={lineStyle}>
                  <span style={mutedStyle}>Lent to</span>
                  <span style={wrapStyle}>{loan.to}</span>
                </div>
                <label style={lineStyle}>
                  <span style={mutedStyle}>Since</span>
                  <input
                    aria-label={`Day when ${loan.what} left`}
                    type="date"
                    style="min-width:0;padding:0;border:0;background:transparent;color:inherit;font-size:1rem"
                    value={loan.since}
                    onChange={(e) => setSince(s)({ loan, date: e.value })}
                  />
                </label>
                <div style="display:flex;align-items:center;justify-content:space-between;gap:0.5rem">
                  <cf-button
                    variant="outline"
                    aria-label={`${loan.what} is back`}
                    onClick={() =>
                      setBack(s)({ loan, back: true })}
                  >
                    It is back
                  </cf-button>
                  <span style={stampStyle(daysAway(loan, today))}>
                    {stampText(daysAway(loan, today))}
                  </span>
                </div>
              </div>
            ))}
          </section>
          {home.length > 0 && (
            <section aria-label="Back home">
              <h2 style="margin:0 0 0.25rem;font-size:1rem">Back home</h2>
              {home.map((loan) => (
                <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0 0.5rem;border-top:1px solid var(--cf-theme-color-border)">
                  <span style={`flex:1 1 12rem;${wrapStyle}`}>
                    {loan.what} <span style={mutedStyle}>from {loan.to}</span>
                  </span>
                  <div style="display:flex;margin-left:auto">
                    <cf-button
                      variant="ghost"
                      aria-label={`${loan.what} is still away`}
                      onClick={() => setBack(s)({ loan, back: false })}
                    >
                      Still away
                    </cf-button>
                    <cf-button
                      variant="ghost"
                      color="neutral"
                      aria-label={`Throw the card of ${loan.what} away`}
                      onClick={() => forget(s)({ loan })}
                    >
                      Throw away the card
                    </cf-button>
                  </div>
                </div>
              ))}
            </section>
          )}
        </div>
      </cf-theme>
    ),
  };
});
