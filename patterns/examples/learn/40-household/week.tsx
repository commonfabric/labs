/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The week, with the dinner and the calendar of each day in one place. A press
 * on Change opens a day, to plan its dinner and to write something down for it.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Dinner, Evening } from "../14-week-of-meals/dinners.ts";
import {
  byTime,
  dateOf,
  type Entry,
  happensOn,
  monthOf,
  weekdayOf,
} from "./calendar.ts";
import { needsOf, type Recipe } from "./kitchen.ts";
import { card, chip, grow, heading, quiet, wrap } from "./styles.ts";

/** What a person has open in this tab. The page keeps it for the week. */
export interface WeekState {
  /** How many weeks ahead of today. */
  ahead: PerSession<Default<number, 0>>;

  /** The day that is open, or 0. */
  openDay: PerSession<Default<number, 0>>;

  /** Whether the next entry in the calendar is for every week. */
  weekly: PerSession<Default<boolean, false>>;
}

/** Quick presses add up, because each one sends a step and no result. */
export const turnPage = handler<{ by: number }, WeekState>(({ by }, s) => {
  s.ahead = Math.max(0, Math.min(52, s.ahead + by));
  s.openDay = 0;
});

export const openDay = handler<{ day: number }, WeekState>(({ day }, s) => {
  s.openDay = day;
});

export const repeat = handler<{ weekly: boolean }, WeekState>(
  ({ weekly }, s) => {
    s.weekly = weekly;
  },
);

/** What both the week and each of its days need from the page. */
interface Shared {
  today: number;
  canChange: boolean;
  dinners: Dinner[];
  recipes: Recipe[];
  entries: Entry[];
  plan: Verb<{ dinner: Dinner; evening?: Evening }>;
  addDinner: Verb<{ message: string }>;
  writeNeeds: Verb<{ dinner: Dinner; needs: string }>;
  forget: Verb<{ dinner: Dinner }>;
  addEntry: Verb<{ line: string; day: number; weekly: boolean }>;
  removeEntry: Verb<{ entry: Entry }>;
  weekly: boolean;
  repeat: Verb<{ weekly: boolean }>;
  open: Verb<{ day: number }>;
}

interface DayInput extends Shared {
  day: number;
  isOpen: boolean;
}

function nameOfDay(day: number, today: number): string {
  if (day === today) return "Today";
  return day === today + 1 ? "Tomorrow" : weekdayOf(day);
}

/** An open day takes the whole width. */
function dayStyle(isOpen: boolean): string {
  return isOpen ? `${card};grid-column:1 / -1` : card;
}

