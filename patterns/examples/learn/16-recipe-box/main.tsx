/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Keeps recipes as Markdown and shows the amounts for the people at the table.
 *
 * New here: a text that is shown as Markdown, functions that take a text apart,
 * and a handler that does not save over the change of another person.
 * `recipe-text.ts` reads a recipe, `drawing.ts` draws, and `starters.ts` holds
 * the first recipes.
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

import { vesselFor } from "./drawing.ts";
import {
  ingredientsFor,
  ingredientsOf,
  problemWith,
  sectionOf,
  servesOf,
  timeOf,
  titleOf,
} from "./recipe-text.ts";
import type { Starters } from "./starters.ts";

/**
 * A recipe is one text. Its title, its amounts and its steps are read from the
 * text when the page needs them, so they can never disagree with it.
 */
interface Recipe {
  text: string;
}

interface State {
  recipes: Default<Recipe[], Starters>;

  /** The text of the recipe that was thrown away last, so that it can come back. */
  thrownAway?: string;

  /** The recipe on the page. Without one, the page shows the whole box. */
  open: PerSession<Recipe | undefined>;

  /** How many people will eat, or 0 for the number in the recipe. */
  people: PerSession<Default<number, 0>>;

  /** The text in the editor. Without one, nobody is writing. */
  draft: PerSession<string | undefined>;

  /** The text with which the editor was opened. */
  before: PerSession<string | undefined>;
}

const BLANK = "# \nServes 4 · 30 minutes\n\n## Ingredients\n- \n\n## Method\n";

const openRecipe = handler<{ recipe: Recipe }, State>(({ recipe }, s) => {
  s.open = recipe;
  s.people = 0;
});

const closeRecipe = handler<void, State>((_, s) => {
  s.open = undefined;
});

/**
 * Adds to the number of people. The event holds the change and not the new
 * number, so that three quick presses count three times.
 */
const addPeople = handler<{ by: number }, State>(({ by }, s) => {
  const now = s.people === 0 ? servesOf(s.open?.text ?? "") : s.people;
  if (now + by >= 1) s.people = now + by;
});

const write = handler<{ text: string }, State>(({ text }, s) => {
  if (s.draft === undefined) s.before = text;
  s.draft = text;
});

const stopWriting = handler<void, State>((_, s) => {
  s.draft = undefined;
});

/**
 * Changes the open recipe, or adds one when none is open. The button sends no
 * text, and the handler takes the stored draft, as in 04.
 */
const save = handler<{ text?: string }, State>((e, s) => {
  // The second of two quick presses finds no draft.
  const text = e.text ?? s.draft;
  if (text === undefined) return;
  if (problemWith(text) !== "") throw new Error("The recipe is not complete.");
  const open = s.open;
  if (open === undefined) {
    s.recipes.push({ text });
    s.open = s.recipes.at(-1);
  } else if (open.text === s.before) {
    open.text = text;
  } else {
    // Saving would remove what the other person wrote. 17 shows a text that two
    // people can change at the same time.
    throw new Error("Somebody has changed this recipe. Copy your text first.");
  }
  // The next change starts from this text.
  s.before = text;
  s.people = 0;
  s.draft = undefined;
});

const removeRecipe = handler<{ recipe: Recipe }, State>(({ recipe }, s) => {
  s.thrownAway = recipe.text;
  s.recipes.remove(recipe);
  s.open = undefined;
  s.draft = undefined;
});

const putBack = handler<void, State>((_, s) => {
  if (s.thrownAway === undefined) return;
  s.recipes.push({ text: s.thrownAway });
  s.thrownAway = undefined;
});

