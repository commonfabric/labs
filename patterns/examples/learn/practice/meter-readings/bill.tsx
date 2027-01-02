/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The estimate of the next bill, and the fields with what it depends on. The
 * page binds the handlers and hands them in.
 */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import { dayNumber, shortDate } from "./dates.ts";
import type { Meter } from "./meter.ts";
import { FIELD, FIELDS, LABEL, MUTED, SMALL } from "./styles.ts";

interface BillInput {
  meter: Meter;
  title: string;
  text: string;

  /** Whether the date field is open, and what it shows then. */
  isOpen: boolean;
  shownDay: string;
  change: Verb<{ meter: Meter }>;
  setPrice: Verb<{ meter: Meter; value: string }>;
  setFee: Verb<{ meter: Meter; value: string }>;
  setBilled: Verb<{ meter: Meter; value: string }>;
  setMonths: Verb<{ meter: Meter; value: string }>;
}

/** Such as "Jun 24, 2027". */
function billed(meter: Meter): string {
  return shortDate(dayNumber(Temporal.PlainDate.from(meter.billed)));
}

export const NextBill = pattern((p: PatternState<BillInput>) => ({
  [UI]: (
    <section
      aria-label="Next bill"
      style="display:grid;grid-template-columns:minmax(0, 1fr);gap:0.75rem;padding:1rem;border:1px solid var(--cf-theme-color-border);border-radius:0.5rem"
    >
      <div>
        <h2 style="margin:0;font-size:1.25rem">{p.title}</h2>
        <p style={`margin:0.25rem 0 0;${SMALL};${MUTED}`}>{p.text}</p>
      </div>
      <div style={FIELDS}>
        <label style={LABEL}>
          Euros for 1 {p.meter.unit}
          <input
            aria-label="Price"
            value={`${p.meter.price / 10000}`}
            onChange={(e) => p.setPrice({ meter: p.meter, value: e.value })}
            style={FIELD}
          />
        </label>
        <label style={LABEL}>
          Euros each month
          <input
            aria-label="Euros each month"
            value={`${p.meter.fee / 10000}`}
            onChange={(e) => p.setFee({ meter: p.meter, value: e.value })}
            style={FIELD}
          />
        </label>
        <div style={LABEL}>
          <span>A bill began on</span>
          {p.isOpen
            ? (
              <input
                type="date"
                aria-label="A bill began on"
                value={p.shownDay}
                onChange={(e) =>
                  p.setBilled({ meter: p.meter, value: e.value })}
                style={FIELD}
              />
            )
            : (
              <button
                type="button"
                aria-label={`${billed(p.meter)}, change when a bill began`}
                onClick={() => p.change({ meter: p.meter })}
                style={`${FIELD};text-align:left;cursor:pointer`}
              >
                {billed(p.meter)}
              </button>
            )}
        </div>
        <label style={LABEL}>
          It covers
          <select
            aria-label="It covers"
            value={`${p.meter.months}`}
            onChange={(e) => p.setMonths({ meter: p.meter, value: e.value })}
            style={FIELD}
          >
            <option value="1">1 month</option>
            <option value="2">2 months</option>
            <option value="3">3 months</option>
            <option value="6">6 months</option>
            <option value="12">12 months</option>
          </select>
        </label>
      </div>
      {p.meter.kind === "Gas" && (
        <p style={`margin:0;${SMALL};${MUTED}`}>
          Many gas bills have a price for 1 kWh. One m³ gives about 10 kWh, and
          the exact number is on the bill. Multiply the price by it.
        </p>
      )}
    </section>
  ),
}));
