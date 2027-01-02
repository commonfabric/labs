/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Plans a week of dinners. Drag a dinner onto an evening, or press Move on it
 * and then the evening. A dinner that was there already changes places with it.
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

  /** The evening it is planned for, or "Ideas" while it has none. */
  place: Evening | "Ideas";
}

interface State {
  dinners: Default<
    Dinner[],
    [
      { name: "Lentil soup"; picture: "🍲"; place: "Monday" },
      { name: "Fish tacos"; picture: "🌮"; place: "Wednesday" },
      { name: "Homemade pizza"; picture: "🍕"; place: "Friday" },
      { name: "Mushroom risotto"; picture: "🍚"; place: "Ideas" },
      { name: "Green curry"; picture: "🍛"; place: "Ideas" },
      { name: "Spaghetti with tomatoes"; picture: "🍝"; place: "Ideas" },
      { name: "Omelette and salad"; picture: "🍳"; place: "Ideas" },
      { name: "Roast chicken"; picture: "🍗"; place: "Ideas" },
      { name: "Ramen with an egg"; picture: "🍜"; place: "Ideas" },
    ]
  >;

  /** The dinner that is being moved in this tab, by dragging or by buttons. */
  moving?: PerSession<Dinner>;
}

/**
 * The kind of thing that is dragged. A place takes a drop only if its `accept`
 * names the same kind. The page shows this text beside the pointer.
 */
const DINNER = "🍽️";

/**
 * The start of a drag and the Move button both choose the dinner. Without one,
 * nothing is being moved any more.
 */
const pickUp = handler<{ dinner?: Dinner }, State>(({ dinner }, s) => {
  s.moving = dinner;
});

/** A drop and the Put here button both end in this handler. */
const putDown = handler<{ place: Dinner["place"] }, State>(({ place }, s) => {
  const dinner = s.moving;
  if (dinner === undefined) return;
  const before = dinner.place;
  if (place !== "Ideas") {
    // The dinner that was there goes where the new one came from.
    const other = s.dinners.find((row) => row.place === place);
    if (other !== undefined) other.place = before;
  }
  dinner.place = place;
  s.moving = undefined;
});

const addIdea = handler<{ message: string }, State>(({ message }, s) => {
  const name = message.trim();
  if (name === "") throw new Error("Write the name of a dinner first.");
  s.dinners.push({ name, picture: "🍽️", place: "Ideas" });
});

const remove = handler<void, State>((_, s) => {
  if (s.moving !== undefined) s.dinners.remove(s.moving);
  s.moving = undefined;
});

const clearWeek = handler<void, State>((_, s) => {
  for (const dinner of s.dinners) dinner.place = "Ideas";
  s.moving = undefined;
});

const DAY =
  "display:flex;flex-direction:column;align-items:center;gap:0.5rem;height:100%;box-sizing:border-box;padding:0.75rem 0.375rem;text-align:center;background-color:var(--cf-theme-color-surface);border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius)";
const PLATE =
  "display:grid;place-items:center;width:4.25rem;height:4.25rem;margin:0 auto 0.5rem;box-sizing:border-box;border-radius:50%;font-size:2.25rem;line-height:1;background-color:var(--cf-theme-color-background)";
