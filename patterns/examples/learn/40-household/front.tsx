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

import {
  type Chore,
  daysLeft,
  type Turn,
  whoseTurn,
} from "../21-family-chores/turns.ts";
import { nameOf, type Person, pictureOf } from "../people.ts";
import { dateOf, monthOf, weekdayOf } from "./calendar.ts";
import { quiet } from "./styles.ts";

/** The windows of the house are in two rows of three. */
function windowX(index: number): number {
  return 25 + 28 * (index % 3);
}

function windowY(index: number): number {
  return index < 3 ? 48 : 69;
}

interface FrontInput {
  today: number;
  hello: string;
  summary: string;
  chores: Chore[];
  turns: Turn[];
}

export const Front = pattern((p: PatternState<FrontInput>, { utcDay }) => ({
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
          {p.chores.slice(0, 6).map((chore) => (
            <rect
              x={windowX(p.chores.indexOf(chore))}
              y={windowY(p.chores.indexOf(chore))}
              width="14"
              height="14"
              rx="2"
              stroke="currentColor"
              stroke-width="2"
              fill={daysLeft(
                  chore,
                  p.turns.filter((t) => t.chore === chore),
                  utcDay,
                ) === 0
                ? "none"
                : "#f6c445"}
            />
          ))}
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
  person: Person,
  people: Person[],
  chores: Chore[],
  turns: Turn[],
  today: number,
  cooking: Principal | undefined,
): string {
  const duties: string[] = [];
  for (const chore of chores) {
    const done = turns.filter((t) => t.chore === chore);
    if (daysLeft(chore, done, today) > 0) continue;
    const next = whoseTurn(people, done, chores.indexOf(chore));
    if (next?.principal === person.principal) duties.push(chore.icon);
  }
  if (cooking === person.principal) duties.push("🧑‍🍳");
  return duties.length === 0 ? "free today" : duties.join(" ");
}

interface FamilyInput {
  people: Person[];
  chores: Chore[];
  turns: Turn[];

  /** Who cooks today. */
  cooking: Principal | undefined;
}

export const Family = pattern((p: PatternState<FamilyInput>, { utcDay }) => ({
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
                  person,
                  p.people,
                  p.chores,
                  p.turns,
                  utcDay,
                  p.cooking,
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
        style="position:sticky;top:0;z-index:1;display:flex;gap:0.25rem;padding:0.25rem;border:1px solid var(--cf-theme-color-border);border-radius:1rem;background-color:var(--cf-theme-color-surface)"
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