const Day = pattern((p: PatternState<DayInput>) => {
  const evening = weekdayOf(p.day);
  const dinner = p.dinners.find((one) => one.evening === evening);
  const entries = p.entries.filter((entry) => happensOn(entry, p.day)).toSorted(
    byTime,
  );
  return {
    [UI]: (
      <section style={dayStyle(p.isOpen)}>
        <div style="display:flex;align-items:center;gap:0.5rem">
          <h3 style={`${heading};flex:1`}>
            {nameOfDay(p.day, p.today)}, {monthOf(p.day)} {dateOf(p.day)}
          </h3>
          {p.canChange && (
            <button
              type="button"
              aria-label={`${p.isOpen ? "Close" : "Change"} ${evening}`}
              aria-expanded={p.isOpen ? "true" : "false"}
              style={chip(p.isOpen)}
              onClick={() => p.open({ day: p.isOpen ? 0 : p.day })}
            >
              {p.isOpen ? "Done" : "Change"}
            </button>
          )}
        </div>
        {
          /* A dinner keeps its evening until somebody changes it, and nobody has
          looked at a later week yet. */
        }
        {p.day < p.today + 7 && (
          <div style="display:flex;align-items:center;gap:0.75rem">
            <span
              aria-hidden="true"
              style="width:3.25rem;font-size:1.5rem;line-height:1"
            >
              {dinner?.picture ?? "🍽️"}
            </span>
            <span style={grow}>{dinner?.name ?? "No dinner planned"}</span>
          </div>
        )}
        {entries.map((entry) => (
          <div style="display:flex;align-items:center;gap:0.75rem">
            <span style={`${quiet};width:3.25rem`}>
              {entry.time === "" ? "All day" : entry.time}
            </span>
            <span style={grow}>
              {entry.title}
              {p.isOpen && entry.weekday !== undefined && (
                <span style={`${quiet};display:block`}>every {evening}</span>
              )}
            </span>
            {/* Closed, so that a double click removes only one entry. */}
            {p.isOpen && (
              <details style="align-self:start;text-align:right">
                <summary aria-label={`More for ${entry.title}`} style={quiet}>
                  More
                </summary>
                <button
                  type="button"
                  aria-label={entry.weekday === undefined
                    ? `Remove ${entry.title}`
                    : `Remove ${entry.title} from every ${evening}`}
                  style={chip(false)}
                  onClick={() => p.removeEntry({ entry })}
                >
                  Remove
                </button>
              </details>
            )}
          </div>
        ))}
        {p.isOpen && (
          <div style="display:grid;grid-template-columns:minmax(0,1fr);gap:0.5rem">
            <strong>Calendar</strong>
            <cf-message-input
              aria-label={`What happens on ${evening}`}
              placeholder="15:30 Dentist"
              buttonText="Add"
              oncf-send={(e) =>
                p.addEntry({ line: e.message, day: p.day, weekly: p.weekly })}
            />
            <div style={wrap}>
              <button
                type="button"
                style={chip(!p.weekly)}
                aria-pressed={!p.weekly}
                onClick={() => p.repeat({ weekly: false })}
              >
                Only this day
              </button>
              <button
                type="button"
                style={chip(p.weekly)}
                aria-pressed={p.weekly}
                onClick={() => p.repeat({ weekly: true })}
              >
                Every {evening}
              </button>
            </div>
          </div>
        )}
        {p.isOpen && p.day < p.today + 7 && (
          <div style="display:grid;grid-template-columns:minmax(0,1fr);gap:0.5rem">
            <strong>Dinner every {evening}, until you change it</strong>
            <div style={wrap}>
              {p.dinners.map((one) => (
                <button
                  type="button"
                  style={chip(one.evening === evening)}
                  aria-pressed={one.evening === evening}
                  onClick={() =>
                    p.plan({
                      dinner: one,
                      evening: one.evening === evening ? undefined : evening,
                    })}
                >
                  {one.picture} {one.name}
                  {one.evening !== undefined && one.evening !== evening
                    ? `, ${one.evening}`
                    : ""}
                </button>
              ))}
            </div>
            <cf-message-input
              aria-label="Another dinner"
              placeholder="Another dinner you like"
              buttonText="Add"
              oncf-send={(e) => p.addDinner({ message: e.message })}
            />
            {dinner !== undefined && (
              <label style="display:grid;gap:0.25rem">
                <span style={quiet}>
                  What {dinner.name} needs, with commas between
                </span>
                <cf-input
                  size="lg"
                  aria-label="Ingredients"
                  value={needsOf(dinner, p.recipes)}
                  oncf-change={(e) => p.writeNeeds({ dinner, needs: e.value })}
                />
              </label>
            )}
            {dinner !== undefined && (
              <div>
                <cf-button
                  variant="ghost"
                  color="danger"
                  size="sm"
                  onClick={() => p.forget({ dinner })}
                >
                  Delete this dinner
                </cf-button>
              </div>
            )}
          </div>
        )}
      </section>
    ),
  };
});

interface WeekInput extends Shared {
  ahead: number;
  openDay: number;
  turn: Verb<{ by: number }>;
}

export const Week = pattern((p: PatternState<WeekInput>) => {
  const first = p.today + 7 * p.ahead;
  return {
    [UI]: (
      <div style="display:grid;grid-template-columns:minmax(0,1fr);gap:0.75rem">
        <div style="display:flex;align-items:center;justify-content:space-between;gap:0.5rem">
          <cf-button
            variant="ghost"
            aria-label="A week earlier"
            disabled={p.ahead === 0}
            onClick={() => p.turn({ by: -1 })}
          >
            ←
          </cf-button>
          <h2 style="margin:0;font-size:1.0625rem">
            {monthOf(first)} {dateOf(first)} to {monthOf(first + 6)}{" "}
            {dateOf(first + 6)}
          </h2>
          <cf-button
            variant="ghost"
            aria-label="A week later"
            onClick={() => p.turn({ by: 1 })}
          >
            →
          </cf-button>
        </div>
        <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(18rem,1fr));align-items:start;gap:0.75rem">
          {[0, 1, 2, 3, 4, 5, 6].map((n) => (
            <Day
              day={first + n}
              today={p.today}
              canChange={p.canChange}
              isOpen={p.openDay === first + n}
              weekly={p.weekly}
              dinners={p.dinners}
              recipes={p.recipes}
              entries={p.entries}
              open={p.open}
              repeat={p.repeat}
              plan={p.plan}
              addDinner={p.addDinner}
              writeNeeds={p.writeNeeds}
              forget={p.forget}
              addEntry={p.addEntry}
              removeEntry={p.removeEntry}
            />
          ))}
        </div>
      </div>
    ),
  };
});
