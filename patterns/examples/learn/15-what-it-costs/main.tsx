/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows what subscriptions cost in a year, and what would be left without some
 * of them.
 *
 * New here: prices that are stored as whole cents, a tagged union for the result
 * of reading what a person typed, and a total for each group. `money.ts` reads
 * and writes prices.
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
import { type Every, explain, money, perYear, readPrice } from "./money.ts";

type Group = "Home" | "Fun" | "Health" | "Learning" | "Computer";

interface Subscription {
  name: string;
  group: Group;

  /** The price in cents. Whole numbers add up exactly, and 0.1 + 0.2 does not. */
  cents: number;
  every: Every;

  /** Whether the sums leave it out, to see the year without it. */
  without?: boolean;
}

interface State {
  subscriptions: Default<Subscription[], [
    { name: "Internet"; group: "Home"; cents: 3990; every: "month" },
    { name: "Phone"; group: "Home"; cents: 2500; every: "month" },
    { name: "Coffee beans"; group: "Home"; cents: 750; every: "week" },
    { name: "Music"; group: "Fun"; cents: 1099; every: "month" },
    { name: "Films and series"; group: "Fun"; cents: 1399; every: "month" },
    { name: "Gym"; group: "Health"; cents: 3450; every: "month" },
    { name: "Newspaper"; group: "Learning"; cents: 420; every: "week" },
    { name: "Spanish course"; group: "Learning"; cents: 8999; every: "year" },
    { name: "Cloud storage"; group: "Computer"; cents: 299; every: "month" },
    { name: "Password safe"; group: "Computer"; cents: 3600; every: "year" },
  ]>;

  /** The group whose subscriptions this tab lists, or all of them. */
  shown?: PerSession<Group>;

  /** Whether each row has a button that deletes it. */
  deleting: PerSession<Default<boolean, false>>;

  adding: PerSession<Default<boolean, false>>;
  newName: PerSession<Default<string, "">>;
  newPrice: PerSession<Default<string, "">>;
  newEvery: PerSession<Default<Every, "month">>;
  newGroup: PerSession<Default<Group, "Fun">>;
}

/** The cost of a year, of one group or of all of them. */
function total(subscriptions: Subscription[], group?: Group): number {
  let cents = 0;
  for (const row of subscriptions) {
    if (group === undefined || row.group === group) {
      cents += perYear(row.cents, row.every);
    }
  }
  return cents;
}

/** The length of a bar. */
function percent(part: number, whole: number): number {
  return whole === 0 ? 0 : Math.round(100 * part / whole);
}

const show = handler<{ group?: Group }, State>(({ group }, s) => {
  s.shown = group;
});

const tryWithout = handler<{ row: Subscription; without: boolean }, State>(
  ({ row, without }) => {
    row.without = without;
  },
);

const startDeleting = handler<{ deleting: boolean }, State>((e, s) => {
  s.deleting = e.deleting;
});

/**
 * The next row moves up under the pointer. The buttons go away with the row, so
 * the second press of a double click deletes nothing.
 */
const remove = handler<{ row: Subscription }, State>(({ row }, s) => {
  s.subscriptions.remove(row);
  s.deleting = false;
});

const openForm = handler<{ open: boolean }, State>(({ open }, s) => {
  s.adding = open;
  // The group that the page lists is the likely one.
  if (s.shown !== undefined) s.newGroup = s.shown;
});

const add = handler<void, State>((_, s) => {
  const name = s.newName.trim();
  if (name === "") throw new Error("Write what you pay for.");
  const price = readPrice(s.newPrice);
  if (price.kind !== "amount") {
    // The text of an error has to be written here, so it cannot be
    // `price.message`. The form shows that message while somebody types.
    throw new Error("Write an amount up to 9,999.99, such as 12.99.");
  }
  s.subscriptions.push({
    name,
    group: s.newGroup,
    cents: price.cents,
    every: s.newEvery,
  });
  s.newName = "";
  s.newPrice = "";
  s.adding = false;
  // The new row is visible in the list of all groups.
  s.shown = undefined;
});

const typeName = handler<{ value: string }, State>(({ value }, s) => {
  s.newName = value;
});

const typePrice = handler<{ value: string }, State>(({ value }, s) => {
  s.newPrice = value;
});

