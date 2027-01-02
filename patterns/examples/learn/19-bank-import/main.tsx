/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Reads a pasted bank statement and shows where the money went.
 *
 * New here: reading CSV and JSON that somebody else wrote, saying which lines
 * could not be read and why, and a preview that the person checks before the
 * payments are saved.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import { type November, sampleStatement } from "./sample.ts";
import { type Category, guessCategory, readStatement } from "./statement.ts";

/** A saved payment. */
interface Payment {
  day: string;
  payee: string;
  spent: number;
  category: Category;
}

/** A payment in the preview. */
interface Found {
  day: string;
  payee: string;
  spent: number;
  category: Category;
}

/** A line of the statement that could not be read. */
interface Problem {
  place: string;
  reason: string;
}

interface State {
  payments: Default<Payment[], November>;

  /** The month on the page as YYYY-MM. Empty means the latest one. */
  month: PerSession<Default<string, "">>;

  /** Whether the invented payments are still there. */
  example: Default<boolean, true>;

  // The import that is under way. With `PerUser` each person has their own, and
  // finds it again after closing the page.
  text: PerUser<Default<string, "">>;
  found: PerUser<Default<Found[], []>>;
  problems: PerUser<Default<Problem[], []>>;

  /** How many payments of the text are saved already. */
  known: PerUser<Default<number, 0>>;

  /** How many payments were saved when the text was read. */
  compared: PerUser<Default<number, 0>>;
}

const write = handler<{ value: string }, State>(({ value }, s) => {
  s.text = value;
});

/** Reads the text and stores the result as the preview. */
const read = handler<{ sample: boolean }, State>(({ sample }, s) => {
  if (sample) s.text = sampleStatement();
  for (const payment of s.found) s.found.remove(payment);
  for (const problem of s.problems) s.problems.remove(problem);

  const { bookings, mistakes } = readStatement(s.text);
  for (const { place, reason } of mistakes) s.problems.push({ place, reason });

  let known = 0;
  const copies = new Map<string, number>();
  for (const booking of bookings) {
    const { day, payee, spent } = booking;
    // Two coffees on one day are two payments. So count how often a payment is
    // in the text and how often it is saved.
    const key = `${day} ${spent} ${payee}`;
    const copy = (copies.get(key) ?? 0) + 1;
    copies.set(key, copy);
    // A filter that only compares fields with `===` uses an index. It stays
    // fast when years of payments are saved.
    const saved = s.payments.filter((one) =>
      one.day === day && one.payee === payee && one.spent === spent
    );
    if (copy <= saved.length) {
      known++;
      continue;
    }
    const before = s.payments.find((one) => one.payee === payee);
    const category = before?.category ?? guessCategory(booking);
    s.found.push({ day, payee, spent, category });
  }
  s.known = known;
  s.compared = s.payments.length;
});

const clear = handler<void, State>((_, s) => {
  for (const payment of s.found) s.found.remove(payment);
  for (const problem of s.problems) s.problems.remove(problem);
  s.text = "";
  s.known = 0;
});

const save = handler<void, State>((_, s) => {
  if (s.found.length === 0) throw new Error("There is nothing to save.");
  // The preview compared the text with the payments of that moment.
  if (s.payments.length !== s.compared) {
    throw new Error("The payments have changed. Read the statement again.");
  }
  for (const { day, payee, spent, category } of s.found) {
    s.payments.push({ day, payee, spent, category });
  }
  for (const payment of s.found) s.found.remove(payment);
  for (const problem of s.problems) s.problems.remove(problem);
  s.text = "";
  s.known = 0;
  s.month = "";
});

/** A payee has one category, which later statements use too. */
const sort = handler<{ payee: string; category: string }, State>(
  ({ payee, category }, s) => {
    const choice = categories().find((one) => one === category);
    if (choice === undefined) throw new Error("Choose one of the categories.");
    for (const payment of s.payments.filter((p) => p.payee === payee)) {
      payment.category = choice;
    }
  },
);

const showMonth = handler<{ month: string }, State>(({ month }, s) => {
  s.month = month;
});

const removeAll = handler<void, State>((_, s) => {
  for (const payment of s.payments) s.payments.remove(payment);
  s.example = false;
  s.month = "";
});

/** How a payment is laid out, in the preview and in the list. */
const ROW =
  "display:grid;grid-template-columns:3.5rem 1fr auto;gap:0.125rem 0.75rem;padding:0.5rem 0;border-bottom:1px solid var(--cf-theme-color-border-muted)";

function categories(): Category[] {
  return [
    "Groceries",
    "Home",
    "Eating out",
    "Transport",
    "Health",
    "Fun",
    "Income",
    "Other",
  ];
}

