/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Keeps the readings of the electricity, gas and water meters of a home. The
 * page draws the drums of the meter and puts each typed digit on its drum, below
 * the digit of the last time. From the readings it works out the use per day,
 * compares it with the same weeks of last year, and estimates the next bill.
 * Until the first reading, it shows an example.
 *
 * Practice for level 4. Uses what 12, 15 and 20 show. To keep this file short,
 * three parts of the page are patterns in `face.tsx`, `chart.tsx` and `bill.tsx`,
 * as in 26. `meter.ts` has what is stored, `check.ts` checks a typed number,
 * `use.ts` calculates and draws, `actions.ts` has the handlers, and `styles.ts`
 * the look.
 *
 * A meter that starts again at zero because it has run out of digits counts as a
 * new meter here. The bill has one price for the whole time, and the day is the
 * day in UTC until somebody chooses another one. Everybody who may write in the
 * space can change and remove all readings.
 */

import {
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  change,
  choose,
  chooseDay,
  goToToday,
  open,
  remove,
  save,
  setBilled,
  setDigits,
  setFee,
  setMonths,
  setNew,
  setPrice,
  type State,
  turn,
  typeNumber,
  typeOld,
} from "./actions.ts";
import { NextBill } from "./bill.tsx";
import { Chart } from "./chart.tsx";
import { judge } from "./check.ts";
import { ago, dateOf, shortDate } from "./dates.ts";
import { Face } from "./face.tsx";
import {
  amount,
  drumsOf,
  entryOf,
  grouped,
  type Kind,
  plain,
} from "./meter.ts";
import {
  FIELD,
  FIELDS,
  LABEL,
  MUTED,
  PAGE,
  rowStyle,
  SMALL,
  STACK,
  tabStyle,
  verdictStyle,
} from "./styles.ts";
import {
  billOf,
  compare,
  explain,
  headline,
  inPercent,
  pointsOf,
  rateText,
  spansOf,
  steps,
  topOf,
  total,
  YEAR,
} from "./use.ts";

/** How many readings the list shows at once. */
const AT_ONCE = 5;

