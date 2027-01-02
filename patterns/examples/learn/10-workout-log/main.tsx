/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Logs sets of strength training. Each exercise shows its personal record and
 * a chart of its latest sets.
 *
 * New here: two lists that are linked by a reference, a maximum over the linked
 * rows, and a chart that is made of one bar for each row.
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

interface Exercise {
  name: string;

  /** The weight in kilograms with which the person begins. */
  start: number;
}

/** One set. It refers to the row of its exercise and not to its name. */
interface WorkoutSet {
  exercise: Exercise;
  kg: number;
  reps: number;
  day: Temporal.PlainDate;
}

interface State {
  exercises: Default<Exercise[], [
    { name: "Squat"; start: 40 },
    { name: "Bench press"; start: 30 },
    { name: "Deadlift"; start: 50 },
    { name: "Overhead press"; start: 20 },
  ]>;
  sets: Default<WorkoutSet[], []>;
  selected: PerSession<Exercise | undefined>;

  /** What the person is about to log. Absent means the same as last time. */
  kg: PerSession<number | undefined>;
  reps: PerSession<number | undefined>;
}

const choose = handler<{ exercise: Exercise }, State>(({ exercise }, s) => {
  s.selected = exercise;
  s.kg = undefined;
  s.reps = undefined;
});

const setKg = handler<{ kg: number }, State>(({ kg }, s) => {
  s.kg = Math.max(0, kg);
});

const setReps = handler<{ reps: number }, State>(({ reps }, s) => {
  s.reps = Math.max(1, reps);
});

const log = handler<
  { exercise: Exercise; kg: number; reps: number },
  State
>(({ exercise, kg, reps }, s, ctx) => {
  const day = Math.floor(ctx.time / 86400);
  s.sets.push({
    exercise,
    kg,
    reps,
    day: new Temporal.PlainDate(1970, 1, 1).add({ days: day }),
  });
});

const remove = handler<{ set: WorkoutSet }, State>(({ set }, s) => {
  s.sets.remove(set);
});

const add = handler<{ name: string }, State>(({ name }, s) => {
  if (name.trim() === "") throw new Error("Enter the name of the exercise.");
  // An empty barbell weighs 20 kg.
  s.exercises.push({ name: name.trim(), start: 20 });
  s.selected = s.exercises.at(-1);
  s.kg = undefined;
  s.reps = undefined;
});

/** The heaviest weight of these sets, or the start if that is heavier. */
function record(exercise: Exercise, sets: WorkoutSet[]): number {
  return sets.reduce((most, set) => Math.max(most, set.kg), exercise.start);
}

/** The record is as high as the chart. The other bars are in proportion. */
function barStyle(kg: number, best: number): string {
  const height = Math.round(150 * kg / Math.max(1, best));
  return `width:100%;height:${height}px;border-radius:6px 6px 0 0;background-color:var(--cf-theme-color-primary);opacity:${
    kg === best ? 1 : 0.45
  }`;
}

const columnStyle =
  "flex:1;max-width:4.25rem;display:grid;justify-items:center;gap:0.25rem;font-size:0.875rem";
const mutedStyle = "margin:0;color:var(--cf-theme-color-text-muted)";
const stepStyle =
  "width:2.75rem;height:2.75rem;padding:0;border:1px solid var(--cf-theme-color-border);border-radius:50%;font-size:1.25rem;cursor:pointer;color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-surface)";
const amountStyle =
  "min-width:5.5rem;text-align:center;font-size:1.25rem;font-weight:600";

function cardStyle(chosen: boolean): string {
  const edge = chosen ? "primary" : "border";
  const fill = chosen ? "primary-soft" : "surface";
  return `display:grid;gap:0.25rem;padding:0.75rem 1rem;text-align:left;cursor:pointer;border:1px solid var(--cf-theme-color-${edge});border-radius:12px;color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-${fill})`;
}

