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
  type Chore,
  daysLeft,
  inDays,
  rhythm,
  type Turn,
  turnText,
  whoseTurn,
} from "../21-family-chores/turns.ts";
import { nameOf, type Person } from "../people.ts";
import {
  card,
  chip,
  cross,
  grow,
  heading,
  quiet,
  row,
  wrap,
} from "./styles.ts";

interface Input {
  chores: Chore[];
  turns: Turn[];
  people: Person[];

  /** The days from one time to the next that a new chore gets. */
  every: number;
  isOwner: boolean;
  add: Verb<{ title: string }>;
  remove: Verb<{ chore: Chore }>;
  choose: Verb<{ days: number }>;
}

export const Chores = pattern((p: PatternState<Input>, { viewer, utcDay }) => ({
  [UI]: (
    <section style={card}>
      <h2 style={heading}>All chores</h2>
      <div>
        {p.chores.map((chore) => {
          const turns = p.turns.filter((t) => t.chore === chore);
          const next = whoseTurn(p.people, turns, p.chores.indexOf(chore));
          const left = daysLeft(chore, turns, utcDay);
          return (
            <div
              style={`${row};border-top:1px solid var(--cf-theme-color-border)`}
            >
              <span aria-hidden="true">{chore.icon}</span>
              <div style={grow}>
                {chore.title}
                <div style={quiet}>
                  {turnText(
                    next === undefined ? "" : nameOf(next),
                    next !== undefined && next.principal === viewer,
                  )} {left === 0 ? "today" : inDays(left)}, {rhythm(
                    chore.every,
                  )}
                </div>
              </div>
              {p.isOwner && (
                <button
                  type="button"
                  aria-label={`Remove ${chore.title}`}
                  style={cross}
                  onClick={() => p.remove({ chore })}
                >
                  ×
                </button>
              )}
            </div>
          );
        })}
      </div>
      {p.isOwner && (
        <div style="display:grid;gap:0.5rem">
          <div style={wrap}>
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
