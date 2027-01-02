/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** All the chores: whose turn each one is, when, and how often it comes. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import {
  type Away,
  type Chore,
  inDays,
  rhythm,
  type Turn,
  turnText,
} from "../21-family-chores/turns.ts";
import { nameOf, type Person } from "../people.ts";
import { jobOf } from "./jobs.ts";
import { card, chip, grow, heading, quiet, row, wrap } from "./styles.ts";

interface Input {
  chores: Chore[];
  turns: Turn[];
  people: Person[];
  away: Away[];
  zone: string;
  today: number;

  /** The days from one time to the next that a new chore gets. */
  every: number;
  isOwner: boolean;
  canChange: boolean;
  add: Verb<{ title: string }>;
  remove: Verb<{ chore: Chore }>;
  choose: Verb<{ days: number }>;
  setAway: Verb<{ person: Person; away: boolean }>;
}

export const Chores = pattern((p: PatternState<Input>, { viewer }) => ({
  [UI]: (
    <section style={card}>
      <h2 style={heading}>All chores</h2>
      <div>
        {p.chores.map((chore) => {
          const { left, next } = jobOf(
            chore,
            p.chores,
            p.turns,
            p.people,
            p.away,
            p.zone,
            p.today,
          );
          const person = p.people.find((one) => one.principal === next);
          return (
            <div
              style={`${row};border-top:1px solid var(--cf-theme-color-border)`}
            >
              <span aria-hidden="true">{chore.icon}</span>
              <div style={grow}>
                {chore.title}
                <div style={quiet}>
                  {turnText(
                    person === undefined ? "" : nameOf(person),
                    next === viewer,
                  )} {left === 0 ? "today" : inDays(left)}, {rhythm(
                    chore.every,
                  )}
                </div>
              </div>
              {/* Closed, so that a double click removes only one chore. */}
              {p.isOwner && (
                <details style="align-self:start;padding-top:0.75rem;text-align:right">
                  <summary aria-label={`More for ${chore.title}`} style={quiet}>
                    More
                  </summary>
                  <button
                    type="button"
                    aria-label={`Remove ${chore.title}`}
                    style={chip(false)}
                    onClick={() => p.remove({ chore })}
                  >
                    Remove
                  </button>
                </details>
              )}
            </div>
          );
        })}
      </div>
      {p.canChange && p.people.length > 1 && (
        <div style={wrap}>
          <span style={quiet}>Who is at home?</span>
          {p.people.map((person) => {
            const here = !p.away.some((a) => a.person === person);
            return (
              <button
                type="button"
                style={chip(here)}
                aria-pressed={here}
                onClick={() => p.setAway({ person, away: here })}
              >
                {nameOf(person)}
              </button>
            );
          })}
        </div>
      )}
      {p.isOwner && (
        <div style="display:grid;gap:0.5rem">
          <div style={wrap}>
            <span style={quiet}>A new chore comes</span>
            {[1, 3, 7, 14].map((days) => (
              <button
                type="button"
                style={chip(p.every === days)}
                aria-pressed={p.every === days}
                onClick={() => p.choose({ days })}
              >
                {rhythm(days)}
              </button>
            ))}
          </div>
          <cf-message-input
            aria-label="New chore"
            placeholder="Another chore"
            buttonText="Add"
            oncf-send={(e) => p.add({ title: e.message })}
          />
        </div>
      )}
    </section>
  ),
}));
