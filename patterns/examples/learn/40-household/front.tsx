/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The top of the page: the date, a house, the people, and the tabs. */

import {
  pattern,
  type PatternState,
  type Principal,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Chore, Turn } from "../21-family-chores/turns.ts";
import { nameOf, type Person, pictureOf } from "../people.ts";
import { dateOf, monthOf, weekdayOf } from "./calendar.ts";
import { type Away, jobOf } from "./jobs.ts";
import { quiet } from "./styles.ts";

export function greeting(zone: string, now: number): string {
  const { hour } = Temporal.Instant.fromEpochMilliseconds(now * 1000)
    .toZonedDateTimeISO(zone).toPlainDateTime();
  if (hour < 5 || hour >= 18) return "Good evening";
  return hour < 12 ? "Good morning" : "Good afternoon";
}

/** The day in one sentence, under the greeting. */
export function summary(
  chores: number,
  dinner: string,
  groceries: number,
): string {
  const work = chores === 0
    ? "All chores are done"
    : chores === 1
    ? "One chore is left"
    : `${chores} chores are left`;
  const food = dinner === "" ? "no dinner is planned" : `${dinner} tonight`;
  const shop = groceries === 0
    ? "nothing"
    : groceries === 1
    ? "one thing"
    : `${groceries} things`;
  return `${work}, ${food}, and ${shop} to buy.`;
}

/** The windows of the house are in two rows of three. */
function windowX(index: number): number {
  return 25 + 28 * (index % 3);
}

function windowY(index: number): number {
  return index < 3 ? 48 : 69;
}

/** The chores, and what it takes to know whose turn they are today. */
interface ChoresInput {
  chores: Chore[];
  turns: Turn[];
  people: Person[];
  away: Away[];
  zone: string;
  today: number;
}

interface FrontInput extends ChoresInput {
  hello: string;
  summary: string;
}

export const Front = pattern((p: PatternState<FrontInput>) => ({
  [UI]: (
    <header style="display:flex;flex-wrap:wrap;align-items:center;gap:0.75rem 1rem">
      {/* A leaf of a calendar. */}
      <div style="width:4.75rem;flex-shrink:0;text-align:center;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem;overflow:hidden;background-color:var(--cf-theme-color-surface)">
        <div style="padding:0.125rem;font-size:0.75rem;font-weight:600;color:var(--cf-theme-color-primary-foreground);background-color:var(--cf-theme-color-primary)">
          {weekdayOf(p.today)}
        </div>
        <div style="font-size:2.25rem;font-weight:700;line-height:1.2">
          {dateOf(p.today)}
        </div>
        <div style="padding-bottom:0.25rem;font-size:0.75rem">
          {monthOf(p.today)}
        </div>
      </div>
      <h1 style="flex:1;min-width:0;margin:0;font-size:1.625rem;line-height:1.2">
        {p.hello}
      </h1>
      {/* A window lights up for each chore that is done. */}
      <div style="flex-shrink:0;color:var(--cf-theme-color-primary)">
        <svg
          viewBox="0 0 120 92"
          width="112"
          height="86"
          aria-hidden="true"
        >
          <path d="M88 8 h12 v26 h-12 Z" fill="currentColor" />
          <path d="M60 2 L118 42 H2 Z" fill="currentColor" />
          <path
            d="M12 42 H108 V90 H12 Z"
            fill="currentColor"
            fill-opacity="0.16"
          />
          {p.chores.slice(0, 6).map((chore) => {
            const { left } = jobOf(
              chore,
              p.chores,
              p.turns,
              p.people,
              p.away,
              p.zone,
              p.today,
            );
            return (
              <rect
                x={windowX(p.chores.indexOf(chore))}
                y={windowY(p.chores.indexOf(chore))}
                width="14"
                height="14"
                rx="2"
                stroke="currentColor"
                stroke-width="2"
                fill={left === 0 ? "none" : "#f6c445"}
              />
            );
          })}
        </svg>
      </div>
      <p role="status" style="margin:0;width:100%;font-size:1.0625rem">
        {p.summary}
      </p>
    </header>
  ),
}));