/** Writes 115000 as "1,150.00" and leaves out the sign. */
function money(cents: number): string {
  const total = Math.abs(cents);
  let whole = String(Math.floor(total / 100));
  let groups = "";
  while (whole.length > 3) {
    groups = `,${whole.slice(-3)}${groups}`;
    whole = whole.slice(0, -3);
  }
  return `${whole}${groups}.${String(total % 100).padStart(2, "0")}`;
}

/** Money that came in gets a plus. */
function signed(spent: number): string {
  return spent < 0 ? `+${money(spent)}` : money(spent);
}

/** Writes "2026-12" as "December 2026". */
function monthName(month: string): string {
  const names =
    "January February March April May June July August September October November December"
      .split(" ");
  return `${names[Number(month.slice(5, 7)) - 1] ?? ""} ${month.slice(0, 4)}`;
}

/** Writes "2026-12-05" as "Dec 5". */
function shortDay(day: string): string {
  return `${monthName(day).slice(0, 3)} ${Number(day.slice(8))}`;
}

function plural(count: number, one: string): string {
  return count === 1 ? `1 ${one}` : `${count} ${one}s`;
}

export default pattern((s: PatternState<State>) => {
  const latest = s.payments
    .reduce((last, { day }) => (day > last ? day : last), "")
    .slice(0, 7);
  const month = s.month === "" ? latest : s.month;
  const earlier = s.payments
    .reduce((found, { day }) => {
      const one = day.slice(0, 7);
      return one < month && one > found ? one : found;
    }, "");
  const later = s.payments
    .reduce((found, { day }) => {
      const one = day.slice(0, 7);
      return one > month && (found === "" || one < found) ? one : found;
    }, "");

  const payments = s.payments
    .filter((payment) => payment.day.startsWith(month))
    .toSorted((a, b) => (a.day < b.day ? 1 : a.day > b.day ? -1 : 0));
  const costs = payments.filter((payment) => payment.spent > 0);
  const spent = costs.reduce((sum, payment) => sum + payment.spent, 0);
  const received = payments
    .filter((payment) => payment.spent < 0)
    .reduce((sum, payment) => sum - payment.spent, 0);

  // A list on a page is made from stored rows. So the first payment of each
  // category stands for the category.
  const parts = costs
    .filter((payment) =>
      costs.find((one) => one.category === payment.category) === payment
    )
    .map((payment) => ({
      name: payment.category,
      spent: costs
        .filter((one) => one.category === payment.category)
        .reduce((sum, one) => sum + one.spent, 0),
    }))
    .toSorted((a, b) => b.spent - a.spent);
  const largest = parts.reduce((most, part) => Math.max(most, part.spent), 1);

  const hasPreview = s.found.length + s.problems.length + s.known > 0;

  return {
    month,
    spent,
    received,
    parts,
    payments: payments.map((p) => ({
      day: p.day,
      payee: p.payee,
      spent: p.spent,
      category: p.category,
    })),
    found: s.found.map((p) => ({
      day: p.day,
      payee: p.payee,
      spent: p.spent,
      category: p.category,
    })),
    problems: s.problems.map((p) => ({ place: p.place, reason: p.reason })),
    known: s.known,
    save: save(s),
    [TITLE]: "Where the money went",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#1d6b52", dark: "#86d3b2" } }}>
        <main style="display:grid;gap:2rem;max-width:44rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          {month !== "" && (
            <section style="display:grid;gap:1.25rem" aria-label="Month">
              <div style="display:flex;align-items:center;justify-content:space-between">
                <h1 style="margin:0;font-size:1.25rem">{monthName(month)}</h1>
                <div style="display:flex;gap:0.25rem">
                  <cf-button
                    variant="ghost"
                    aria-label="Earlier month"
                    disabled={earlier === ""}
                    onClick={() =>
                      showMonth(s)({ month: earlier })}
                  >
                    ←
                  </cf-button>
                  <cf-button
                    variant="ghost"
                    aria-label="Later month"
                    disabled={later === ""}
                    onClick={() =>
                      showMonth(s)({ month: later })}
                  >
                    →
                  </cf-button>
                </div>
              </div>
              <p style="margin:0">
                <span style="font-size:2.5rem;font-weight:650">
                  {money(spent)}
                </span>{" "}
                <span style="color:var(--cf-theme-color-text-muted)">
                  spent{received > 0 && `, ${money(received)} received`}
                </span>
              </p>
              <div style="display:grid;gap:0.625rem">
                {parts.map((part) => (
                  <div style="display:grid;grid-template-columns:6rem 1fr 5.5rem;gap:0.75rem;align-items:center">
                    <span>{part.name}</span>
                    <div
                      style={`height:1rem;width:${
                        Math.max(1, 100 * part.spent / largest)
                      }%;border-radius:0.25rem;background-color:var(--cf-theme-color-primary)`}
                    />
                    <span style="text-align:right">
                      {money(part.spent)}
                    </span>
                  </div>
                ))}
              </div>
            </section>
          )}
          <section
            style="display:grid;gap:1rem;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem"
            aria-label="Import"
          >
            <div>
              <h2 style="margin:0 0 0.25rem;font-size:1.0625rem">
                Add a statement
              </h2>
              <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                Paste the CSV or JSON text that your bank lets you download. You
                see what is in it before anything is saved.
              </p>
            </div>
            <textarea
              aria-label="Statement"
              rows={s.text === "" ? 3 : 9}
              placeholder="Date,Payee,Amount"
              value={s.text}
              onInput={write(s)}
              style="box-sizing:border-box;width:100%;padding:0.75rem;white-space:pre;overflow:auto;border:1px solid var(--cf-theme-color-border);border-radius:0.5rem;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);font-family:var(--cf-theme-mono-font-family);font-size:0.8125rem;line-height:1.5"
            />
            <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
              {s.text === ""
                ? (
                  <cf-button
                    variant="outline"
                    onClick={() => read(s)({ sample: true })}
                  >
                    Try it with a sample statement
                  </cf-button>
                )
                : (
                  <>
                    <cf-button
                      color="primary"
                      variant={hasPreview ? "outline" : "solid"}
                      onClick={() => read(s)({ sample: false })}
                    >
                      {hasPreview ? "Read it again" : "Read it"}
                    </cf-button>
                    <cf-button variant="ghost" onClick={clear(s)}>
                      Clear
                    </cf-button>
                  </>
                )}
            </div>
            {s.problems.length > 0 && (
              <div>
                <strong>
                  {plural(s.problems.length, "line")} cannot be read
                </strong>
                <ul style="margin:0.25rem 0 0;padding-left:1.25rem">
                  {s.problems.map((problem) => (
                    <li>{problem.place}: {problem.reason}</li>
                  ))}
                </ul>
              </div>
            )}
            {hasPreview && (
              <div style="display:grid;gap:0.75rem">
                <strong role="status">
                  {plural(s.found.length, "new payment")}
                  {s.known > 0 && `, and ${s.known} that you have already`}
                </strong>
                {s.found.length > 0 && (
                  <div>
                    <cf-button
                      color="primary"
                      variant="solid"
                      onClick={save(s)}
                    >
                      Save {plural(s.found.length, "payment")}
                    </cf-button>
                  </div>
                )}
                <div>
                  {s.found.map((payment) => (
                    <div style={ROW}>
                      <span style="color:var(--cf-theme-color-text-muted)">
                        {shortDay(payment.day)}
                      </span>
                      <span>{payment.payee}</span>
                      <span style="text-align:right">
                        {signed(payment.spent)}
                      </span>
                      <span style="grid-column:2;color:var(--cf-theme-color-text-muted);font-size:0.875rem">
                        {payment.category}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </section>
          {payments.length > 0 && (
            <section aria-label="Payments">
              <h2 style="margin:0 0 0.5rem;font-size:1.0625rem">Payments</h2>
              {payments.map((payment) => (
                <div style={ROW}>
                  <span style="color:var(--cf-theme-color-text-muted)">
                    {shortDay(payment.day)}
                  </span>
                  <span>{payment.payee}</span>
                  <span style="text-align:right">
                    {signed(payment.spent)}
                  </span>
                  <select
                    aria-label={`Category of ${payment.payee} on ${
                      shortDay(payment.day)
                    }`}
                    value={payment.category}
                    onChange={(e) =>
                      sort(s)({ payee: payment.payee, category: e.value })}
                    style="grid-column:2;justify-self:start;padding:0.125rem 0.375rem;border:none;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text-muted);font-size:0.875rem"
                  >
                    <option value="Groceries">Groceries</option>
                    <option value="Home">Home</option>
                    <option value="Eating out">Eating out</option>
                    <option value="Transport">Transport</option>
                    <option value="Health">Health</option>
                    <option value="Fun">Fun</option>
                    <option value="Income">Income</option>
                    <option value="Other">Other</option>
                  </select>
                </div>
              ))}
            </section>
          )}
          {s.payments.length > 0 && (
            <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem">
              {s.example && (
                <span style="color:var(--cf-theme-color-text-muted)">
                  These payments are invented.
                </span>
              )}
              <cf-button variant="ghost" onClick={removeAll(s)}>
                Remove all payments
              </cf-button>
            </div>
          )}
        </main>
      </cf-theme>
    ),
  };
});