export default pattern((s: PatternState<State>) => {
  const open = s.open;
  const text = open === undefined ? "" : open.text;
  const serves = servesOf(text);
  const people = s.people === 0 ? serves : s.people;
  // The page shows a list in Markdown that is not stored anywhere.
  const ingredients = ingredientsFor(people, text);
  const draft = s.draft ?? "";
  const problem = problemWith(draft);
  return {
    titles: s.recipes.map((recipe) => titleOf(recipe.text)),
    ingredients,
    people,
    addPeople: addPeople(s),
    save: save(s),
    [TITLE]: open === undefined ? "Recipe box" : titleOf(text),
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#a63d1c", dark: "#f2a07f" } }}>
        <div style="box-sizing:border-box;width:100%;max-width:60rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          {s.draft !== undefined
            ? (
              <section style="display:grid;gap:0.75rem">
                <h1 style="margin:0;font-size:1.5rem">
                  {open === undefined ? "A new recipe" : "Change the recipe"}
                </h1>
                <cf-textarea
                  aria-label="Recipe"
                  rows={18}
                  value={draft}
                  oncf-input={(e) => write(s)({ text: e.value })}
                />
                <p
                  role="status"
                  style="margin:0;color:var(--cf-theme-color-text-muted)"
                >
                  {problem === ""
                    ? `Complete, with ${
                      ingredientsOf(draft).length
                    } ingredients.`
                    : problem}
                </p>
                <div style="display:flex;gap:0.5rem;flex-wrap:wrap">
                  <cf-button
                    color="primary"
                    variant="solid"
                    disabled={problem !== ""}
                    onClick={() => save(s)({})}
                  >
                    Keep this recipe
                  </cf-button>
                  <cf-button variant="ghost" onClick={stopWriting(s)}>
                    Cancel
                  </cf-button>
                  {open !== undefined && (
                    <cf-button
                      variant="ghost"
                      onClick={() => removeRecipe(s)({ recipe: open })}
                    >
                      Throw it away
                    </cf-button>
                  )}
                </div>
              </section>
            )
            : open === undefined
            ? (
              <section>
                <div style="display:flex;flex-wrap:wrap;gap:0.5rem;align-items:center;justify-content:space-between;margin:0 0 1rem">
                  <h1 style="margin:0;font-size:1.75rem">Recipe box</h1>
                  <cf-button
                    variant="outline"
                    onClick={() => write(s)({ text: BLANK })}
                  >
                    Write a recipe
                  </cf-button>
                </div>
                {s.thrownAway !== undefined && (
                  <p
                    role="status"
                    style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem;margin:0 0 1rem"
                  >
                    {titleOf(s.thrownAway)} is thrown away.
                    <cf-button variant="outline" onClick={putBack(s)}>
                      Undo
                    </cf-button>
                  </p>
                )}
                <div style="display:grid;grid-template-columns:repeat(auto-fill,minmax(15rem,1fr));gap:1rem">
                  {s.recipes.map((recipe) => (
                    <button
                      type="button"
                      aria-label={titleOf(recipe.text)}
                      onClick={() => openRecipe(s)({ recipe })}
                      style="display:grid;padding:0;overflow:hidden;text-align:left;font-family:inherit;color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-surface);border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);cursor:pointer"
                    >
                      <span style="display:grid;place-items:center;padding:1.25rem;color:var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary-subtle)">
                        <svg
                          viewBox="0 0 80 60"
                          width="96"
                          height="72"
                          aria-hidden="true"
                        >
                          <path
                            d={vesselFor(sectionOf(recipe.text, "Method"))}
                            fill="none"
                            stroke="currentColor"
                            stroke-width="3"
                            stroke-linecap="round"
                            stroke-linejoin="round"
                          />
                        </svg>
                      </span>
                      <span style="display:grid;gap:0.25rem;padding:0.875rem 1rem 1rem;font-size:1rem">
                        <strong style="font-size:1.125rem;line-height:1.3">
                          {titleOf(recipe.text)}
                        </strong>
                        <span style="color:var(--cf-theme-color-text-muted)">
                          {timeOf(recipe.text)}
                        </span>
                      </span>
                    </button>
                  ))}
                </div>
                {s.recipes.length === 0 && (
                  <p>The box is empty. Write down something that you cook.</p>
                )}
              </section>
            )
            : (
              <article>
                <cf-button variant="ghost" onClick={closeRecipe(s)}>
                  ← All recipes
                </cf-button>
                <h1 style="margin:0.5rem 0 0.25rem;font-size:2rem;line-height:1.15">
                  {titleOf(text)}
                </h1>
                <p style="margin:0 0 1.5rem;color:var(--cf-theme-color-text-muted)">
                  {timeOf(text)}
                </p>
                <div style="display:flex;flex-wrap:wrap;gap:1.5rem 2.5rem;align-items:flex-start">
                  <section
                    aria-label="Ingredients"
                    style="box-sizing:border-box;flex:1 1 17rem;padding:1.25rem;background-color:var(--cf-theme-color-primary-subtle);border-radius:var(--cf-theme-border-radius)"
                  >
                    <div style="display:flex;align-items:center;justify-content:space-between;gap:0.5rem;margin:0 0 0.75rem">
                      <cf-button
                        variant="outline"
                        size="lg"
                        aria-label="One person fewer"
                        disabled={people <= 1}
                        onClick={() => addPeople(s)({ by: -1 })}
                      >
                        −
                      </cf-button>
                      <strong role="status">
                        {people === 1 ? "For 1 person" : `For ${people} people`}
                      </strong>
                      <cf-button
                        variant="outline"
                        size="lg"
                        aria-label="One person more"
                        onClick={() => addPeople(s)({ by: 1 })}
                      >
                        +
                      </cf-button>
                    </div>
                    <cf-markdown content={ingredients} />
                  </section>
                  <section
                    aria-label="Method"
                    style="flex:2 1 20rem;min-width:0;font-size:1.0625rem"
                  >
                    <cf-markdown content={sectionOf(text, "Method")} />
                  </section>
                </div>
                <div style="margin:2rem 0 0">
                  <cf-button
                    variant="outline"
                    onClick={() => write(s)({ text })}
                  >
                    Change the recipe
                  </cf-button>
                </div>
              </article>
            )}
        </div>
      </cf-theme>
    ),
  };
});
