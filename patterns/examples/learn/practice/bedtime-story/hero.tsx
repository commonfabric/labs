/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The form that changes who the story is about. */

import {
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";
import type { Animal } from "./story.ts";
import { rowStyle } from "./styles.ts";

interface State {
  name: string;
  animal: Animal;
  trait: string;
}

/** Puts a text on one line and cuts what is too long. */
function short(text: string, length: number): string {
  return text.replace(/\s+/g, " ").trim().slice(0, length);
}

const setName = handler<{ value: string }, State>(({ value }, s) => {
  const name = short(value, 40);
  if (name === "") throw new Error("The hero needs a name.");
  s.name = name;
});

const setTrait = handler<{ value: string }, State>(({ value }, s) => {
  s.trait = short(value, 300);
});

const setAnimal = handler<{ animal: Animal }, State>(({ animal }, s) => {
  s.animal = animal;
});

export const Hero = pattern((s: PatternState<State>) => {
  const animals: Animal[] = ["hedgehog", "fox", "rabbit", "bear"];
  return {
    name: s.name,
    animal: s.animal,
    trait: s.trait,
    setName: setName(s),
    [UI]: (
      <div style="display:grid;gap:0.75rem;padding:0.75rem 0">
        <div role="group" aria-label="Animal" style={rowStyle}>
          {animals.map((animal) => (
            <cf-button
              size="sm"
              variant={s.animal === animal ? "solid" : "outline"}
              aria-pressed={s.animal === animal}
              onClick={() => setAnimal(s)({ animal })}
            >
              {animal}
            </cf-button>
          ))}
        </div>
        <cf-input
          aria-label="Name of the hero"
          value={s.name}
          oncf-change={setName(s)}
        />
        <cf-textarea
          aria-label="What the hero is like"
          rows={2}
          value={s.trait}
          oncf-change={setTrait(s)}
        />
      </div>
    ),
  };
});
