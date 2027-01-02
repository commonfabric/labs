/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Splits a restaurant bill, tip included, and prints the result as a receipt.
 *
 * New here: a field to type in, values that only this tab sees (`PerSession`),
 * and a function that reads a number from a text, or finds that there is none.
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

/** Every open tab has its own numbers. A reload brings the defaults back. */
interface State {
  /** What the person typed, which need not be a number. */
  bill: PerSession<Default<string, "84.50">>;
  people: PerSession<Default<number, 3>>;
  tipPercent: PerSession<Default<number, 18>>;
}

/** The field sends its whole text as `value` each time the text changes. */
const typeBill = handler<{ value: string }, State>((event, s) => {
  s.bill = event.value;
});

const addPerson = handler<void, State>((_, s) => {
  s.people = s.people + 1;
});

const removePerson = handler<void, State>((_, s) => {
  if (s.people > 1) s.people = s.people - 1;
});

const chooseTip = handler<{ percent: number }, State>((event, s) => {
  s.tipPercent = event.percent;
});

interface Receipt {
  tip: string;
  total: string;
  share: string;
}

/** The lines of the receipt, or `undefined` if the text is no amount. */
function receiptFor(
  bill: string,
  tipPercent: number,
  people: number,
): Receipt | undefined {
  // `Number` makes 0 of an empty text and `NaN` of "ten". Neither is above 0.
  const amount = Number(bill);
  if (!(amount > 0 && amount < 1000000)) return undefined;
  // Whole cents, because fractions of a dollar do not add up exactly.
  const cents = Math.round(amount * 100);
  const tip = Math.round(cents * tipPercent / 100);
  const total = cents + tip;
  return {
    tip: dollars(tip),
    total: dollars(total),
    // Rounded up, so that the shares always cover the total.
    share: dollars(Math.ceil(total / people)),
  };
}

function dollars(cents: number): string {
  return `$${(cents / 100).toFixed(2)}`;
}

export default pattern((s: PatternState<State>) => {
  const receipt = receiptFor(s.bill, s.tipPercent, s.people);
  const pick = chooseTip(s);
  const line = "display:flex;justify-content:space-between";
  return {
    share: receipt?.share,
    [TITLE]: "Split the bill",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#b3322b", dark: "#ff9d92" } }}>
        <main style="display:grid;gap:1.25rem;box-sizing:border-box;width:100%;max-width:22rem;margin:0 auto;padding:1rem">
          <h1 style="margin:0;font-size:1.25rem">Split the bill</h1>
          <label style="display:grid;gap:0.25rem">
            Bill in dollars
            <input
              aria-label="Bill in dollars"
              value={s.bill}
              onInput={typeBill(s)}
              style="padding:0.625rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-surface);color:inherit;font-size:1.25rem"
            />
          </label>
          <div role="group" aria-label="Tip" style="display:flex;gap:0.5rem">
            <cf-button
              size="lg"
              color={s.tipPercent === 15 ? "primary" : "neutral"}
              aria-pressed={s.tipPercent === 15}
              onClick={() =>
                pick({ percent: 15 })}
            >
              15% tip
            </cf-button>
            <cf-button
              size="lg"
              color={s.tipPercent === 18 ? "primary" : "neutral"}
              aria-pressed={s.tipPercent === 18}
              onClick={() => pick({ percent: 18 })}
            >
              18% tip
            </cf-button>
            <cf-button
              size="lg"
              color={s.tipPercent === 20 ? "primary" : "neutral"}
              aria-pressed={s.tipPercent === 20}
              onClick={() => pick({ percent: 20 })}
            >
              20% tip
            </cf-button>
          </div>
          <div style="display:flex;align-items:center;gap:0.75rem">
            <cf-button
              size="lg"
              color="neutral"
              aria-label="One person less"
              onClick={removePerson(s)}
            >
              −
            </cf-button>
            <span>{s.people === 1 ? "1 person" : `${s.people} people`}</span>
            <cf-button
              size="lg"
              color="neutral"
              aria-label="One person more"
              onClick={addPerson(s)}
            >
              +
            </cf-button>
          </div>
          {receipt === undefined
            ? <p role="status">Type the bill as a number, such as 84.50.</p>
            : (
              <section style="display:grid;gap:0.5rem;padding:1.5rem;transform:rotate(-1deg);background-color:var(--cf-theme-color-surface);box-shadow:0 2px 12px #0003;font-family:var(--cf-theme-mono-font-family)">
                <div style={line}>
                  <span>Tip</span>
                  <span>{receipt.tip}</span>
                </div>
                <div style={line}>
                  <span>Total</span>
                  <span>{receipt.total}</span>
                </div>
                <p
                  role="status"
                  style="margin:0;padding-top:1rem;border-top:2px dashed var(--cf-theme-color-border);text-align:center"
                >
                  Each pays
                  <strong style="display:block;font-size:2.5rem;color:var(--cf-theme-color-primary)">
                    {receipt.share}
                  </strong>
                </p>
              </section>
            )}
        </main>
      </cf-theme>
    ),
  };
});
