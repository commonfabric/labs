/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Plans a week of dinners. Drag a dinner onto an evening, or press Move on it
 * and then the button of the evening. A dinner that was there already changes
 * places with it.
 *
 * New here: an element that can be dragged, a place where it can be dropped,
 * and buttons that do the same for people who do not drag.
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

type Evening =
  | "Monday"
  | "Tuesday"
  | "Wednesday"
  | "Thursday"
  | "Friday"
  | "Saturday"
  | "Sunday";

interface Dinner {
  name: string;
  picture: string;

  /** The evening it is planned for, if any. */
  evening?: Evening;
}

interface State {
  dinners: Default<Dinner[], [
    { name: "Lentil soup"; picture: "🍲"; evening: "Monday" },
    { name: "Fish tacos"; picture: "🌮"; evening: "Wednesday" },
    { name: "Homemade pizza"; picture: "🍕"; evening: "Friday" },
    { name: "Mushroom risotto"; picture: "🍚" },
    { name: "Green curry"; picture: "🍛" },
    { name: "Spaghetti with tomatoes"; picture: "🍝" },
    { name: "Omelette and salad"; picture: "🍳" },
    { name: "Roast chicken"; picture: "🍗" },
    { name: "Ramen with an egg"; picture: "🍜" },
  ]>;

  /** The dinner whose Move button was pressed in this tab. */
  moving?: PerSession<Dinner>;
}

/**
 * The kind of thing that is dragged. A place takes a drop only if its `accept`
 * names the same kind. The page shows this text beside the pointer.
 */
const DINNER = "🍽️";

/**
 * A drop and the buttons both end here, so they follow the same rules. Without
 * an evening, the dinner leaves the week.
 */
const plan = handler<{ dinner: Dinner; evening?: Evening }, State>(
  ({ dinner, evening }, s) => {
    if (evening !== undefined) {
      // The dinner that was there goes where the new one came from.
      const other = s.dinners.find((row) => row.evening === evening);
      if (other !== undefined) other.evening = dinner.evening;
    }
    dinner.evening = evening;
    s.moving = undefined;
  },
);

/** The Move button sends its dinner, and Cancel sends none. */
const choose = handler<{ dinner?: Dinner }, State>(({ dinner }, s) => {
  s.moving = dinner;
});

const add = handler<{ message: string }, State>(({ message }, s) => {
  const name = message.trim();
  if (name === "") throw new Error("Write the name of a dinner first.");
  s.dinners.push({ name, picture: "🍽️" });
});

const remove = handler<{ dinner: Dinner }, State>(({ dinner }, s) => {
  s.dinners.remove(dinner);
  s.moving = undefined;
});

const clearWeek = handler<void, State>((_, s) => {
  for (const dinner of s.dinners) dinner.evening = undefined;
  s.moving = undefined;
});

const DAY =
  "display:flex;flex-direction:column;align-items:center;gap:0.5rem;height:100%;box-sizing:border-box;padding:0.75rem 0.375rem;text-align:center;background-color:var(--cf-theme-color-surface);border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius)";
const PLATE =
  "display:grid;place-items:center;width:4.25rem;height:4.25rem;margin:0 auto 0.5rem;box-sizing:border-box;border-radius:50%;font-size:2.25rem;line-height:1;background-color:var(--cf-theme-color-background)";
const CHIP =
  "display:flex;align-items:center;gap:0.25rem;box-sizing:border-box;max-width:100%;padding:0.25rem 0.25rem 0.25rem 0.75rem;background-color:var(--cf-theme-color-surface);border-radius:var(--cf-theme-border-radius)";
const MUTED = "color:var(--cf-theme-color-text-muted);font-size:0.875rem";

/** The color around a dinner, stronger while it is being moved. */
function outline(chosen: boolean): string {
  return chosen
    ? "var(--cf-theme-color-primary)"
    : "var(--cf-theme-color-border)";
}

function progress(open: number): string {
  if (open === 0) return "Every evening has a dinner.";
  if (open === 1) return "One evening is still open.";
  return `${open} evenings are still open.`;
}