export default pattern((s: PatternState<State>, { utcDay }) => {
  const isExample = s.readings.length === 0;
  const kind: Kind = s.kind;
  const meter = s.meters.find((row) => row.kind === kind);
  const whole = meter?.whole ?? 5;
  const parts = meter?.parts ?? 0;
  const unit = meter?.unit ?? "";

  const points = pointsOf(s.readings, kind, utcDay);
  const spans = spansOf(points);
  const last = points.at(-1);
  // A reading from Sydney can be one day ahead of the day in UTC.
  const today = Math.max(utcDay, last?.day ?? utcDay);
  const top = topOf(spans, today);
  const weeks = compare(spans);
  const year = total(spans, today - YEAR, today);
  const bill = meter === undefined ? undefined : billOf(points, meter, today);

  const day = s.day ?? utcDay;
  const saved = s.readings.find((row) => row.kind === kind && row.day === day);
  const entry = entryOf(day, saved, parts, s.typed, s.isNew, s.oldTyped);
  const verdict = judge(
    entry,
    // The example is not a reason to refuse the first number.
    isExample ? [] : points,
    { kind, unit, whole, parts },
    utcDay + 1,
  );
  const stored = entryOf(day, saved, parts);
  const isSaved = saved !== undefined && entry.text === stored.text &&
    entry.isNew === stored.isNew && entry.oldText === stored.oldText;
  const before = points.findLast((point) => point.day < day);
  const beforeDrums = drumsOf(plain(before?.value ?? 0, parts), {
    whole,
    parts,
  });
  const drums = entry.text === ""
    ? beforeDrums
    : drumsOf(entry.text, { whole, parts });
  const listed = s.readings.filter((row) => row.kind === kind)
    .toSorted((a, b) => b.day - a.day);
  // One button that changes its text. A second button would go away after the
  // first of two quick presses, and the second press would hit what is there then.
  const isOdd = verdict.kind === "odd" && !isSaved;
  const saveLabel = isOdd
    ? "It is right, save it"
    : saved === undefined
    ? "Save"
    : "Correct this reading";
  return {
    isExample,
    readings: s.readings,
    meters: s.meters,
    drums: drums.digits,
    verdict: verdict.text,
    perDay: rateText(spans, last?.day, kind),
    comparison: weeks === undefined ? "" : inPercent(weeks.rate, weeks.before),
    bill: bill === undefined ? undefined : Math.round(bill.cost / 10000),
    nextBill: bill === undefined ? "" : shortDate(bill.to),
    save: save(s),
    remove: remove(s),
    turn: turn(s),
    setDigits: setDigits(s),
    setMonths: setMonths(s),
    setPrice: setPrice(s),
    setFee: setFee(s),
    setBilled: setBilled(s),
    [TITLE]: "Meter readings",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#1f5f86", dark: "#8fc8ea" } }}>
        <div style={PAGE}>
          <header style="display:grid;gap:0.25rem">
            <h1 style="margin:0;font-size:1.5rem">Meter readings</h1>
            {/* Two texts of one line, so nothing moves with the first save. */}
            <p role="status" style={`margin:0;${MUTED}`}>
              {isExample
                ? "An example home. Your first reading replaces it."
                : "Choose a meter, type its number and save it."}
            </p>
          </header>

          <div
            role="group"
            aria-label="Meter"
            style="display:flex;flex-wrap:wrap;gap:0.5rem"
          >
            {s.meters.map((row) => {
              const mine = pointsOf(s.readings, row.kind, utcDay);
              const end = mine.at(-1);
              return (
                <button
                  type="button"
                  aria-label={row.kind}
                  aria-pressed={row.kind === kind}
                  style={tabStyle(row.kind, row.kind === kind)}
                  onClick={() => choose(s)({ kind: row.kind })}
                >
                  <strong>{row.kind}</strong>
                  <span>{headline(compare(spansOf(mine)), row.kind)}</span>
                  <span style={`${SMALL};${MUTED}`}>
                    {end === undefined
                      ? "never read"
                      : `read ${ago(end.day, utcDay)}`}
                  </span>
                </button>
              );
            })}
          </div>

          <div style="display:flex;flex-wrap:wrap;align-items:flex-start;gap:2rem">
            <section
              aria-label="Read the meter"
              style={`flex:1 1 18rem;${STACK}`}
            >
              <Face
                kind={kind}
                unit={unit}
                whole={whole}
                digits={drums.digits}
                surplus={drums.surplus}
                lastDigits={before === undefined ? "" : beforeDrums.digits}
                lastDay={isExample
                  ? "Small digits: the example"
                  : before === undefined
                  ? "The first reading"
                  : `Small digits: ${shortDate(before.day)}`}
              />

              <div style={FIELDS}>
                <div style={LABEL}>
                  Number on the meter
                  <cf-input
                    size="lg"
                    aria-label="Number on the meter"
                    inputmode="decimal"
                    autocomplete="off"
                    placeholder={plain(before?.value ?? 0, parts)}
                    value={entry.text}
                    oncf-input={typeNumber(s)}
                    oncf-submit={() =>
                      save(s)({ sure: false })}
                  />
                </div>
                <label style={LABEL}>
                  Read on
                  <input
                    type="date"
                    aria-label="Read on"
                    value={dateOf(day).toString()}
                    onInput={chooseDay(s)}
                    style={FIELD}
                  />
                </label>
              </div>
              <div style="display:flex;justify-content:space-between;align-items:center;gap:0.5rem;min-height:2.25rem">
                <cf-checkbox
                  role="checkbox"
                  checked={entry.isNew}
                  onClick={() => setNew(s)({ isNew: !entry.isNew })}
                >
                  This is a new meter
                </cf-checkbox>
                {day !== utcDay && (
                  <cf-button variant="ghost" onClick={goToToday(s)}>
                    Go to today
                  </cf-button>
                )}
              </div>
              {entry.isNew && (
                <div style={LABEL}>
                  Last number of the old meter, if you know it
                  <cf-input
                    size="lg"
                    aria-label="Last number of the old meter"
                    inputmode="decimal"
                    autocomplete="off"
                    value={entry.oldText}
                    oncf-input={typeOld(s)}
                  />
                </div>
              )}
              <p role="status" style={verdictStyle(verdict.kind)}>
                {isSaved && "Saved. "}
                {verdict.text}
              </p>
              <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                <cf-button
                  size="lg"
                  color="primary"
                  aria-label={saveLabel}
                  disabled={isSaved}
                  onClick={() => save(s)({ sure: isOdd })}
                >
                  {saveLabel}
                </cf-button>
                {saved !== undefined && (
                  <cf-button
                    size="lg"
                    variant="ghost"
                    color="neutral"
                    onClick={() => remove(s)({ reading: saved })}
                  >
                    Remove this reading
                  </cf-button>
                )}
              </div>

              {listed.length > 0 && (
                <section aria-label="Readings">
                  <h2 style="margin:0;font-size:1.125rem">Readings</h2>
                  <p style={`margin:0;${SMALL};${MUTED}`}>
                    Press one to correct it or to remove it.
                  </p>
                  {listed.slice(s.passed).slice(0, AT_ONCE).map((reading) => (
                    <button
                      type="button"
                      aria-label={`Open ${shortDate(reading.day)}`}
                      aria-pressed={reading.day === day}
                      style={rowStyle(reading.day === day)}
                      onClick={() => open(s)({ reading })}
                    >
                      <span style="flex:0 0 6.25rem">
                        {shortDate(reading.day)}
                      </span>
                      <span style="flex:1 0 auto">
                        {amount(reading.value, parts)}
                        {reading.isNew === true && ", new meter"}
                      </span>
                      <span style={MUTED}>
                        {rateText(spans, reading.day, kind)}
                      </span>
                    </button>
                  ))}
                  {listed.length > AT_ONCE && (
                    <div style="display:flex;justify-content:space-between;gap:0.5rem;padding-top:0.5rem">
                      <cf-button
                        variant="outline"
                        disabled={s.passed === 0}
                        onClick={() => turn(s)({ by: -AT_ONCE })}
                      >
                        Newer
                      </cf-button>
                      <cf-button
                        variant="outline"
                        disabled={s.passed + AT_ONCE >= listed.length}
                        onClick={() => turn(s)({ by: AT_ONCE })}
                      >
                        Older
                      </cf-button>
                    </div>
                  )}
                </section>
              )}

              {meter !== undefined && (
                <details>
                  <summary>My meter has other digits</summary>
                  <div style={`padding-top:0.75rem;${FIELDS}`}>
                    <label style={LABEL}>
                      Black digits
                      <input
                        aria-label="Black digits"
                        value={`${whole}`}
                        onChange={(e) =>
                          setDigits(s)({ meter, whole: e.value })}
                        style={FIELD}
                      />
                    </label>
                    <label style={LABEL}>
                      Red digits
                      <input
                        aria-label="Red digits"
                        value={`${parts}`}
                        onChange={(e) =>
                          setDigits(s)({ meter, parts: e.value })}
                        style={FIELD}
                      />
                    </label>
                  </div>
                </details>
              )}
            </section>

            <section aria-label="Use" style={`flex:2 1 22rem;${STACK}`}>
              {weeks === undefined
                ? (
                  <p style="margin:0;font-size:1.25rem">
                    The use appears here after the second reading. You can also
                    add an old one, for example from your last bill.
                  </p>
                )
                : (
                  <div>
                    <p style="margin:0;font-size:2.25rem;line-height:1.15;font-weight:700">
                      {headline(weeks, kind)}
                    </p>
                    <p style="margin:0.25rem 0 0">
                      since {shortDate(weeks.from)}.{" "}
                      {inPercent(weeks.rate, weeks.before)}
                    </p>
                  </div>
                )}

              {weeks !== undefined && (
                <Chart
                  kind={kind}
                  end={today}
                  top={top}
                  filled={steps(spans, today, top, true)}
                  line={steps(spans, today - YEAR, top, false)}
                  summary={`Use per day in the last twelve months, together ${
                    amount(Math.round(year.use), 0)
                  } ${unit}`}
                />
              )}

              {meter !== undefined && (
                <NextBill
                  meter={meter}
                  title={bill === undefined
                    ? "The next bill"
                    : `About €${grouped(Math.round(bill.cost / 10000))} on ${
                      shortDate(bill.to)
                    }`}
                  text={bill === undefined
                    ? "It appears after the second reading."
                    : explain(bill, unit)}
                  setPrice={setPrice(s)}
                  setFee={setFee(s)}
                  isOpen={meter === s.changing}
                  shownDay={s.shownDay}
                  change={change(s)}
                  setBilled={setBilled(s)}
                  setMonths={setMonths(s)}
                />
              )}
            </section>
          </div>
        </div>
      </cf-theme>
    ),
  };
});
