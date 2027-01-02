/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A binder for a trip, with one page for each day.
 *
 * New here: a handler that creates instances. In 26-habit-garden, a plant is an
 * element and only shows data of the garden. Here, each page is an instance of
 * `DayPage`: it stores its own plans and has an address of its own, and the
 * binder keeps a reference to it.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import { DayPage } from "./day-page.tsx";

/** What the binder reads of a page. The page can offer more than that. */
type PageRef = InstanceRef<{ left: number }>;

interface Day {
  place: string;
  idea: string;
}

/** The page of a day, once somebody has started it. */
interface Page {
  day: Day;
  page: PageRef;
}

interface State {
  trip: Default<string, "A few days in Lisbon">;
  days: Default<Day[], [
    { place: "Alfama"; idea: "Tram 28 up to the castle" },
    { place: "Belém"; idea: "Custard tarts before the queue" },
    { place: "Sintra"; idea: "Early train to the palaces" },
    { place: "Cascais"; idea: "Swim, then ride along the coast" },
  ]>;
  pages: Default<Page[], []>;

  /** The day that this tab shows. */
  open: PerSession<Day | undefined>;
}

const turnTo = handler<{ day: Day }, State>(({ day }, s) => {
  s.open = day;
});

/**
 * Calling a pattern in a handler creates an instance. The argument gives its
 * first values and rows. From then on they belong to the new page.
 */
const startPage = handler<{ day: Day }, State>(({ day }, s) => {
  if (!s.days.includes(day)) throw new Error("This day is gone.");
  // Two people may press at once. The second then finds the page of the first.
  if (s.pages.some((one) => one.day === day)) return;
  const page: PageRef = DayPage({
    place: day.place,
    plans: [{ time: "", text: day.idea }],
  });
  s.pages.push({ day, page });
});

/** Adds a day together with its empty page. */
const addDay = handler<{ place: string }, State>(({ place }, s) => {
  const name = place.trim();
  if (name === "") throw new Error("Where do you go that day?");
  s.days.push({ place: name, idea: "" });
  const day = s.days.at(-1);
  if (day === undefined) return;
  const page: PageRef = DayPage({ place: name });
  s.pages.push({ day, page });
  s.open = day;
});

/**
 * Removes the reference. The page itself stays at its address. Nobody has turned
 * to the day that shows next, so the page offers no button to take it out. The
 * second press of a double click would otherwise hit that button.
 */
const takeOut = handler<{ day: Day }, State>(({ day }, s) => {
  for (const one of s.pages.filter((one) => one.day === day)) {
    s.pages.remove(one);
  }
  s.days.remove(day);
  s.open = undefined;
});

function tabNote(left: number | undefined): string {
  return left === undefined ? "not started" : `${left} to do`;
}

/** The chosen tab has the color of the sheet, so that the two join. */
function tabStyle(chosen: boolean): string {
  const look = chosen
    ? "background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text)"
    : "background-color:#3d6d8f;color:white";
  return `flex-shrink:0;display:grid;gap:0.125rem;padding:0.5rem 0.875rem;border:none;border-radius:0.625rem 0.625rem 0 0;font-family:var(--cf-theme-font-family);font-size:0.9375rem;text-align:left;cursor:pointer;${look}`;
}

export default pattern((s: PatternState<State>) => {
  const role = myRole();
  const canEdit = role === "owner" || role === "writer";
  const turn = turnTo(s);
  const start = startPage(s);
  const add = addDay(s);
  const take = takeOut(s);
  const shown = s.days.find((day) => day === s.open) ?? s.days.at(0);
  const page = s.pages.find((one) => one.day === shown)?.page;
  return {
    days: s.days.map((day) => ({
      day,
      place: day.place,
      left: s.pages.find((one) => one.day === day)?.page.left,
    })),
    pages: s.pages,
    startPage: start,
    addDay: add,
    [TITLE]: s.trip,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#1f5f8b", dark: "#8cc8f0" } }}>
        <div style="box-sizing:border-box;width:100%;max-width:44rem;margin:0 auto;padding:2rem 1rem;display:grid;gap:1.5rem">
          <div style="padding:1.25rem 1rem 1rem;border-radius:1rem;background-color:#24506f">
            <h1 style="margin:0 0 1rem;font-size:1.5rem;color:white">
              {s.trip}
            </h1>
            <div
              role="group"
              aria-label="Days"
              style="display:flex;gap:0.25rem;padding:0 0.75rem;overflow-x:auto"
            >
              {s.days.map((day) => (
                <button
                  type="button"
                  aria-label={`Day ${s.days.indexOf(day) + 1}: ${day.place}`}
                  aria-pressed={day === shown}
                  style={tabStyle(day === shown)}
                  onClick={() => turn({ day })}
                >
                  <span style="font-size:0.75rem">
                    Day {s.days.indexOf(day) + 1}
                  </span>
                  <strong>{day.place}</strong>
                  {/* The page counts its plans, and the binder reads that. */}
                  <span style="font-size:0.75rem">
                    {tabNote(
                      s.pages.find((one) =>
                        one.day === day
                      )?.page.left,
                    )}
                  </span>
                </button>
              ))}
            </div>
            <section style="display:flex;gap:1rem;min-height:16rem;padding:1.25rem 1.25rem 1.25rem 0;border-radius:0.5rem;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text)">
              <div
                aria-hidden="true"
                style="display:flex;flex-direction:column;justify-content:space-between"
              >
                {[1, 2, 3].map(() => (
                  <svg viewBox="0 0 44 24" width="44" height="24">
                    <circle cx="32" cy="12" r="7" fill="#24506f" />
                    <path
                      d="M-10 7 H 30 M -10 15 H 30"
                      stroke="#b9c3cb"
                      stroke-width="4"
                      stroke-linecap="round"
                    />
                  </svg>
                ))}
              </div>
              {/* A reference between braces shows the view of the page itself. */}
              <div style="flex:1;min-width:0">
                {shown === undefined
                  ? <p>The binder is empty. Add a day below.</p>
                  : page === undefined
                  ? (
                    <div style="display:grid;justify-items:start;gap:0.75rem">
                      <h2 style="margin:0;font-size:1.5rem">{shown.place}</h2>
                      <p style="margin:0">{shown.idea}</p>
                      {canEdit && (
                        <cf-button
                          color="primary"
                          variant="solid"
                          onClick={() => start({ day: shown })}
                        >
                          Start this page
                        </cf-button>
                      )}
                    </div>
                  )
                  : page}
              </div>
            </section>
          </div>
          {shown !== undefined && (
            <div style="display:flex;flex-wrap:wrap;align-items:center;gap:1rem">
              {page !== undefined && (
                <a href={page}>Open this page on its own</a>
              )}
              {canEdit && shown === s.open && (
                <cf-button
                  variant="ghost"
                  size="sm"
                  onClick={() => take({ day: shown })}
                >
                  Take this day out
                </cf-button>
              )}
            </div>
          )}
          {canEdit && (
            <cf-message-input
              aria-label="Another day"
              placeholder="Another day, such as Setúbal"
              buttonText="Add a day"
              oncf-send={(e) => add({ place: e.message })}
            />
          )}
        </div>
      </cf-theme>
    ),
  };
});