export default pattern((s: PatternState<State>) => {
  const evenings: Evening[] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
  ];
  const open = evenings.length -
    s.dinners.filter((dinner) => dinner.evening !== undefined).length;
  const moving = s.moving;
  const put = plan(s);
  const pick = choose(s);
  return {
    dinners: s.dinners,
    plan: put,
    add: add(s),
    clearWeek: clearWeek(s),
    [TITLE]: "Dinners this week",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#b4461f", dark: "#f0a07c" } }}>
        <main style="display:grid;gap:1rem;max-width:76rem;margin:0 auto;padding:1rem">
          <header style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.5rem 1rem;min-height:3.75rem">
            <div style="display:grid;gap:0.25rem">
              <h1 style="margin:0;font-size:1.5rem">Dinners this week</h1>
              <p role="status" style={`margin:0;${MUTED}`}>{progress(open)}</p>
            </div>
            {open < evenings.length && (
              <cf-button variant="ghost" onClick={clearWeek(s)}>
                Clear the week
              </cf-button>
            )}
          </header>

          <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
            {evenings.map((evening) => {
              const dinner = s.dinners.find((row) =>
                row.evening === evening
              );
              return (
                // `e.sourceCell` is the row that was dropped.
                <cf-drop-zone
                  accept={DINNER}
                  oncf-drop={(e) => put({ dinner: e.sourceCell, evening })}
                  style="flex:1 1 6.25rem;border-radius:var(--cf-theme-border-radius)"
                >
                  <section style={DAY}>
                    <h2 style="margin:0;font-size:0.85rem;color:var(--cf-theme-color-primary)">
                      {evening}
                    </h2>
                    {dinner === undefined
                      ? (
                        <div style={MUTED}>
                          <div
                            style={`${PLATE};border:2px dashed var(--cf-theme-color-border)`}
                          />
                          Nothing yet
                        </div>
                      )
                      : (
                        // `$cell` names the row that a drag carries. The list
                        // below shows it too. Without that, the page would
                        // refuse to drop a row that comes from `find`.
                        <cf-drag-source
                          $cell={dinner}
                          type={DINNER}
                          style="user-select:none"
                        >
                          <div
                            aria-hidden="true"
                            style={`${PLATE};border:2px solid ${
                              outline(moving === dinner)
                            }`}
                          >
                            {dinner.picture}
                          </div>
                          <div style="font-size:0.9rem;font-weight:600;line-height:1.25;overflow-wrap:anywhere">
                            {dinner.name}
                          </div>
                        </cf-drag-source>
                      )}
                    <div style="margin-top:auto;min-height:2.25rem">
                      {moving !== undefined && moving !== dinner && (
                        <cf-button
                          aria-label={dinner === undefined
                            ? `Put here, ${evening}`
                            : `Swap with ${dinner.name}, ${evening}`}
                          onClick={() => put({ dinner: moving, evening })}
                        >
                          {dinner === undefined ? "Put here" : "Swap"}
                        </cf-button>
                      )}
                    </div>
                  </section>
                </cf-drop-zone>
              );
            })}
          </div>

          <cf-drop-zone
            accept={DINNER}
            oncf-drop={(e) => put({ dinner: e.sourceCell })}
            style="border-radius:var(--cf-theme-border-radius)"
          >
            <section style="display:grid;gap:0.75rem;padding:0.5rem 0">
              <h2 style="margin:0;font-size:1.1rem">Dinners you like</h2>
              <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem;min-height:2.25rem">
                <p role="status" style="margin:0;overflow-wrap:anywhere">
                  {moving === undefined
                    ? "Drag one onto an evening, or press Move."
                    : `Where should ${moving.name} go?`}
                </p>
                {moving?.evening !== undefined && (
                  <cf-button onClick={() => put({ dinner: moving })}>
                    Take it off the week
                  </cf-button>
                )}
                {moving !== undefined && (
                  <cf-button
                    variant="ghost"
                    onClick={() => remove(s)({ dinner: moving })}
                  >
                    Delete it
                  </cf-button>
                )}
                {moving !== undefined && (
                  <cf-button
                    variant="ghost"
                    onClick={() => pick({})}
                  >
                    Cancel
                  </cf-button>
                )}
              </div>
              <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                {s.dinners.map((dinner) => (
                  <div
                    style={`${CHIP};border:1px solid ${
                      outline(moving === dinner)
                    }`}
                  >
                    <cf-drag-source
                      $cell={dinner}
                      type={DINNER}
                      style="user-select:none;min-width:0;overflow-wrap:anywhere"
                    >
                      {dinner.picture} {dinner.name}{" "}
                      <span style={MUTED}>{dinner.evening}</span>
                    </cf-drag-source>
                    <cf-button
                      variant="ghost"
                      aria-label={`Move ${dinner.name}`}
                      onClick={() => pick({ dinner })}
                    >
                      Move
                    </cf-button>
                  </div>
                ))}
              </div>
              <cf-message-input
                aria-label="Name of a dinner"
                placeholder="Another dinner you like"
                buttonText="Add"
                oncf-send={add(s)}
              />
            </section>
          </cf-drop-zone>
        </main>
      </cf-theme>
    ),
  };
});