export default pattern((s: PatternState<State>) => {
  const exercise = s.selected ?? s.exercises[0];
  // The reference in each set finds the sets of this exercise.
  const sets = s.sets.filter((set) => set.exercise === exercise);
  const last = sets.at(-1);
  const kg = s.kg ?? last?.kg ?? exercise?.start ?? 20;
  const reps = s.reps ?? last?.reps ?? 5;
  const best = exercise === undefined ? 0 : record(exercise, sets);
  return {
    best,
    sets: sets.map((set) => ({ kg: set.kg, reps: set.reps })),
    add: add(s),
    [TITLE]: "Workout log",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#c2410c", dark: "#fb923c" } }}>
        <main style="display:grid;gap:1.5rem;box-sizing:border-box;width:100%;max-width:44rem;margin:0 auto;padding:1.5rem 1rem">
          <header>
            <h1 style="margin:0 0 0.25rem;font-size:1.5rem">Workout log</h1>
            <p style={mutedStyle}>Your record in each exercise</p>
          </header>
          <section
            aria-label="Exercises"
            style="display:grid;grid-template-columns:repeat(auto-fill, minmax(9rem, 1fr));gap:0.75rem"
          >
            {s.exercises.map((row) => (
              <button
                type="button"
                aria-label={`Show ${row.name}`}
                aria-pressed={row === exercise}
                style={cardStyle(row === exercise)}
                onClick={() => choose(s)({ exercise: row })}
              >
                <span>{row.name}</span>
                <strong style="font-size:1.5rem">
                  {record(
                    row,
                    s.sets.filter((set) =>
                      set.exercise === row
                    ),
                  )} kg
                </strong>
              </button>
            ))}
          </section>
          {exercise !== undefined && (
            <section aria-label={exercise.name} style="display:grid;gap:1.5rem">
              <div
                role="group"
                aria-label="Chart of the latest sets"
                style="display:flex;align-items:flex-end;gap:0.5rem;height:200px"
              >
                <div style={columnStyle}>
                  <span>{exercise.start}</span>
                  <div style={barStyle(exercise.start, best)} />
                  <span>Start</span>
                </div>
                {sets.slice(-8).map((set) => (
                  <div style={columnStyle}>
                    <span>{set.kg}</span>
                    <div style={barStyle(set.kg, best)} />
                    <span>× {set.reps}</span>
                  </div>
                ))}
              </div>
              <p style={mutedStyle}>
                {sets.length === 0
                  ? "Log your first set to see it beside the start."
                  : "Kilograms above and repetitions below. The strongest color is your record."}
              </p>
              <div style="display:flex;flex-wrap:wrap;align-items:center;gap:1rem 2rem">
                <div style="display:flex;align-items:center;gap:0.5rem">
                  <button
                    type="button"
                    style={stepStyle}
                    aria-label="Less weight"
                    onClick={() =>
                      setKg(s)({ kg: kg - 2.5 })}
                  >
                    −
                  </button>
                  <span style={amountStyle}>
                    {kg} kg
                  </span>
                  <button
                    type="button"
                    style={stepStyle}
                    aria-label="More weight"
                    onClick={() =>
                      setKg(s)({ kg: kg + 2.5 })}
                  >
                    +
                  </button>
                </div>
                <div style="display:flex;align-items:center;gap:0.5rem">
                  <button
                    type="button"
                    style={stepStyle}
                    aria-label="Fewer reps"
                    onClick={() => setReps(s)({ reps: reps - 1 })}
                  >
                    −
                  </button>
                  <span style={amountStyle}>
                    {reps} reps
                  </span>
                  <button
                    type="button"
                    style={stepStyle}
                    aria-label="More reps"
                    onClick={() => setReps(s)({ reps: reps + 1 })}
                  >
                    +
                  </button>
                </div>
                <cf-button
                  size="lg"
                  onClick={() => log(s)({ exercise, kg, reps })}
                >
                  Log set
                </cf-button>
              </div>
              <div>
                {sets.toReversed().slice(0, 5).map((set) => (
                  <div style="display:flex;align-items:center;gap:1rem">
                    <span style={mutedStyle}>{set.day.toString()}</span>
                    <span style="flex:1">{set.kg} kg × {set.reps}</span>
                    <cf-button
                      variant="ghost"
                      onClick={() => remove(s)({ set })}
                    >
                      Remove
                    </cf-button>
                  </div>
                ))}
              </div>
            </section>
          )}
          <cf-message-input
            aria-label="Name of a new exercise"
            placeholder="Add an exercise"
            buttonText="Add"
            oncf-send={(e) => add(s)({ name: e.message })}
          />
        </main>
      </cf-theme>
    ),
  };
});
