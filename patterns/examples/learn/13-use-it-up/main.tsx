/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows what is in the fridge, and what to eat first.
 * An unused page shows example food, until somebody puts in the first.
 *
 * New here: the present hour with `time`, states that follow from the time that
 * is left, and a button that takes back the last removal.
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

/** Something that people buy again and again. */
interface Usual {
  name: string;
  picture: string;

  /** How many days it usually keeps. */
  days: number;
}

/** Something that is in the fridge now. */
interface Food {
  name: string;
  picture: string;
  days: number;

  /** The time to eat it by, in seconds since 1970. */
  useBy: number;
}

/** What `undo` needs to know about the food that was taken out last. */
type Removal = {
  name: string;
  picture: string;
  days: number;
  useBy: number;
  eaten: boolean;
};

interface State {
  foods: Default<Food[], []>;
  last?: Removal;
  eaten: Default<number, 0>;
  wasted: Default<number, 0>;
  usuals: Default<Usual[], [
    { name: "Milk"; picture: "🥛"; days: 7 },
    { name: "Spinach"; picture: "🥬"; days: 4 },
    { name: "Strawberries"; picture: "🍓"; days: 3 },
    { name: "Chicken"; picture: "🍗"; days: 2 },
    { name: "Fish"; picture: "🐟"; days: 1 },
    { name: "Leftovers"; picture: "🍲"; days: 3 },
    { name: "Avocado"; picture: "🥑"; days: 4 },
    { name: "Tomatoes"; picture: "🍅"; days: 6 },
    { name: "Cheese"; picture: "🧀"; days: 14 },
    { name: "Eggs"; picture: "🥚"; days: 21 },
  ]>;

  // What this tab has typed into the field for other food.
  name: PerSession<Default<string, "">>;
}

const HOUR = 3600;
const DAY = 86400;

type Urgency = "over" | "today" | "soon" | "fine";

/**
 * The state of food that has this many seconds left. The page counts from the
 * start of the present hour, so food that keeps one day can have 25 hours left.
 */
function urgencyOf(seconds: number): Urgency {
  if (seconds < 0) return "over";
  if (seconds < DAY + HOUR) return "today";
  if (seconds < 3 * DAY + HOUR) return "soon";
  return "fine";
}

/** Such as "16 hours left" or "3 days left". */
function timeLeft(seconds: number): string {
  const distance = Math.abs(seconds);
  const inHours = distance < 2 * DAY;
  const count = Math.max(1, Math.round(distance / (inHours ? HOUR : DAY)));
  const unit = `${inHours ? "hour" : "day"}${count === 1 ? "" : "s"}`;
  return seconds < 0 ? `${count} ${unit} over` : `${count} ${unit} left`;
}

function color(seconds: number): string {
  switch (urgencyOf(seconds)) {
    case "over":
    case "today":
      return "var(--cf-theme-color-error)";
    case "soon":
      return "var(--cf-theme-color-warning)";
    case "fine":
      return "var(--cf-theme-color-success)";
  }
}

/** A bar that is full on the first day and empty when the time is over. */
function barStyle(seconds: number, days: number): string {
  const share = Math.max(0.04, Math.min(1, seconds / (days * DAY)));
  return `height:100%;border-radius:inherit;width:${
    share * 100
  }%;background-color:${color(seconds)}`;
}

function dotStyle(seconds: number): string {
  return `width:0.75rem;height:0.75rem;border-radius:50%;background-color:${
    color(seconds)
  }`;
}

/** The advice at the top, for the food with the least time. */
function advice(name: string, seconds: number): string {
  switch (urgencyOf(seconds)) {
    case "over":
      return `Look and smell first: ${name}`;
    case "today":
      return `Eat today: ${name}`;
    case "soon":
      return `Eat next: ${name}`;
    case "fine":
      return "Nothing is urgent";
  }
}

/** Food comes in with the days that it usually keeps. */
const putIn = handler<{ usual: Usual }, State>(({ usual }, s, { time }) => {
  s.foods.push({
    name: usual.name,
    picture: usual.picture,
    days: usual.days,
    useBy: time + usual.days * DAY,
  });
});

const typeName = handler<{ value: string }, State>((e, s) => {
  s.name = e.value;
});