const chooseEvery = handler<{ every: Every }, State>(({ every }, s) => {
  s.newEvery = every;
});

const chooseGroup = handler<{ group: Group }, State>(({ group }, s) => {
  s.newGroup = group;
});

const FIELD =
  "box-sizing:border-box;width:100%;padding:0.625rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-background);color:inherit;font-size:1rem";
const SUBMIT =
  "padding:0 0.75rem;min-height:2.125rem;border:0;border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-family:inherit;font-size:0.8125rem;cursor:pointer";
const CHOICES = "display:flex;flex-wrap:wrap;gap:0.375rem";
const MUTED = "color:var(--cf-theme-color-text-muted);font-size:0.875rem";

/** A group is a button with a name, a bar and a total. */
function groupStyle(chosen: boolean): string {
  const frame = chosen ? "var(--cf-theme-color-primary)" : "transparent";
  return `display:grid;grid-template-columns:5rem minmax(0, 1fr) auto;align-items:center;gap:0.5rem;width:100%;min-height:2.75rem;box-sizing:border-box;padding:0 0.5rem;border:2px solid ${frame};border-radius:var(--cf-theme-border-radius);background-color:transparent;color:inherit;font-size:1rem;text-align:left;cursor:pointer`;
}

function amountStyle(without?: boolean): string {
  const look = without
    ? "color:var(--cf-theme-color-text-muted);text-decoration:line-through"
    : "font-weight:600";
  return `${look};white-space:nowrap;font-variant-numeric:tabular-nums`;
}

