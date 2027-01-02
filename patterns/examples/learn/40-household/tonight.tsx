/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Dinner tonight: what there is, who cooks, and what is still missing for it.
 * It joins three parts of the page: the dinners, the groceries and the people.
 */

import {
  pattern,
  type PatternState,
  type Principal,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Item } from "../06-grocery-list/list.ts";
import type { Dinner, Evening } from "../14-week-of-meals/dinners.ts";
import { nameOf, type Person } from "../people.ts";
import { weekdayOf } from "./calendar.ts";
import {
  needsOf,
  type Recipe,
  type Shopped,
  stillToGet,
  toList,
} from "./kitchen.ts";
import { card, chip, grow, heading, quiet, wrap } from "./styles.ts";

interface Input {
  today: number;
  dinners: Dinner[];
  recipes: Recipe[];
  items: Item[];
  shopped: Shopped[];
  people: Person[];

  /** Who cooks today. */
  cooking: Principal | undefined;
  canChange: boolean;

  /** Whether the viewer has joined, and can cook. */
  isMember: boolean;
  plan: Verb<{ dinner: Dinner; evening?: Evening }>;
  shopFor: Verb<{ dinner: Dinner; day: number }>;
  cook: Verb<{ day: number; on: boolean }>;
}

export const Tonight = pattern((p: PatternState<Input>, { viewer }) => {
  const evening = weekdayOf(p.today);
  const dinner = p.dinners.find((one) => one.evening === evening);
  const needs = dinner === undefined ? "" : needsOf(dinner, p.recipes);
  const missing = dinner === undefined
    ? []
    : toList(dinner, p.today, p.recipes, p.items, p.shopped);
  const toGet = stillToGet(needs, p.items);
  const chef = p.people.find((one) => one.principal === p.cooking);
  return {
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#b4461f", dark: "#f0a07c" } }}>
        <section style={card}>
          <h2 style={heading}>Dinner tonight</h2>
          {dinner === undefined
            ? (
              <div style={wrap}>
                <span style={quiet}>
                  Nothing is planned. What would you like?
                </span>
                {p.canChange &&
                  p.dinners.filter((d) => d.evening === undefined)
                    .slice(0, 4).map((idea) => (
                      <button
                        type="button"
                        style={chip(false)}
                        onClick={() => p.plan({ dinner: idea, evening })}
                      >
                        {idea.picture} {idea.name}
                      </button>
                    ))}
              </div>
            )
            : (
              <div style="display:grid;grid-template-columns:minmax(0,1fr);gap:0.75rem">
                <div style="display:flex;align-items:center;gap:1rem">
                  <span
                    aria-hidden="true"
                    style="display:grid;place-items:center;width:4.5rem;height:4.5rem;flex-shrink:0;border-radius:50%;font-size:2.5rem;line-height:1;background-color:var(--cf-theme-color-primary-soft)"
                  >
                    {dinner.picture}
                  </span>
                  <div style={grow}>
                    <strong style="font-size:1.25rem">
                      {dinner.name}
                    </strong>
                    <div style={quiet}>
                      {chef === undefined
                        ? "Nobody cooks yet"
                        : chef.principal === viewer
                        ? "You cook"
                        : `${nameOf(chef)} cooks`}
                    </div>
                  </div>
                  {p.isMember && p.cooking === viewer && (
                    <cf-button
                      variant="ghost"
                      onClick={() => p.cook({ day: p.today, on: false })}
                    >
                      I can’t cook
                    </cf-button>
                  )}
                </div>
                <p style={quiet}>
                  {needs === ""
                    ? "Write down in Week what it needs."
                    : missing.length > 0
                    ? `Not on the list yet: ${missing.join(", ")}`
                    : toGet.length > 0
                    ? `Still to buy: ${toGet.join(", ")}`
                    : "Nothing is left to buy for it."}
                </p>
                {/* Each button has a place of its own, for quick presses. */}
                {p.isMember && (
                  <div style={wrap}>
                    {missing.length > 0 && (
                      <cf-button
                        color="primary"
                        variant="solid"
                        size="lg"
                        onClick={() => p.shopFor({ dinner, day: p.today })}
                      >
                        Put it on the list
                      </cf-button>
                    )}
                    {p.cooking === undefined && (
                      <div style="margin-left:auto">
                        <cf-button
                          size="lg"
                          variant="outline"
                          onClick={() => p.cook({ day: p.today, on: true })}
                        >
                          I’ll cook
                        </cf-button>
                      </div>
                    )}
                  </div>
                )}
              </div>
            )}
        </section>
      </cf-theme>
    ),
  };
});