/**
 * Other food gets three days, which the buttons beside it can change. From then
 * on, its name is a button too.
 */
const putInOther = handler<void, State>((_, s, { time }) => {
  const name = s.name.trim();
  if (name === "") throw new Error("What is it?");
  s.foods.push({ name, picture: "🥡", days: 3, useBy: time + 3 * DAY });
  if (s.usuals.find((usual) => usual.name === name) === undefined) {
    s.usuals.push({ name, picture: "🥡", days: 3 });
  }
  s.name = "";
});

/** For food whose label names another day. */
const move = handler<{ food: Food; days: number }, State>(({ food, days }) => {
  food.useBy = food.useBy + days * DAY;
});

/** Takes food out, and keeps a copy of it for `undo`. */
const takeOut = handler<{ food: Food; eaten: boolean }, State>(
  ({ food, eaten }, s) => {
    // Somebody else may have taken it out a moment ago.
    if (!s.foods.includes(food)) return;
    s.last = {
      name: food.name,
      picture: food.picture,
      days: food.days,
      useBy: food.useBy,
      eaten,
    };
    if (eaten) s.eaten += 1;
    else s.wasted += 1;
    s.foods.remove(food);
  },
);

/** A removed row is gone, so this adds a new one with the same content. */
const undo = handler<void, State>((_, s) => {
  const last = s.last;
  if (last === undefined) return;
  s.foods.push({
    name: last.name,
    picture: last.picture,
    days: last.days,
    useBy: last.useBy,
  });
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
      name: food.name,
      picture: food.picture,
      days: food.days,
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
        <main style="max-width:36rem;margin:0 auto;padding:1.5rem 1rem 3rem;display:grid;gap:1.5rem">
          <header style="display:grid;gap:0.25rem">
            <h1 style="margin:0;font-size:1rem;font-weight:600;color:var(--cf-theme-color-text-muted)">
              Use it up
            </h1>
            <p style="margin:0;font-size:1.75rem;line-height:1.2;font-weight:700">
              {first === undefined
                ? "What is in your fridge?"
                : advice(first.name, first.left)}
            </p>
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
              style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem 1rem"
            >
              <div style="flex:1 1 11rem;min-width:0;display:flex;align-items:center;gap:0.75rem">
                <span aria-hidden="true" style="font-size:2rem;line-height:1">
                  {row.picture}
                </span>
                <div style="flex:1;min-width:0;display:grid;gap:0.25rem">
                  <div style="display:flex;justify-content:space-between;gap:0.5rem">
                    <strong>{row.name}</strong>
                    <span style="font-size:0.875rem">
                      {timeLeft(row.left)}
                    </span>
                  </div>
                  <div style="height:0.375rem;border-radius:1rem;overflow:hidden;background-color:var(--cf-theme-color-border)">
                    <div style={barStyle(row.left, row.days)} />
                  </div>
                </div>
              </div>
              <div style="display:flex;gap:0.25rem">
                <cf-button
                  color="neutral"
                  variant="ghost"
                  aria-label={`One day less for ${row.name}`}
                  onClick={() => move(s)({ food: row.food, days: -1 })}
                >
                  −1 day
                </cf-button>
                <cf-button
                  color="neutral"
                  variant="ghost"
                  aria-label={`One day more for ${row.name}`}
                  onClick={() =>
                    move(s)({ food: row.food, days: 1 })}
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
            </article>
          ))}

          {s.last !== undefined && (
            <div
              role="status"
              style="display:flex;align-items:center;gap:1rem;padding:0.5rem 1rem;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem"
            >
              <span style="flex:1;display:grid">
                <span>
                  {s.last.name} {s.last.eaten ? "eaten" : "thrown away"}.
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
            <form
              role="form"
              aria-label="Put in something else"
              onSubmit={putInOther(s)}
              style="display:flex;gap:0.5rem"
            >
              <input
                aria-label="Something else"
                placeholder="Something else"
                value={s.name}
                onInput={typeName(s)}
                style="flex:1;min-width:0"
              />
              <button type="submit">Put in</button>
            </form>
          </section>
        </main>
      </cf-theme>
    ),
  };
});
