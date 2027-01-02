/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The whole grocery list, for the shop. It shows the rows of the page and keeps
 * none of its own. The dinners of the week can put their ingredients on it.
 */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Item } from "../06-grocery-list/list.ts";
import type { Dinner } from "../14-week-of-meals/dinners.ts";
import { weekdayOf } from "./calendar.ts";
import {
  needsOf,
  nextDay,
  reasons,
  type Recipe,
  type Shopped,
  toList,
} from "./kitchen.ts";
import { card, chip, grow, heading, quiet, row, wrap } from "./styles.ts";

interface Input {
  items: Item[];
  dinners: Dinner[];
  recipes: Recipe[];
  shopped: Shopped[];
  today: number;
  canChange: boolean;
  add: Verb<{ name: string }>;
  tick: Verb<{ item: Item; got: boolean }>;
  remove: Verb<{ item: Item }>;
  putAway: Verb<void>;
  shopFor: Verb<{ dinner: Dinner; day: number }>;
}

/** The whole line is the checkbox, so that a thumb in the shop can hit it. */
const CHECK =
  "flex:1;min-width:0;display:flex;align-items:center;gap:0.75rem;min-height:3.25rem;padding:0.25rem 0;border:0;background-color:transparent;color:var(--cf-theme-color-primary);font-family:inherit;font-size:1.0625rem;text-align:left;cursor:pointer";

function nameStyle(got: boolean): string {
  return got
    ? "text-decoration:line-through;color:var(--cf-theme-color-text-muted)"
    : "font-weight:500;color:var(--cf-theme-color-text)";
}

/** The next day with this dinner. Without an evening it is not planned. */
function dayOfDinner(dinner: Dinner, today: number): number {
  return nextDay(dinner.evening ?? weekdayOf(today), today);
}

interface ToBuyInput {
  items: Item[];
  canChange: boolean;
  add: Verb<{ name: string }>;
}

/** The short list for the first page. */
export const ToBuy = pattern((p: PatternState<ToBuyInput>) => {
  const open = p.items.filter((item) => !item.got);
  return {
    [UI]: (
      <section style={card}>
        <h2 style={heading}>To buy</h2>
        {open.length === 0
          ? <p style={quiet}>Nothing. The list is empty.</p>
          : (
            <div style="display:flex;flex-wrap:wrap;gap:0.375rem">
              {open.map((item) => (
                <span style="padding:0.25rem 0.75rem;border-radius:1rem;background-color:var(--cf-theme-color-primary-soft);overflow-wrap:anywhere">
                  {item.name}
                </span>
              ))}
            </div>
          )}
        {p.canChange && (
          <cf-message-input
            aria-label="What is missing"
            placeholder="What is missing?"
            buttonText="Add"
            oncf-send={(e) => p.add({ name: e.message })}
          />
        )}
      </section>
    ),
  };
});

export const Groceries = pattern((p: PatternState<Input>) => {
  const inBasket = p.items.filter((item) => item.got).length;
  const why = new Map<string, string>();
  for (const one of reasons(p.today, p.dinners, p.recipes, p.shopped)) {
    why.set(one.name, one.text);
  }
  const planned = p.dinners.filter((dinner) =>
    dinner.evening !== undefined && needsOf(dinner, p.recipes) !== ""
  );
  return {
    [UI]: (
      <section style={card}>
        <h2 style={heading}>Groceries</h2>
        {p.canChange && (
          <cf-message-input
            aria-label="What to buy"
            placeholder="What is missing?"
            buttonText="Add"
            oncf-send={(e) => p.add({ name: e.message })}
          />
        )}
        {p.canChange && planned.length > 0 && (
          <div style={wrap}>
            <span style={quiet}>Shop for</span>
            {planned.map((dinner) => {
              const day = dayOfDinner(dinner, p.today);
              const listed = toList(
                dinner,
                day,
                p.recipes,
                p.items,
                p.shopped,
              ).length === 0;
              // It stays in its place, so a double click meets no other dinner.
              return (
                <button
                  type="button"
                  disabled={listed}
                  style={chip(listed)}
                  onClick={() => p.shopFor({ dinner, day })}
                >
                  {dinner.picture} {dinner.name}, {dinner.evening}
                </button>
              );
            })}
          </div>
        )}
        {p.items.length === 0 && <p style={quiet}>There is nothing to get.</p>}
        <div>
          {p.items.map((item) => {
            const reason = why.get(item.name.toLowerCase()) ?? "";
            return (
              <div
                style={`${row};border-top:1px solid var(--cf-theme-color-border)`}
              >
                <button
                  type="button"
                  role="checkbox"
                  aria-label={item.name}
                  aria-checked={item.got}
                  disabled={!p.canChange}
                  style={CHECK}
                  onClick={() => p.tick({ item, got: !item.got })}
                >
                  <svg viewBox="0 0 24 24" width="24" height="24">
                    <circle
                      cx="12"
                      cy="12"
                      r="10"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="1.5"
                    />
                    {item.got && (
                      <path
                        d="M7 12.5 L10.5 16 L17 8.5"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="2.5"
                      />
                    )}
                  </svg>
                  <span style={grow}>
                    <span style={nameStyle(item.got)}>{item.name}</span>
                    {reason !== "" && (
                      <span style={`${quiet};display:block`}>{reason}</span>
                    )}
                  </span>
                </button>
                {/* Closed, so that a double click removes only one thing. */}
                {p.canChange && (
                  <details style="align-self:start;padding-top:1rem;text-align:right">
                    <summary aria-label={`More for ${item.name}`} style={quiet}>
                      More
                    </summary>
                    <button
                      type="button"
                      aria-label={`Remove ${item.name}`}
                      style={chip(false)}
                      onClick={() => p.remove({ item })}
                    >
                      Remove
                    </button>
                  </details>
                )}
              </div>
            );
          })}
        </div>
        {p.canChange && inBasket > 0 && (
          <cf-button variant="outline" onClick={p.putAway}>
            Put away what is in the basket
          </cf-button>
        )}
      </section>
    ),
  };
});
