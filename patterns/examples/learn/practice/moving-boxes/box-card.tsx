/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One box with the things in it.
 *
 * The box is a part of its own because it has a list. On the page it would be a
 * list inside the list of boxes, and an inner list cannot use the row around
 * it, neither in its `filter` nor in its `map`. Here the box is an input, and a
 * list can use the inputs.
 *
 * A part can hold parts in the same way, such as a day with cars and a car with
 * riders. The day then takes the whole list of riders too, and passes it on.
 */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Box, Thing } from "./boxes.ts";

interface BoxInput {
  box: Box;

  /**
   * The things of all boxes. The page cannot pass only those of this box,
   * because an attribute takes a whole stored list and no filtered one.
   */
  things: Thing[];

  /** Whether the person may change something. A reader may only look. */
  canPack: boolean;

  put: Verb<{ box: Box; name: string }>;
  takeOut: Verb<{ thing: Thing }>;
  fold: Verb<{ box: Box }>;
}

const CARDBOARD =
  "position:relative;display:flex;align-items:center;gap:0.75rem;min-height:4rem;box-sizing:border-box;padding:0.5rem 1rem;background-color:#cfa270;color:#2b1d0e";
const TAPE =
  "position:absolute;left:0;right:0;top:50%;height:0.75rem;transform:translate(0, -50%);background-color:#e3c69c";
const LABEL =
  "position:relative;min-width:0;padding:0.125rem 0.5rem;border-radius:0.25rem;background-color:#fbf4e6;overflow-wrap:anywhere";

export const BoxCard = pattern((p: PatternState<BoxInput>) => {
  const inside = p.things.filter((thing) => thing.box === p.box.number);
  return {
    [UI]: (
      <section
        aria-label={`Box ${p.box.number}`}
        style="display:flex;flex-direction:column;border:2px solid #cfa270;border-radius:0.25rem;overflow:hidden;background-color:var(--cf-theme-color-surface)"
      >
        <div style={CARDBOARD}>
          <div style={TAPE} />
          <h2
            style={`margin:0;font-family:var(--cf-theme-mono-font-family);flex-shrink:0;font-size:1.75rem;line-height:1.2;${LABEL}`}
          >
            {p.box.number}
          </h2>
          <span style={`font-weight:600;${LABEL}`}>{p.box.room}</span>
        </div>
        <div style="flex:1;padding:0.25rem 0.5rem 0.25rem 1rem">
          {inside.map((thing) => (
            <div style="display:flex;align-items:center;justify-content:space-between;min-height:2.5rem;border-bottom:1px solid var(--cf-theme-color-border)">
              <span style="min-width:0;overflow-wrap:anywhere">
                {thing.name}
              </span>
              {p.canPack && (
                <cf-button
                  variant="ghost"
                  color="neutral"
                  size="lg"
                  aria-label={`Take out ${thing.name}`}
                  onClick={() => p.takeOut({ thing })}
                >
                  ×
                </cf-button>
              )}
            </div>
          ))}
          {inside.length === 0 && (
            <div style="display:flex;align-items:center;justify-content:space-between;min-height:2.5rem;color:var(--cf-theme-color-text-muted)">
              Empty
              {p.canPack && (
                <cf-button
                  variant="ghost"
                  aria-label={`Fold box ${p.box.number}`}
                  onClick={() => p.fold({ box: p.box })}
                >
                  Fold it
                </cf-button>
              )}
            </div>
          )}
        </div>
        {p.canPack && (
          <div style="padding:0.5rem 1rem 1rem">
            <cf-message-input
              aria-label={`Put into box ${p.box.number}`}
              placeholder="Put something in"
              buttonText="Pack"
              oncf-send={(e) => p.put({ box: p.box, name: e.message })}
            />
          </div>
        )}
      </section>
    ),
  };
});
