/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A garden in which every habit of a household is a plant. It grows each time
 * that somebody keeps the habit, and it droops after three days without water.
 *
 * New here: a pattern made of other patterns. `Plant` and `Flower` are patterns
 * in files of their own, and this page uses them as elements. Values go in as
 * attributes, and a press comes back through a verb. `Join` is one more, which
 * several examples share. All the data stays here. In 27-trip-binder, each part
 * is an instance that keeps its own data.
 */

import {
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import { Join, join } from "../join.tsx";
import { nameOf, type People, type Person } from "../people.ts";
import { BLOOM, Flower, type Kind } from "./flower.tsx";
import { type Habit, Plant } from "./plant.tsx";

/** Somebody kept a habit on a day. */
interface Watering {
  habit: Habit;
  day: number;
  by: Principal;
}

interface State extends People {
  habits: Default<Habit[], [
    { name: "Walk after dinner"; kind: "sunflower"; earlier: 19 },
    { name: "Read before bed"; kind: "tulip"; earlier: 9 },
    { name: "Ten words of Spanish"; kind: "cosmos"; earlier: 15 },
    { name: "Stretch in the morning"; kind: "tulip"; earlier: 4 },
  ]>;
  waterings: Default<Watering[], []>;

  /** The seeds that this person has chosen in this tab. */
  seeds: PerSession<Default<Kind, "sunflower">>;
  tidying: PerSession<Default<boolean, false>>;
}

/** Waters a plant for today. A second press takes the water back. */
const water = handler<{ habit: Habit }, State>(
  ({ habit }, s, { issuer, utcDay }) => {
    if (!s.habits.includes(habit)) throw new Error("This plant is gone.");
    const mine = s.waterings.find((one) =>
      one.habit === habit && one.day === utcDay && one.by === issuer
    );
    if (mine !== undefined) {
      s.waterings.remove(mine);
    } else {
      s.waterings.push({ habit, day: utcDay, by: issuer });
    }
  },
);

const sow = handler<{ name: string; kind: Kind }, State>(
  ({ name, kind }, s) => {
    const text = name.trim();
    if (text === "") throw new Error("Name the habit first.");
    s.habits.push({ name: text, kind, earlier: 0 });
  },
);

/**
 * Digs up one plant and ends the tidying. The next plant moves into the gap, and
 * the second press of a double click would otherwise dig that one up too.
 */
const digUp = handler<{ habit: Habit }, State>(({ habit }, s) => {
  for (const one of s.waterings.filter((one) => one.habit === habit)) {
    s.waterings.remove(one);
  }
  s.habits.remove(habit);
  s.tidying = false;
});

const takeSeeds = handler<{ kind: Kind }, State>(({ kind }, s) => {
  s.seeds = kind;
});

const tidy = handler<void, State>((_, s) => {
  s.tidying = !s.tidying;
});

/**
 * The people behind some waterings, such as "Ada and Ben". Somebody who has not
 * joined can water too, and has no name here.
 */
function namesIn(waterings: Watering[], people: Person[]): string {
  const names: string[] = [];
  for (const one of waterings) {
    const person = people.find((p) => p.principal === one.by);
    names.push(person === undefined ? "somebody" : nameOf(person));
  }
  return names.join(" and ");
}

/** A plant that somebody has watered before droops after three dry days. */
function isThirsty(last: number | undefined, today: number): boolean {
  return last !== undefined && today - last >= 3;
}

/** The line under the title, such as "2 of 4 in bloom, 1 thirsty". */
function summarize(all: number, blooming: number, thirsty: number): string {
  const line = `${blooming} of ${all} in bloom`;
  return thirsty === 0 ? line : `${line}, ${thirsty} thirsty`;
}

function nameOfSeeds(kind: Kind): string {
  switch (kind) {
    case "sunflower":
      return "Sunflower";
    case "tulip":
      return "Tulip";
    case "cosmos":
      return "Cosmos";
  }
}

function packetStyle(chosen: boolean): string {
  const border = chosen
    ? "var(--cf-theme-color-primary)"
    : "var(--cf-theme-color-border)";
  return `display:grid;justify-items:center;gap:0.25rem;padding:0.5rem 0.25rem;border:2px solid ${border};border-radius:0.75rem;background-color:var(--cf-theme-color-surface);color:var(--cf-theme-color-text);font-family:var(--cf-theme-font-family);cursor:pointer`;
}

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const role = myRole();
  const canTend = role === "owner" || role === "writer";
  const joinHere = join(s);
  const waterPlant = water(s);
  const dig = digUp(s);
  const take = takeSeeds(s);
  const plant = sow(s);
  const kinds: Kind[] = ["sunflower", "tulip", "cosmos"];

  // After two years a garden has thousands of waterings. One loop over them is
  // enough for all plants. To look for the waterings of each plant on its own
  // would be so much work that the page is refused one day.
  const times = new Map<Habit, number>();
  const last = new Map<Habit, number>();
  for (const { habit, day } of s.waterings) {
    times.set(habit, (times.get(habit) ?? habit.earlier) + 1);
    last.set(habit, day);
  }
  const wateredToday = s.waterings.filter((one) => one.day === utcDay);
  const summary = summarize(
    s.habits.length,
    s.habits.filter((h) => (times.get(h) ?? h.earlier) >= BLOOM).length,
    s.habits.filter((h) => isThirsty(last.get(h), utcDay)).length,
  );

  return {
    habits: s.habits,
    summary,
    people: s.people.map((person) => ({ name: nameOf(person) })),
    join: joinHere,
    water: waterPlant,
    sow: plant,
    digUp: dig,
    [TITLE]: "Habit garden",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#3b7434", dark: "#9ad18b" } }}>
        <div style="box-sizing:border-box;width:100%;max-width:56rem;margin:0 auto;padding:2rem 1rem;display:grid;gap:2rem">
          <header>
            <h1 style="margin:0;font-size:1.75rem">Habit garden</h1>
            <p
              role="status"
              style="margin:0.25rem 0 0;color:var(--cf-theme-color-text-muted)"
            >
              {summary}
            </p>
          </header>
          {s.habits.length === 0 && (
            <p>The bed is empty. Each habit that you sow becomes a plant.</p>
          )}
          <ul style="margin:0;padding:0;display:grid;grid-template-columns:repeat(auto-fit,minmax(9rem,1fr));row-gap:2rem">
            {s.habits.map((habit) => {
              const today = wateredToday.filter((one) =>
                one.habit === habit
              );
              return (
                <li style="display:block">
                  <Plant
                    habit={habit}
                    times={times.get(habit) ?? habit.earlier}
                    thirsty={isThirsty(last.get(habit), utcDay)}
                    watered={today.some((one) => one.by === viewer)}
                    canWater={canTend}
                    water={waterPlant}
                    keepers={namesIn(today, s.people)}
                  />
                  {s.tidying && (
                    <div style="display:flex;justify-content:center">
                      <cf-button
                        color="danger"
                        variant="ghost"
                        size="sm"
                        aria-label={`Dig up ${habit.name}`}
                        onClick={() => dig({ habit })}
                      >
                        Dig up
                      </cf-button>
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
          <Join
            why="Join, and the others see your name under what you water."
            people={s.people}
            profile={s.profile}
            join={joinHere}
          />
          {canTend && (
            <section style="display:grid;gap:0.75rem;max-width:28rem">
              <h2 style="margin:0;font-size:1.125rem">Sow a habit</h2>
              {/* The same drawing serves on the packets, with other inputs. */}
              <div
                role="group"
                aria-label="Seeds"
                style="display:grid;grid-template-columns:repeat(3,1fr);gap:0.5rem"
              >
                {kinds.map((kind) => (
                  <button
                    type="button"
                    aria-pressed={s.seeds === kind}
                    style={packetStyle(s.seeds === kind)}
                    onClick={() => take({ kind })}
                  >
                    <Flower
                      kind={kind}
                      times={BLOOM}
                      thirsty={false}
                      width={72}
                    />
                    <span>{nameOfSeeds(kind)}</span>
                  </button>
                ))}
              </div>
              <cf-message-input
                aria-label="New habit"
                placeholder="Water the real plants"
                buttonText="Sow"
                oncf-send={(e) => plant({ name: e.message, kind: s.seeds })}
              />
            </section>
          )}
          {canTend && (
            <div>
              {
                /* For now a screen reader keeps reading the first text of a
                  cf-button. So a button whose text changes needs an aria-label. */
              }
              <cf-button
                variant="ghost"
                size="sm"
                aria-label={s.tidying ? "Done tidying" : "Tidy the bed"}
                onClick={tidy(s)}
              >
                {s.tidying ? "Done tidying" : "Tidy the bed"}
              </cf-button>
            </div>
          )}
        </div>
      </cf-theme>
    ),
  };
});