const IDEA =
  "display:flex;align-items:center;gap:0.25rem;padding:0.25rem 0.25rem 0.25rem 0.75rem;background-color:var(--cf-theme-color-surface);border-radius:var(--cf-theme-border-radius)";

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
  const ideas = s.dinners.filter((dinner) => dinner.place === "Ideas");
  const open = evenings.length - (s.dinners.length - ideas.length);
  const moving = s.moving;
  const pick = pickUp(s);
  const put = putDown(s);
  return {
    ideas,
    week: evenings.map((evening) => ({
      evening,
      dinner: s.dinners.find((row) => row.place === evening)?.name,
    })),
    pickUp: pick,
    putDown: put,
    addIdea: addIdea(s),
    remove: remove(s),
    clearWeek: clearWeek(s),
    [TITLE]: "Dinners this week",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#b4461f", dark: "#f0a07c" } }}>
        <main style="display:grid;gap:1.5rem;max-width:76rem;margin:0 auto;padding:1.5rem 1rem">
          <header style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.5rem 1rem">
            <div style="display:grid;gap:0.25rem">
              <h1 style="margin:0;font-size:1.5rem">Dinners this week</h1>
              <p
                role="status"
                style="margin:0;color:var(--cf-theme-color-text-muted)"
              >
                {moving === undefined
                  ? progress(open)
                  : `Where should ${moving.name} go?`}
              </p>
            </div>
            {open < evenings.length && moving === undefined && (
              <cf-button variant="ghost" onClick={clearWeek(s)}>
                Clear the week
              </cf-button>
            )}
          </header>

          <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
            {evenings.map((evening) => {
              const dinner = s.dinners.find((row) =>
                row.place === evening
              );
              return (
                <cf-drop-zone
                  accept={DINNER}
                  oncf-drop={() => put({ place: evening })}
                  style="flex:1 1 6.25rem;border-radius:var(--cf-theme-border-radius)"
                >
                  <section style={DAY}>
                    <h2 style="margin:0;font-size:0.85rem;color:var(--cf-theme-color-primary)">
                      {evening}
                    </h2>
                    {dinner === undefined
                      ? (
                        <div style="color:var(--cf-theme-color-text-muted);font-size:0.875rem">
                          <div
                            style={`${PLATE};border:2px dashed var(--cf-theme-color-border)`}
                          />
                          Nothing yet
                        </div>
                      )
                      : (
                        <cf-drag-source
                          $cell={dinner}
                          oncf-drag-start={() => pick({ dinner })}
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
                          <div style="font-size:0.9rem;font-weight:600;line-height:1.25">
                            {dinner.name}
                          </div>
                        </cf-drag-source>
                      )}
                    <div style="margin-top:auto;min-height:2.25rem">
                      {moving !== undefined && moving !== dinner
                        ? (
                          <cf-button
                            size="md"
                            variant="solid"
                            color="primary"
                            aria-label={dinner === undefined
                              ? `Put here, ${evening}`
                              : `Swap with ${dinner.name}, ${evening}`}
                            onClick={() => put({ place: evening })}
                          >
                            {dinner === undefined ? "Put here" : "Swap"}
                          </cf-button>
                        )
                        : dinner !== undefined && (
                          <cf-button
                            size="md"
                            variant="ghost"
                            aria-label={`Move ${dinner.name}`}
                            aria-pressed={moving === dinner}
                            onClick={() =>
                              pick({
                                dinner: moving === dinner ? undefined : dinner,
                              })}
                          >
                            {moving === dinner ? "Cancel" : "Move"}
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
            oncf-drop={() => put({ place: "Ideas" })}
            style="border-radius:var(--cf-theme-border-radius)"
          >
            <section style="display:grid;gap:0.75rem;padding:0.5rem 0">
              <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0.25rem 0.75rem;min-height:2.5rem">
                <h2 style="margin:0;font-size:1.1rem">Ideas</h2>
                {moving === undefined
                  ? (
                    <span style="color:var(--cf-theme-color-text-muted);font-size:0.875rem">
                      Drag one onto an evening, or press Move.
                    </span>
                  )
                  : (
                    <div style="display:flex;gap:0.5rem">
                      {moving.place !== "Ideas" && (
                        <cf-button
                          size="md"
                          variant="solid"
                          color="primary"
                          onClick={() => put({ place: "Ideas" })}
                        >
                          Put back here
                        </cf-button>
                      )}
                      <cf-button
                        size="md"
                        variant="ghost"
                        color="danger"
                        aria-label={`Delete ${moving.name}`}
                        onClick={remove(s)}
                      >
                        Delete {moving.name}
                      </cf-button>
                    </div>
                  )}
              </div>
              <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                {ideas.map((dinner) => (
                  <div
                    style={`${IDEA};border:1px solid ${
                      outline(moving === dinner)
                    }`}
                  >
                    <cf-drag-source
                      $cell={dinner}
                      oncf-drag-start={() => pick({ dinner })}
                      type={DINNER}
                      style="user-select:none"
                    >
                      {dinner.picture} {dinner.name}
                    </cf-drag-source>
                    <cf-button
                      size="md"
                      variant="ghost"
                      aria-label={`Move ${dinner.name}`}
                      aria-pressed={moving === dinner}
                      onClick={() =>
                        pick({
                          dinner: moving === dinner ? undefined : dinner,
                        })}
                    >
                      {moving === dinner ? "Cancel" : "Move"}
                    </cf-button>
                  </div>
                ))}
              </div>
              <cf-message-input
                aria-label="Name of a dinner"
                placeholder="Another dinner you like"
                buttonText="Add"
                oncf-send={addIdea(s)}
              />
            </section>
          </cf-drop-zone>
        </main>
      </cf-theme>
    ),
  };
});
