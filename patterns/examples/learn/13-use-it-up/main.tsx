/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows what is in the fridge, and what to eat first.
 * An unused page shows example food, until somebody puts in the first.
 *
 * New here: the present hour with `time`, states that follow from the time that
 * is left, and a button that takes back the last removal. `food.ts` has the
 * starting food, and what the page says and shows for the time that is left.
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
import {
  advice,
  barStyle,
  DAY,
  dotStyle,
  HOUR,
  type StartingUsuals,
  timeLeft,
  urgencyOf,
  type Usual,
} from "./food.ts";

/** Something that is in the fridge now. */
interface Food {
  /** What it is. Many foods can refer to the same row. */
  usual: Usual;

  /** The time to eat it by, in seconds since 1970. */
  useBy: number;
}

/** What `undo` needs to know about the food that was taken out last. */
type Removal = { usual: Usual; useBy: number; eaten: boolean };

interface State {
  foods: Default<Food[], []>;
  last?: Removal;
  eaten: Default<number, 0>;
  wasted: Default<number, 0>;
  usuals: Default<Usual[], StartingUsuals>;

  /** The food whose buttons this tab shows. */
  open: PerSession<Food | undefined>;
}

/**
 * The time to eat something by. It starts with the present hour, because the
 * page counts whole hours too. So the food is over exactly when an hour begins.
 */
function useByIn(days: number, time: number): number {
  return Math.floor(time / HOUR) * HOUR + days * DAY;
}

/** Food comes in with the days that it usually keeps. */
const putIn = handler<{ usual: Usual }, State>(({ usual }, s, { time }) => {
  s.foods.push({ usual, useBy: useByIn(usual.days, time) });
});

/**
 * New food gets three days, which the buttons beside it can change. From then
 * on, its name is a button too.
 */
const putInOther = handler<{ name: string }, State>((e, s, { time }) => {
  const name = e.name.trim();
  if (name === "") throw new Error("What is it?");
  if (name.length > 40) throw new Error("Use a name that fits on a button.");
  if (!s.usuals.some((usual) => usual.name === name)) {
    s.usuals.push({ name, picture: "🥡", days: 3 });
  }
  const usual = s.usuals.find((usual) => usual.name === name);
  if (usual === undefined) return;
  s.foods.push({ usual, useBy: useByIn(usual.days, time) });
});

const select = handler<{ food: Food }, State>(({ food }, s) => {
  s.open = food;
});

/** For food whose label names another day. */
const move = handler<{ food: Food; days: number }, State>(({ food, days }) => {
  food.useBy = food.useBy + days * DAY;
});

/**
 * Takes food out, and keeps a copy of it for `undo`. The next food moves up under
 * the pointer. It has no buttons until somebody presses it, so the second press
 * of a double click does not take it out too.
 */
const takeOut = handler<{ food: Food; eaten: boolean }, State>(
  ({ food, eaten }, s) => {
    // Somebody else may have taken it out a moment ago.
    if (!s.foods.includes(food)) return;
    s.last = { usual: food.usual, useBy: food.useBy, eaten };
    if (eaten) s.eaten += 1;
    else s.wasted += 1;
    s.foods.remove(food);
    s.open = undefined;
  },
);

/** A removed row is gone, so this adds a new one with the same content. */
const undo = handler<void, State>((_, s) => {
  const last = s.last;
  if (last === undefined) return;
  s.foods.push({ usual: last.usual, useBy: last.useBy });
  if (last.eaten) s.eaten -= 1;
  else s.wasted -= 1;
  s.last = undefined;
});