export default pattern((s: PatternState<State>) => {
  const groups: Group[] = ["Home", "Fun", "Health", "Learning", "Computer"];
  const rhythms: Every[] = ["week", "month", "year"];
  const kept = s.subscriptions.filter((row) => !row.without);
  const year = total(kept);
  const saved = total(s.subscriptions) - year;
  const listed = s.subscriptions
    .filter((row) => s.shown === undefined || row.group === s.shown)
    .toSorted((a, b) => perYear(b.cents, b.every) - perYear(a.cents, a.every));
  const showGroup = show(s);
  const leaveOut = tryWithout(s);
  const removeRow = remove(s);
  const setDeleting = startDeleting(s);
  const open = openForm(s);
  const pickEvery = chooseEvery(s);
  const pickGroup = chooseGroup(s);
  return {
    year: money(year),
    groups: groups.map((group) => ({
      group,
      year: money(total(kept, group)),
    })),
    subscriptions: s.subscriptions,
    listed: listed.map((row) => row.name),
    show: showGroup,
    tryWithout: leaveOut,
    remove: removeRow,
    [TITLE]: "What it costs",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#1d6b52", dark: "#83d6b5" } }}>
        <div style="display:grid;gap:1.5rem;box-sizing:border-box;width:100%;max-width:60rem;margin:0 auto;padding:1.5rem 1rem">
          <header>
            <h1 style="margin:0;font-size:1rem;font-weight:500">
              Your subscriptions cost
            </h1>
            <p
              role="status"
              style="margin:0;font-size:3rem;font-weight:700;line-height:1.1;color:var(--cf-theme-color-primary)"
            >
              {money(year)}
            </p>
            <p style="margin:0.25rem 0 0">
              a year, or {money(Math.round(year / 12))} a month.{" "}
              {saved > 0 && (
                <strong>That is {money(saved)} less than now.</strong>
              )}
            </p>
          </header>

          <div style="display:flex;flex-wrap:wrap;gap:1.5rem">
            <section
              aria-label="Groups"
              style="flex:1 1 17rem;display:flex;flex-direction:column"
            >
              {groups.map((group) => {
                const cents = total(kept, group);
                return (
                  <button
                    type="button"
                    aria-pressed={s.shown === group}
                    style={groupStyle(s.shown === group)}
                    onClick={() =>
                      showGroup({
                        group: s.shown === group ? undefined : group,
                      })}
                  >
                    <span>{group}</span>
                    <span
                      style={`height:0.75rem;width:${
                        percent(cents, year)
                      }%;border-radius:0.25rem;background-color:var(--cf-theme-color-primary);transition:width 0.3s`}
                    />
                    <span style="font-variant-numeric:tabular-nums">
                      {money(cents)}
                    </span>
                  </button>
                );
              })}
            </section>

            <section style="flex:2 1 20rem;display:flex;flex-direction:column;gap:0.5rem">
              <div style="display:flex;justify-content:space-between;align-items:center;min-height:2.25rem">
                <h2 style="margin:0;font-size:1.1rem">
                  {s.shown ?? "All, most expensive first"}
                </h2>
                {!s.adding && (
                  <cf-button
                    color="primary"
                    onClick={() => open({ open: true })}
                  >
                    Add one
                  </cf-button>
                )}
              </div>

              <div style="display:flex;justify-content:space-between;align-items:center;min-height:2.25rem">
                <p style={`margin:0;${MUTED}`}>
                  {listed.length === 0
                    ? "Nothing here yet."
                    : "Press Without to see a year without it."}
                </p>
                {listed.length > 0 && (
                  <cf-button
                    variant="ghost"
                    color="neutral"
                    aria-label={s.deleting ? "Keep all" : "Delete one"}
                    onClick={() => setDeleting({ deleting: !s.deleting })}
                  >
                    {s.deleting ? "Keep all" : "Delete one"}
                  </cf-button>
                )}
              </div>

              {s.adding && (
                <form
                  role="form"
                  aria-label="Add a subscription"
                  onSubmit={add(s)}
                  style="display:grid;gap:0.75rem;padding:1rem;border:1px solid var(--cf-theme-color-primary);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-surface)"
                >
                  <input
                    aria-label="What you pay for"
                    placeholder="What you pay for"
                    value={s.newName}
                    onInput={typeName(s)}
                    style={FIELD}
                  />
                  <input
                    aria-label="Price in euros"
                    placeholder="Price, such as 12.99"
                    value={s.newPrice}
                    onInput={typePrice(s)}
                    style={FIELD}
                  />
                  {/* A cf-button inside a condition needs an aria-label. */}
                  <div role="group" aria-label="How often" style={CHOICES}>
                    {rhythms.map((every) => (
                      <cf-button
                        color={s.newEvery === every ? "primary" : "neutral"}
                        aria-label={`a ${every}`}
                        aria-pressed={s.newEvery === every}
                        onClick={() => pickEvery({ every })}
                      >
                        a {every}
                      </cf-button>
                    ))}
                  </div>
                  <div role="group" aria-label="Group" style={CHOICES}>
                    {groups.map((group) => (
                      <cf-button
                        color={s.newGroup === group ? "primary" : "neutral"}
                        aria-label={group}
                        aria-pressed={s.newGroup === group}
                        onClick={() => pickGroup({ group })}
                      >
                        {group}
                      </cf-button>
                    ))}
                  </div>
                  <p role="status" style="margin:0;font-weight:600">
                    {explain(readPrice(s.newPrice), s.newEvery)}
                  </p>
                  <div style={CHOICES}>
                    <button type="submit" style={SUBMIT}>
                      Add to the list
                    </button>
                    <cf-button
                      variant="ghost"
                      onClick={() => open({ open: false })}
                    >
                      Cancel
                    </cf-button>
                  </div>
                </form>
              )}

              {listed.map((row) => (
                <div style="display:flex;align-items:center;gap:0.75rem;padding:0.5rem 0;border-bottom:1px solid var(--cf-theme-color-border)">
                  {s.deleting && (
                    <cf-button
                      variant="outline"
                      color="neutral"
                      aria-label={`Delete ${row.name}`}
                      onClick={() => removeRow({ row })}
                    >
                      Delete
                    </cf-button>
                  )}
                  <div style="flex:1 1 auto;min-width:0;overflow-wrap:anywhere">
                    <div style="font-weight:600">{row.name}</div>
                    <div style={MUTED}>{money(row.cents)} a {row.every}</div>
                  </div>
                  <span
                    style={amountStyle(row.without)}
                  >
                    {money(perYear(row.cents, row.every))}
                  </span>
                  <cf-button
                    variant="outline"
                    color={row.without ? "primary" : "neutral"}
                    aria-pressed={row.without === true}
                    aria-label={`Without ${row.name}`}
                    onClick={() => leaveOut({ row, without: !row.without })}
                  >
                    Without
                  </cf-button>
                </div>
              ))}
            </section>
          </div>
        </div>
      </cf-theme>
    ),
  };
});