/** What a person has to do today, from the chores and from the kitchen. */
function dutiesOf(
  person: Principal,
  cooking: Principal | undefined,
  chores: Chore[],
  turns: Turn[],
  people: Person[],
  away: Away[],
  zone: string,
  today: number,
): string {
  if (away.some((a) => a.person.principal === person)) return "away";
  const duties: string[] = [];
  for (const chore of chores) {
    const job = jobOf(chore, chores, turns, people, away, zone, today);
    if (job.left === 0 && job.next === person) duties.push(chore.icon);
  }
  if (cooking === person) duties.push("🧑‍🍳");
  return duties.length === 0 ? "free today" : duties.join(" ");
}

interface FamilyInput extends ChoresInput {
  /** Who cooks today. */
  cooking: Principal | undefined;
}

export const Family = pattern((p: PatternState<FamilyInput>) => ({
  [UI]: (
    <div style="display:flex;flex-wrap:wrap;gap:0.75rem 1.5rem">
      {p.people.map((person) => {
        const picture = pictureOf(person);
        return (
          <div style="display:flex;align-items:center;gap:0.5rem;min-width:0">
            {picture === undefined
              ? <cf-avatar name={nameOf(person)} size="sm" />
              : (
                <img
                  alt=""
                  src={picture}
                  style="width:2rem;height:2rem;border-radius:50%;object-fit:cover"
                />
              )}
            <div>
              <strong>{nameOf(person)}</strong>
              <div style={quiet}>
                {dutiesOf(
                  person.principal,
                  p.cooking,
                  p.chores,
                  p.turns,
                  p.people,
                  p.away,
                  p.zone,
                  p.today,
                )}
              </div>
            </div>
          </div>
        );
      })}
    </div>
  ),
}));

export type Tab = "today" | "week" | "groceries" | "chores";

function tabStyle(chosen: boolean): string {
  const look = chosen
    ? "background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)"
    : "background-color:transparent;color:var(--cf-theme-color-text)";
  return `flex:1;min-height:2.75rem;padding:0.25rem 0;border:0;border-radius:0.75rem;font-family:inherit;font-size:0.875rem;font-weight:600;cursor:pointer;${look}`;
}

interface TabsInput {
  tab: Tab;
  show: Verb<{ tab: Tab }>;
}

export const Tabs = pattern((p: PatternState<TabsInput>) => {
  const tabs: { tab: Tab; text: string }[] = [
    { tab: "today", text: "Today" },
    { tab: "week", text: "Week" },
    { tab: "groceries", text: "Groceries" },
    { tab: "chores", text: "Chores" },
  ];
  return {
    [UI]: (
      <nav
        aria-label="Parts of the page"
        style="display:flex;gap:0.25rem;padding:0.25rem;border:1px solid var(--cf-theme-color-border);border-radius:1rem;background-color:var(--cf-theme-color-surface)"
      >
        {tabs.map((one) => (
          <button
            type="button"
            aria-pressed={p.tab === one.tab}
            style={tabStyle(p.tab === one.tab)}
            onClick={() => p.show({ tab: one.tab })}
          >
            {one.text}
          </button>
        ))}
      </nav>
    ),
  };
});

interface ClockInput {
  zone: string;
  move: Verb<{ zone: string }>;
}

/** Nothing can tell a page where its home is, so somebody has to choose. */
export const Clock = pattern((p: PatternState<ClockInput>) => ({
  [UI]: (
    <label
      style={`${quiet};display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem`}
    >
      A day here begins at midnight in
      <select
        aria-label="Time zone"
        value={p.zone}
        onChange={(e) => p.move({ zone: e.value })}
      >
        <option value="Pacific/Honolulu">Honolulu</option>
        <option value="America/Los_Angeles">Los Angeles</option>
        <option value="America/Denver">Denver</option>
        <option value="America/Chicago">Chicago</option>
        <option value="America/New_York">New York</option>
        <option value="America/Sao_Paulo">São Paulo</option>
        <option value="Europe/London">London</option>
        <option value="Europe/Berlin">Berlin</option>
        <option value="Africa/Lagos">Lagos</option>
        <option value="Africa/Nairobi">Nairobi</option>
        <option value="Asia/Dubai">Dubai</option>
        <option value="Asia/Kolkata">Delhi</option>
        <option value="Asia/Singapore">Singapore</option>
        <option value="Asia/Tokyo">Tokyo</option>
        <option value="Australia/Sydney">Sydney</option>
        <option value="Pacific/Auckland">Auckland</option>
      </select>
    </label>
  ),
}));