export default pattern((s: PatternState<State>, { time }) => {
  // The start of the present hour. The page is computed again every hour.
  const now = time({ hours: 1 });
  const shelf = s.foods
    .toSorted((a, b) => a.useBy - b.useBy)
    .map((food) => ({
      food,
      name: food.usual.name,
      picture: food.usual.picture,
      days: food.usual.days,
      left: food.useBy - now,
    }));
  const first = shelf[0];
  const unused = first === undefined && s.last === undefined;
  return {
    shelf: shelf.map((row) => ({
      name: row.name,
      urgency: urgencyOf(row.left),
      left: timeLeft(row.left),
    })),
    unused,
    advice: first === undefined ? "" : advice(first.name, first.left),
    eaten: s.eaten,
    wasted: s.wasted,
    [TITLE]: "Use it up",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#2b7a4b", dark: "#8fd6a8" } }}>
        <div style="overflow-wrap:anywhere;grid-template-columns:minmax(0, 1fr);max-width:36rem;margin:0 auto;padding:1.5rem 1rem 3rem;display:grid;gap:1.5rem">
          <header style="display:grid;gap:0.25rem">
            <h1 style="margin:0;font-size:1rem;font-weight:600;color:var(--cf-theme-color-text-muted)">
              Use it up
            </h1>
            <p style="margin:0;font-size:1.75rem;line-height:1.2;font-weight:700">
              {first === undefined
                ? "What is in your fridge?"
                : advice(first.name, first.left)}
            </p>
            {first !== undefined && s.open === undefined && (
              <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                Press a food to take it out or to change its day.
              </p>
            )}
          </header>

          {unused && (
            <section
              aria-label="Example"
              style="display:grid;gap:1rem;padding:1rem;border:1px dashed var(--cf-theme-color-border);border-radius:1rem"
            >
              <p style="margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted)">
                An example. It goes away when you put something in.
              </p>
              {[
                { name: "🍲 Leftovers", left: 9 * HOUR },
                { name: "🍓 Strawberries", left: 2 * DAY },
                { name: "🥛 Milk", left: 5 * DAY },
              ].map((food) => (
                <div style="display:flex;align-items:center;gap:0.5rem">
                  <span style="flex:1">{food.name}</span>
                  <span style="font-size:0.875rem">{timeLeft(food.left)}</span>
                  <span style={dotStyle(food.left)} />
                </div>
              ))}
            </section>
          )}

          {shelf.map((row) => (
            <article
              aria-label={row.name}
              style="display:grid;gap:0.5rem"
            >
              <button
                type="button"
                aria-label={`Change ${row.name}`}
                aria-expanded={row.food === s.open}
                style="display:flex;align-items:center;gap:0.75rem;padding:0;border:0;background:transparent;color:inherit;font-family:inherit;font-size:1rem;text-align:left;cursor:pointer"
                onClick={() => select(s)({ food: row.food })}
              >
                <span aria-hidden="true" style="font-size:2rem;line-height:1">
                  {row.picture}
                </span>
                <span style="flex:1;min-width:0;display:grid;gap:0.25rem">
                  <span style="display:flex;justify-content:space-between;gap:0.5rem">
                    <strong>{row.name}</strong>
                    <span style="font-size:0.875rem;white-space:nowrap">
                      {timeLeft(row.left)}
                    </span>
                  </span>
                  <span style="display:block;height:0.375rem;border-radius:1rem;overflow:hidden;background-color:var(--cf-theme-color-border)">
                    <span style={barStyle(row.left, row.days)} />
                  </span>
                </span>
              </button>
              {row.food === s.open && (
                <div style="display:flex;flex-wrap:wrap;justify-content:flex-end;gap:0.25rem">
                  <cf-button
                    color="neutral"
                    variant="ghost"
                    aria-label={`One day less for ${row.name}`}
                    onClick={() =>
                      move(s)({ food: row.food, days: -1 })}
                  >
                    −1 day
                  </cf-button>
                  <cf-button
                    color="neutral"
                    variant="ghost"
                    aria-label={`One day more for ${row.name}`}
                    onClick={() => move(s)({ food: row.food, days: 1 })}
                  >
                    +1 day
                  </cf-button>
                  <cf-button
                    color="accent"
                    variant="solid"
                    aria-label={`${row.name}: eaten`}
                    onClick={() => takeOut(s)({ food: row.food, eaten: true })}
                  >
                    Eaten
                  </cf-button>
                  <cf-button
                    color="neutral"
                    variant="outline"
                    aria-label={`${row.name}: thrown away`}
                    onClick={() => takeOut(s)({ food: row.food, eaten: false })}
                  >
                    Thrown away
                  </cf-button>
                </div>
              )}
            </article>
          ))}

          {s.last !== undefined && (
            <div
              role="status"
              style="display:flex;align-items:center;gap:1rem;padding:0.5rem 1rem;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem"
            >
              <span style="flex:1;display:grid">
                <span>
                  {s.last.usual.name} {s.last.eaten ? "eaten" : "thrown away"}.
                </span>
                <span style="font-size:0.875rem;color:var(--cf-theme-color-text-muted)">
                  So far {s.eaten} eaten, {s.wasted} thrown away
                </span>
              </span>
              <cf-button color="accent" variant="ghost" onClick={undo(s)}>
                Undo
              </cf-button>
            </div>
          )}

          <section aria-label="Put in" style="display:grid;gap:0.75rem">
            <h2 style="margin:0;font-size:1rem">Put in</h2>
            <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
              {s.usuals.map((usual) => (
                <cf-button
                  color="neutral"
                  variant="outline"
                  aria-label={`Put in ${usual.name}`}
                  onClick={() => putIn(s)({ usual })}
                >
                  {usual.picture} {usual.name}
                </cf-button>
              ))}
            </div>
            <cf-message-input
              aria-label="Something else"
              placeholder="Something else"
              buttonText="Put in"
              oncf-send={(e) => putInOther(s)({ name: e.message })}
            />
          </section>
        </div>
      </cf-theme>
    ),
  };
});
