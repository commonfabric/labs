/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One plant of the garden: its flower, its name, its age and its water button.
 *
 * A pattern that is used as an element gets everything from the page that uses
 * it. The type of its parameter lists these inputs, and the page writes them as
 * attributes. What a pattern returns are its outputs. Here that is only the
 * view. `Plant` stores nothing and has no address of its own.
 */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import { Flower, type Kind, type Stage, stageOf } from "./flower.tsx";

/** A habit of the household, as the garden stores it. */
export interface Habit {
  name: string;
  kind: Kind;

  /** The times it was kept before it came into this garden. */
  earlier: number;
}

interface PlantInput {
  /** A row of the garden. The plant gets a reference to it and no copy. */
  habit: Habit;

  times: number;
  thirsty: boolean;

  /** The names of the people who have watered it today. */
  keepers: string;

  /** Whether the person who looks at the page has watered it today. */
  watered: boolean;

  /** Whether that person may change the garden. A reader may only look. */
  canWater: boolean;

  /**
   * How a press gets back to the garden. The plant knows what it has to send,
   * and only the garden knows what happens then.
   */
  water: Verb<{ habit: Habit }>;
}

function age(times: number, stage: Stage): string {
  const count = times === 1 ? "Once" : `${times} times`;
  switch (stage) {
    case "seed":
      return "Just sown";
    case "sprout":
      return `${count}, a sprout`;
    case "leaf":
      return `${count}, in leaf`;
    case "bud":
      return `${count}, in bud`;
    case "bloom":
      return `${count}, in bloom`;
  }
}

export const Plant = pattern((p: PatternState<PlantInput>) => (
  {
    [UI]: (
      <div style="display:grid;justify-items:center;text-align:center">
        {/* This element gets its inputs from the inputs of the plant. */}
        <Flower
          kind={p.habit.kind}
          times={p.times}
          thirsty={p.thirsty}
          width={120}
        />
        <div style="width:100%;height:1.25rem;background-color:#7a5238" />
        <strong style="display:grid;align-items:center;min-height:3rem;margin-top:0.25rem;padding:0 0.5rem">
          {p.habit.name}
        </strong>
        <span style="font-size:0.875rem;color:var(--cf-theme-color-text-muted)">
          {p.thirsty ? "Thirsty" : age(p.times, stageOf(p.times))}
        </span>
        {p.canWater && (
          <div style="margin:0.5rem 0 0.25rem">
            <cf-button
              color="primary"
              variant={p.watered ? "ghost" : "outline"}
              size="md"
              aria-label={`Water ${p.habit.name}`}
              aria-pressed={p.watered}
              onClick={() => p.water({ habit: p.habit })}
            >
              {p.watered ? "Watered" : "Water"}
            </cf-button>
          </div>
        )}
        <span style="min-height:1.25rem;font-size:0.8125rem;color:var(--cf-theme-color-text-muted)">
          {p.keepers}
        </span>
      </div>
    ),
  }
));
