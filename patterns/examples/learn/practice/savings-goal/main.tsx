/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Saves for one thing, and shows on which day the money will be enough if it
 * goes on like this. A new page shows an example, until somebody puts in the
 * first money.
 *
 * Practice for level 3. Uses what 11, 12, 13 and 15 show. `savings.ts` has the
 * forecast and draws it, `dates.ts` writes days in words, and `styles.ts` has the
 * look of the controls.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  across,
  balanceLine,
  dottedLine,
  exampleSteps,
  explain,
  forecast,
  headline,
  money,
  plain,
  readCents,
  sum,
  up,
} from "./savings.ts";
import { dateOf, dayNumber, shortDate } from "./dates.ts";
import { centsStyle, FIELD, LABEL, MUTED, PUT_IN, TAKE_OUT } from "./styles.ts";

interface Payment {
  /** Counted from January 1, 1970, as `utcDay` counts. */
  day: number;

  /** Whole cents. Money that was taken out is below zero. */
  cents: number;
  note: string;
}

interface State {
  thing: Default<string, "A touring bicycle">;
  goal: Default<number, 120000>;
  payments: Default<Payment[], []>;

  /** The payment that was removed last, for `undo`. */
  last?: Removed;

  // What this tab has typed into the form. Without a change, `day` is absent.
  amount: PerSession<Default<string, "">>;
  note: PerSession<Default<string, "">>;
  day: PerSession<string | undefined>;

  /** How many of the newest payments this tab has turned past. */
  passed: PerSession<Default<number, 0>>;
}

/**
 * How many payments the list shows at once. A page that showed 70 of them would
 * be more work than a page may do, and nobody could open it any more.
 */
const AT_ONCE = 12;

type Removed = { day: number; cents: number; note: string };

const typeAmount = handler<{ value: string }, State>((e, s) => {
  s.amount = e.value;
});

const typeNote = handler<{ value: string }, State>((e, s) => {
  s.note = e.value;
});

/**
 * While somebody types the day 05, the field is empty after the 0. Storing that
 * would empty the month and the year on the page too.
 */
const chooseDay = handler<{ value: string }, State>((e, s) => {
  if (e.value !== "") s.day = e.value;
});

const pay = handler<{ out: boolean; day: string }, State>(
  (e, s, { utcDay }) => {
    const cents = readCents(s.amount);
    if (cents === undefined) {
      throw new Error("Write an amount such as 40 or 12.50.");
    }
    // What the page shows can lack the last key that somebody pressed.
    const date = Temporal.PlainDate.from(s.day ?? e.day);
    // `utcDay` is the day in UTC. In Sydney the next day has already begun for
    // half of that day, so the handler takes that day as well.
    if (dayNumber(date) > utcDay + 1) {
      throw new Error("This day is still to come.");
    }
    // A date field takes "27" as the year 27.
    if (date.year < 1900) {
      throw new Error("Write all four digits of the year.");
    }
    if (e.out && sum(s.payments) < cents) {
      throw new Error("There is less money than that.");
    }
    s.payments.push({
      day: dayNumber(date),
      cents: e.out ? -cents : cents,
      note: s.note.trim(),
    });
    s.passed = 0;
    // After "Put in", `clearForm` does this.
    if (e.out) {
      s.amount = "";
      s.note = "";
      s.day = undefined;
    }
  },
);

/**
 * Empties the form after a press on "Put in". `pay` runs on the server, so its
 * answer would come so late that it meets what the person types next. This
 * handler only changes what belongs to the tab, and runs in the browser at once.
 */
const clearForm = handler<{ latest: string }, State>(({ latest }, s) => {
  // `pay` refuses these, and then the fields stay as they are.
  if (readCents(s.amount) === undefined) return;
  if (s.day !== undefined && (s.day < "1900" || s.day > latest)) return;
  s.amount = "";
  s.note = "";
  s.day = undefined;
});

const remove = handler<{ payment: Payment }, State>(({ payment }, s) => {
  // Somebody else may have removed it a moment ago.
  if (!s.payments.includes(payment)) return;
  if (sum(s.payments) < payment.cents) {
    throw new Error("Some of this money was taken out. Remove that first.");
  }
  s.last = { day: payment.day, cents: payment.cents, note: payment.note };
  s.payments.remove(payment);
});

const undo = handler<void, State>((_, s) => {
  const last = s.last;
  if (last === undefined) return;
  if (sum(s.payments) + last.cents < 0) {
    throw new Error("There is less money than that.");
  }
  s.payments.push({ day: last.day, cents: last.cents, note: last.note });
  s.last = undefined;
});

