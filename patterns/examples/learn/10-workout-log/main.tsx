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
import {
  amountStyle,
  barStyle,
  cardStyle,
  columnStyle,
  mutedStyle,
  nameStyle,
  stepsStyle,
  stepStyle,
} from "./styles.ts";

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

  /** Whether the page shows the buttons that remove something. */
  removing: PerSession<Default<boolean, false>>;
}

/** Forgets what was meant for another exercise. */
function show(s: PatternState<State>, exercise: Exercise | undefined): void {
  s.selected = exercise;
  s.kg = undefined;
  s.reps = undefined;
  s.removing = false;
}

const choose = handler<{ exercise: Exercise }, State>(({ exercise }, s) => {
  show(s, exercise);
});

type Step = { exercise: Exercise; shown: number; by: number };

/**
 * `shown` is the number on the page. Two quick presses both send the same one,
 * so the second press has to start from the number that the first one stored.
 *
 * Without a selected exercise, older numbers were meant for another one. The
 * four lines that forget them do not call `show`, because quick presses got lost
 * in a browser when they did.
 */
const changeKg = handler<Step, State>(({ exercise, shown, by }, s) => {
  if (s.selected === undefined) {
    s.selected = exercise;
    s.kg = undefined;
    s.reps = undefined;
  }
  s.kg = Math.max(0, (s.kg ?? shown) + by);
});

const changeReps = handler<Step, State>(({ exercise, shown, by }, s) => {
  if (s.selected === undefined) {
    s.selected = exercise;
    s.kg = undefined;
    s.reps = undefined;
  }
  s.reps = Math.max(1, (s.reps ?? shown) + by);
});

/** Each press counts, because somebody may log five equal sets in a row. */
const log = handler<
  { exercise: Exercise; kg: number; reps: number },
  State
>(({ exercise, kg, reps }, s, ctx) => {
  const day = new Temporal.PlainDate(1970, 1, 1).add({ days: ctx.utcDay });
  s.sets.push({ exercise, kg, reps, day });
});

const startRemoving = handler<{ removing: boolean }, State>((e, s) => {
  s.removing = e.removing;
});

/** The buttons go away after one press, as in 07. */
const removeSet = handler<{ set: WorkoutSet }, State>(({ set }, s) => {
  s.sets.remove(set);
  s.removing = false;
});

const add = handler<{ name: string }, State>(({ name }, s) => {
  if (name.trim() === "") throw new Error("Enter the name of the exercise.");
  // An empty barbell weighs 20 kg.
  s.exercises.push({ name: name.trim(), start: 20 });
  show(s, s.exercises.at(-1));
});

/** Every set refers to this row, so the sets show the new name as well. */
const rename = handler<{ exercise: Exercise; name: string }, State>((e) => {
  if (e.name.trim() === "") throw new Error("An exercise needs a name.");
  e.exercise.name = e.name.trim();
});

/**
 * `some` says whether any row passes a test. Without this check, sets would be
 * left that belong to no exercise.
 */
const removeExercise = handler<{ exercise: Exercise }, State>((e, s) => {
  if (s.sets.some((set) => set.exercise === e.exercise)) {
    throw new Error("Remove the sets of this exercise first.");
  }
  s.exercises.remove(e.exercise);
  show(s, undefined);
});

/**
 * The heaviest weight of these sets, or the start if that is heavier. `reduce`
 * begins with the start and goes through the sets with the heaviest so far.
 */
function record(exercise: Exercise, sets: WorkoutSet[]): number {
  return sets.reduce((most, set) => Math.max(most, set.kg), exercise.start);
}

