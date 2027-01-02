/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Several people cook one recipe, each on their own phone, and see live who is
 * at which step.
 *
 * New here: `Presence`, a value that each open page shows to the others and
 * that is never stored, and `present`, which lists those values.
 */

import {
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  type Presence,
  present,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../join.tsx";
import { type People } from "../people.ts";

/** One step of the recipe. Whether it is done is stored for everybody. */
interface Step {
  title: string;
  detail: string;
  done: boolean;
}

/** What the page of one cook shows to the pages of the others. */
interface Place {
  /** The row of the recipe, from 0. */
  row: number;

  /**
   * The name that the cook joined with, which everybody may read. The page of the
   * cook sends it, so somebody who writes a page of their own can send another
   * name. For now there is no better way: if the handler or the view looks the name
   * up in `people`, no page shows the mark.
   */
  name: string;
}

interface Kitchen extends People {
  steps: Default<Step[], [
    {
      title: "Salt the cabbage";
      detail:
        "Chop half a cabbage finely, toss it with a teaspoon of salt, and squeeze it dry after 15 minutes.";
      done: true;
    },
    {
      title: "Knead the dough";
      detail:
        "300 g flour and 160 ml warm water. Knead for 8 minutes, then cover it and let it rest.";
      done: false;
    },
    {
      title: "Mix the filling";
      detail:
        "Mushrooms, ginger, spring onions, soy sauce and sesame oil. Stir in the cabbage last.";
      done: false;
    },
    {
      title: "Stir the dipping sauce";
      detail:
        "Three parts soy sauce, two parts black vinegar, one part chili oil.";
      done: false;
    },
    {
      title: "Roll the wrappers";
      detail:
        "Cut the dough into 40 pieces. Roll them thin at the edge and a little thicker in the middle.";
      done: false;
    },
    {
      title: "Fold the dumplings";
      detail:
        "A teaspoon of filling in each. Wet the edge, pleat it and press it shut.";
      done: false;
    },
    {
      title: "Fry and steam";
      detail:
        "Two minutes in hot oil, then a splash of water and the lid on for six minutes.";
      done: false;
    },
  ]>;

  /**
   * Every open page has its own value, and every page can read all of them.
   * The value is gone when its page is closed. Nothing is stored.
   *
   * For now a page that opens later can miss the cooks who are already there.
   * It shows each of them from their next step on.
   */
  place: Presence<Place>;

  /** The step that this page shows in full. */
  open: PerSession<Step | undefined>;
}

/** Writes nothing that is stored, so the page does this without the server. */
const take = handler<{ step: Step; row: number; name: string }, Kitchen>(
  ({ step, row, name }, s) => {
    s.open = step;
    // Somebody who has not joined can read the recipe, and has no mark.
    if (name !== "") s.place = { row, name };
  },
);

/** `undefined` takes the cook's mark off the other pages. */
const stepAway = handler<void, Kitchen>((_, s) => {
  s.open = undefined;
  s.place = undefined;
});

/**
 * The cook's mark stays until they take another step or step away. A handler
 * that also cleared `place` here would not work yet: the browser drops the live
 * value of a handler that changes something stored.
 */
const finish = handler<{ step: Step }, Kitchen>(({ step }) => {
  step.done = true;
});

const reopen = handler<{ step: Step }, Kitchen>(({ step }) => {
  step.done = false;
});

const nextBatch = handler<void, Kitchen>((_, s) => {
  // A second cook may press when the next batch has begun already.
  if (s.steps.some((step) => !step.done)) return;
  for (const step of s.steps) step.done = false;
});

/** Height of a row of the recipe, in rem. The marks of the cooks need it. */
const ROW = 3.25;

/** Puts a cook's mark on their row, and each person in a column of their own. */
function markStyle(row: number, person: number, own: boolean): string {
  const ring = own ? "accent" : "border";
  return `position:absolute;top:0.5rem;right:${person % 4 * 2.5}rem;` +
    `transform:translateY(${row * ROW}rem);transition:transform 0.4s;` +
    `border:2px solid var(--cf-theme-color-${ring});border-radius:50%`;
}

function stepStyle(done: boolean): string {
  return done
    ? "color:var(--cf-theme-color-text-muted);text-decoration:line-through"
    : "font-weight:600";
}

export default pattern((s: PatternState<Kitchen>, { viewer }) => {
  const role = myRole();
  const canCook = role === "owner" || role === "writer";
  const me = s.people.find((p) => p.principal === viewer);
  const name = me === undefined ? "" : me.name;
  const left = s.steps.filter((step) => !step.done).length;
  const open = s.open;

  // One entry for each open page of each person, this page included.
  const cooks = present(s.place);

  const joinHere = join(s);
  const go = take(s);
  const done = finish(s);
  const again = reopen(s);
  return {
    left,
    join: joinHere,
    finish: done,
    reopen: again,
    nextBatch: nextBatch(s),
    [TITLE]: "Dumplings together",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#a8401f", dark: "#f2a07b" } }}>
        <div style="display:grid;gap:1.25rem;max-width:36rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <header style="display:grid;gap:0.5rem">
            <h1 style="margin:0;font-size:1.75rem;line-height:1.2">
              Dumplings together
            </h1>
            <div style="display:flex;flex-wrap:wrap;gap:0.25rem;color:var(--cf-theme-color-accent)">
              {s.steps.map((step) => (
                <svg
                  viewBox="0 0 48 32"
                  width="42"
                  height="28"
                  aria-hidden="true"
                >
                  <path
                    d="M4 26 C4 12 14 5 24 5 C34 5 44 12 44 26 Q24 31 4 26 Z"
                    fill="currentColor"
                    fill-opacity={step.done ? 0.9 : 0.08}
                    stroke="currentColor"
                    stroke-width="2"
                    stroke-linejoin="round"
                  />
                  <path
                    d="M13 12 L15 17 M20 8 L21 14 M28 8 L27 14 M35 12 L33 17"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="2"
                    stroke-linecap="round"
                  />
                </svg>
              ))}
            </div>
            <p role="status" style="margin:0">
              {left === 0
                ? "Everything is done. Sit down and eat."
                : left === 1
                ? "One more step."
                : `${left} steps to go.`}
            </p>
          </header>

          <Join
            why="Who is cooking? Join, and the others see your name at your step."
            people={s.people}
            profile={s.profile}
            join={joinHere}
          />

          <section
            aria-label="Your step"
            style="display:grid;gap:0.75rem;align-items:center;min-height:11rem;box-sizing:border-box;padding:1.25rem;border-radius:1rem;background-color:var(--cf-theme-color-accent-soft)"
          >
            {open === undefined
              ? (
                <p style="margin:0;text-align:center">
                  {me !== undefined
                    ? "Choose a step to cook. The others see where you are."
                    : "Choose a step to read it."}
                </p>
              )
              : (
                <div style="display:grid;gap:0.75rem">
                  <h2 style="margin:0;font-size:1.375rem">{open.title}</h2>
                  <p style="margin:0;font-size:1.125rem;line-height:1.5">
                    {open.detail}
                  </p>
                  <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                    {canCook && !open.done && (
                      <cf-button
                        color="primary"
                        variant="solid"
                        size="lg"
                        onClick={() => done({ step: open })}
                      >
                        This is done
                      </cf-button>
                    )}
                    <cf-button variant="ghost" size="lg" onClick={stepAway(s)}>
                      Step away
                    </cf-button>
                    {
                      /* Last, or a second quick press on "This is done" would hit
                        this button and take the first one back. */
                    }
                    {canCook && open.done && (
                      <cf-button
                        size="lg"
                        onClick={() => again({ step: open })}
                      >
                        Not done yet
                      </cf-button>
                    )}
                  </div>
                </div>
              )}
          </section>

          <div style="position:relative">
            <ol style="display:grid;margin:0;padding:0">
              {s.steps.map((step) => (
                <li style="display:block">
                  <button
                    type="button"
                    aria-label={step.done ? `${step.title}, done` : step.title}
                    style={`display:flex;align-items:center;gap:0.75rem;width:100%;height:${ROW}rem;padding:0;border:0;border-radius:0;border-bottom:1px solid var(--cf-theme-color-border-muted);background-color:transparent;color:var(--cf-theme-color-text);font-family:var(--cf-theme-font-family);font-size:1rem;text-align:left;cursor:pointer`}
                    onClick={() =>
                      go({ step, row: s.steps.indexOf(step), name })}
                  >
                    <span style="display:grid;place-items:center;flex:0 0 1.75rem;height:1.75rem;border-radius:50%;background-color:var(--cf-theme-color-accent-soft);font-size:0.875rem">
                      {step.done ? "✓" : s.steps.indexOf(step) + 1}
                    </span>
                    <span style={stepStyle(step.done)}>{step.title}</span>
                  </button>
                </li>
              ))}
            </ol>
            {
              /* The marks are a list of their own, laid over the rows. For now a
                press is refused if the page computes one value from live
                entries and another one from stored rows, outside of a list. */
            }
            {cooks.map((cook) => (
              <div
                role="note"
                aria-label={`${cook.value.name}, step ${cook.value.row + 1}`}
                title={cook.value.name}
                style={markStyle(
                  cook.value.row,
                  cooks.findIndex((c) => c.principal === cook.principal),
                  cook.own,
                )}
              >
                <cf-avatar name={cook.value.name} />
              </div>
            ))}
          </div>

          <section
            aria-label="Cooking now"
            style="display:flex;flex-wrap:wrap;gap:0.5rem"
          >
            {cooks.map((cook) => (
              <cf-chip
                label={`${
                  cook.own ? "You are" : `${cook.value.name} is`
                } at step ${cook.value.row + 1}`}
              />
            ))}
          </section>

          {left === 0 && canCook && (
            <cf-button onClick={nextBatch(s)}>Start another batch</cf-button>
          )}
        </div>
      </cf-theme>
    ),
  };
});