const turn = handler<{ by: number }, State>(({ by }, s) => {
  const to = s.passed + by;
  // A quick second press on "Older" must not leave the list empty.
  if (by > 0 && to >= s.payments.length) return;
  s.passed = Math.max(0, to);
});

const rename = handler<{ value: string }, State>(({ value }, s) => {
  if (value.trim() === "") throw new Error("Write what you save for.");
  s.thing = value.trim();
});

const setGoal = handler<{ value: string }, State>(({ value }, s) => {
  const cents = readCents(value);
  if (cents === undefined) {
    throw new Error("Write an amount such as 1200 or 89.90.");
  }
  s.goal = cents;
});

export default pattern((s: PatternState<State>, { utcDay }) => {
  const isExample = s.payments.length === 0;
  const sorted = s.payments.toSorted((a, b) => a.day - b.day);
  const steps = isExample
    ? exampleSteps(utcDay)
    : sorted.map(({ day, cents }) => ({ day, cents }));
  const listed = sorted.toReversed().slice(s.passed).slice(0, AT_ONCE);
  // The day changes at midnight in UTC, so an evening in America already counts
  // as the next day. A payment from Sydney can be one day ahead.
  const today = Math.max(utcDay, steps.at(-1)?.day ?? utcDay);
  const balance = sum(steps);
  const result = forecast(steps, s.goal, today);
  const from = steps[0]?.day ?? today;
  const goalDay = result.kind === "expected"
    ? result.day
    : result.kind === "reached"
    ? result.day
    : undefined;
  const frame = {
    from,
    to: Math.max(goalDay ?? 0, today, from + 30),
    top: Math.max(s.goal, balance),
  };
  const line = balanceLine(steps, today, frame);
  const payment = pay(s);
  const removePayment = remove(s);
  const turnBy = turn(s);
  const day = s.day ?? dateOf(utcDay).toString();
  return {
    isExample,
    balance: money(balance),
    forecast: headline(result),
    pace: explain(result),
    payments: sorted,
    turn: turnBy,
    [TITLE]: `Savings: ${s.thing}`,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#0f6e84", dark: "#7fd0e3" } }}>
        <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:2rem;box-sizing:border-box;width:100%;max-width:44rem;margin:0 auto;padding:1.5rem 0.25rem 3rem;overflow-wrap:anywhere">
          <header>
            <h1 style="margin:0;font-size:1rem;font-weight:500">{s.thing}</h1>
            <p
              role="status"
              style="margin:0.25rem 0;font-size:2.25rem;line-height:1.15;font-weight:700"
            >
              {headline(result)}
            </p>
            <p style="margin:0">{explain(result)}</p>
            {isExample && (
              <p style={`margin:1rem 0 0;${MUTED}`}>
                This is an example: an old bicycle was sold for €250, €120 came
                in each month, Grandma gave €90, and a broken phone took €60.
                Your first payment replaces it.
              </p>
            )}
          </header>

          <section
            aria-label="Progress"
            style="display:grid;grid-template-columns:minmax(0, 1fr);gap:0.25rem;color:var(--cf-theme-color-primary)"
          >
            <div style="display:flex;justify-content:space-between;align-items:baseline;gap:1rem">
              <strong style="font-size:1.25rem">
                {money(balance)}
              </strong>
              <span style="text-align:right">of {money(s.goal)}</span>
            </div>
            <svg
              viewBox="0 0 480 240"
              role="img"
              aria-label={`${money(balance)} of ${money(s.goal)}. ${
                headline(result)
              }`}
            >
              <g fill="none" stroke="currentColor">
                <path
                  d={`${line}V236H8Z`}
                  fill="currentColor"
                  fill-opacity="0.15"
                  stroke="none"
                />
                <path d={line} stroke-width="3" />
                <line
                  x1="0"
                  x2="480"
                  y1={up(s.goal, frame)}
                  y2={up(s.goal, frame)}
                  stroke-opacity="0.35"
                />
                <line x1="0" x2="480" y1="236" y2="236" stroke-opacity="0.35" />
                {result.kind === "expected" && (
                  <path
                    d={dottedLine(today, balance, result.day, s.goal, frame)}
                    stroke-width="4"
                    stroke-linecap="round"
                  />
                )}
                {goalDay !== undefined && (
                  <path
                    d={`M${across(goalDay, frame)} ${
                      up(s.goal, frame)
                    }v-36l20 8l-20 8`}
                    fill="#e0672f"
                    stroke="#e0672f"
                    stroke-width="3"
                    stroke-linejoin="round"
                  />
                )}
                <circle
                  cx={across(today, frame)}
                  cy={up(balance, frame)}
                  r="6"
                  fill="currentColor"
                />
              </g>
            </svg>
            <div
              style={`display:flex;justify-content:space-between;gap:1rem;${MUTED}`}
            >
              <span>{shortDate(from)}</span>
              <span>The dot is today.</span>
              <span>{shortDate(frame.to)}</span>
            </div>
          </section>

          <form
            role="form"
            aria-label="Put money in"
            onSubmit={() =>
              clearForm(s)({ latest: dateOf(utcDay + 1).toString() })}
            style="display:grid;grid-template-columns:repeat(auto-fit, minmax(9rem, 1fr));align-items:end;gap:0.75rem"
          >
            <label style={LABEL}>
              Amount in euros
              <input
                aria-label="Amount in euros"
                placeholder="40"
                value={s.amount}
                onInput={typeAmount(s)}
                style={FIELD}
              />
            </label>
            <label style={LABEL}>
              What from or what for
              <input
                aria-label="What from or what for"
                placeholder="May be empty"
                value={s.note}
                onInput={typeNote(s)}
                style={FIELD}
              />
            </label>
            <label style={LABEL}>
              Day
              <input
                type="date"
                aria-label="Day"
                value={day}
                onInput={chooseDay(s)}
                style={FIELD}
              />
            </label>
            <div style="display:flex;gap:0.5rem;min-width:0">
              <button
                type="submit"
                style={PUT_IN}
                onClick={() =>
                  payment({ out: false, day })}
              >
                Put in
              </button>
              <button
                type="button"
                style={TAKE_OUT}
                onClick={() => payment({ out: true, day })}
              >
                Take out
              </button>
            </div>
          </form>

          <section aria-label="Payments" style="display:grid">
            {listed.map((row) => (
              <div style="display:flex;align-items:center;gap:0.75rem;padding:0.5rem 0;border-top:1px solid var(--cf-theme-color-border)">
                <span style={`flex:0 0 5.5rem;${MUTED}`}>
                  {shortDate(row.day)}
                </span>
                <span style="flex:1;min-width:0">
                  {row.note === ""
                    ? row.cents < 0 ? "Taken out" : "Put in"
                    : row.note}
                </span>
                <span style={centsStyle(row.cents)}>{money(row.cents)}</span>
                <cf-button
                  color="neutral"
                  variant="ghost"
                  size="lg"
                  aria-label={`Remove ${money(row.cents)} of ${
                    shortDate(row.day)
                  }`}
                  onClick={() => removePayment({ payment: row })}
                >
                  ×
                </cf-button>
              </div>
            ))}
            {(s.passed > 0 || sorted.length > AT_ONCE) && (
              <div style="display:flex;align-items:center;gap:0.5rem;padding:0.5rem 0;border-top:1px solid var(--cf-theme-color-border)">
                <span style={`flex:1;${MUTED}`}>
                  {sorted.length} payments
                </span>
                {s.passed > 0 && (
                  <cf-button
                    variant="outline"
                    onClick={() => turnBy({ by: -AT_ONCE })}
                  >
                    Newer
                  </cf-button>
                )}
                {s.passed + AT_ONCE < sorted.length && (
                  <cf-button
                    variant="outline"
                    onClick={() => turnBy({ by: AT_ONCE })}
                  >
                    Older
                  </cf-button>
                )}
              </div>
            )}
            {s.last !== undefined && (
              <div
                role="status"
                style="display:flex;align-items:center;gap:1rem"
              >
                {
                  /* On the left. On the right, a second quick press would hit
                    the "×" of the payment that comes back. */
                }
                <cf-button color="accent" variant="outline" onClick={undo(s)}>
                  Undo
                </cf-button>
                <span style="flex:1">{money(s.last.cents)} is removed.</span>
              </div>
            )}
          </section>

          <section
            aria-label="Goal"
            style="display:grid;grid-template-columns:repeat(auto-fit, minmax(9rem, 1fr));gap:0.75rem"
          >
            <label style={LABEL}>
              What you save for
              <input
                aria-label="What you save for"
                value={s.thing}
                onChange={rename(s)}
                style={FIELD}
              />
            </label>
            <label style={LABEL}>
              What it costs, in euros
              <input
                aria-label="What it costs, in euros"
                value={plain(s.goal)}
                onChange={setGoal(s)}
                style={FIELD}
              />
            </label>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