export default pattern((s: PatternState<State>) => {
  const exercise = s.selected ?? s.exercises[0];
  // The reference in each set finds the sets of this exercise.
  const sets = s.sets.filter((set) => set.exercise === exercise);
  const last = sets.at(-1);
  // If somebody else removes the selected exercise, `s.selected` is undefined,
  // and the numbers that were meant for it do not count any more.
  const chosen = s.selected !== undefined;
  const kg = (chosen ? s.kg : undefined) ?? last?.kg ?? exercise?.start ?? 20;
  const reps = (chosen ? s.reps : undefined) ?? last?.reps ?? 5;
  const best = exercise === undefined ? 0 : record(exercise, sets);
  return {
    exercises: s.exercises,
    best,
    sets: sets.map((set) => ({ kg: set.kg, reps: set.reps })),
    add: add(s),
    changeKg: changeKg(s),
    [TITLE]: "Workout log",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#c2410c", dark: "#fb923c" } }}>
        <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1.5rem;box-sizing:border-box;width:100%;max-width:44rem;margin:0 auto;padding:1.5rem 1rem">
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
            <section
              aria-label={exercise.name}
              style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1.5rem"
            >
              {
                /* A list with one member, so that each exercise has a field of
                  its own. Otherwise a name that somebody is typing stays in the
                  field when another person removes the exercise, and then goes
                  to the next one. */
              }
              {s.exercises.filter((row) => row === exercise).map((row) => (
                <input
                  aria-label="Name of this exercise"
                  style={nameStyle}
                  value={row.name}
                  onChange={(e) => rename(s)({ exercise: row, name: e.value })}
                />
              ))}
              <div
                role="group"
                aria-label="Chart of the latest sets"
                style="display:flex;align-items:flex-end;gap:0.25rem;height:200px"
              >
                <div style={columnStyle}>
                  <span>{exercise.start}</span>
                  <div style={barStyle(exercise.start, best)} />
                  <span>Start</span>
                </div>
                {sets.slice(-7).map((set) => (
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
                <div role="group" aria-label="Weight" style={stepsStyle}>
                  <span style={amountStyle}>{kg} kg</span>
                  {[-2.5, 2.5].map((by) => (
                    <button
                      type="button"
                      style={stepStyle}
                      aria-label={by < 0 ? "Less weight" : "More weight"}
                      onClick={() => changeKg(s)({ exercise, shown: kg, by })}
                    >
                      {by < 0 ? "−" : "+"}
                    </button>
                  ))}
                </div>
                <div role="group" aria-label="Repetitions" style={stepsStyle}>
                  <span style={amountStyle}>{reps} reps</span>
                  {[-1, 1].map((by) => (
                    <button
                      type="button"
                      style={stepStyle}
                      aria-label={by < 0 ? "Fewer reps" : "More reps"}
                      onClick={() =>
                        changeReps(s)({ exercise, shown: reps, by })}
                    >
                      {by < 0 ? "−" : "+"}
                    </button>
                  ))}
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
                  <div style="display:flex;align-items:center;gap:1rem;min-height:2.5rem">
                    <span style={mutedStyle}>{set.day.toString()}</span>
                    <span style="flex:1">{set.kg} kg × {set.reps}</span>
                    {s.removing && (
                      <cf-button
                        variant="outline"
                        color="neutral"
                        aria-label={`Remove ${set.kg} kg × ${set.reps}`}
                        onClick={() => removeSet(s)({ set })}
                      >
                        Remove
                      </cf-button>
                    )}
                  </div>
                ))}
                <div style="display:flex;flex-wrap:wrap;justify-content:space-between;gap:0.5rem;margin-top:0.5rem">
                  <cf-button
                    variant="ghost"
                    color="neutral"
                    aria-label={s.removing ? "Keep all" : "Remove something"}
                    onClick={() => startRemoving(s)({ removing: !s.removing })}
                  >
                    {s.removing ? "Keep all" : "Remove something"}
                  </cf-button>
                  {s.removing && (
                    <cf-button
                      variant="outline"
                      color="neutral"
                      onClick={() => removeExercise(s)({ exercise })}
                    >
                      Remove this exercise
                    </cf-button>
                  )}
                </div>
              </div>
            </section>
          )}
          <cf-message-input
            aria-label="Name of a new exercise"
            placeholder="Add an exercise"
            buttonText="Add"
            oncf-send={(e) => add(s)({ name: e.message })}
          />
        </div>
      </cf-theme>
    ),
  };
});
