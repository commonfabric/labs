/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The boxes of a move, with what is in each of them, so that the kettle can be
 * found on the first evening.
 *
 * Practice for level 6. Uses what 06, 21 and 26 show. It shows rows inside
 * rows: people add boxes, and each box lists its things. Each box is a part,
 * in `box-card.tsx`, which says why. If the groups are fixed and few, such as
 * the parts of a day, no part is needed. ../day-plan shows that form.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { BoxCard } from "./box-card.tsx";
import { addBox, fold, put, type State, takeOut } from "./boxes.ts";

export default pattern((s: PatternState<State>) => {
  const role = myRole();
  const canPack = role === "owner" || role === "writer";
  const putIn = put(s);
  const take = takeOut(s);
  const foldBox = fold(s);
  return {
    boxes: s.boxes,
    things: s.things,
    addBox: addBox(s),
    put: putIn,
    takeOut: take,
    fold: foldBox,
    [TITLE]: "Moving boxes",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#7a4a12", dark: "#e5b884" } }}>
        <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1.5rem;box-sizing:border-box;width:100%;max-width:70rem;margin:0 auto;padding:1.5rem 1rem">
          <header>
            <h1 style="margin:0;font-size:1.75rem">Moving boxes</h1>
            <p
              role="status"
              style="margin:0.25rem 0 0;color:var(--cf-theme-color-text-muted)"
            >
              {s.things.length} things in {s.boxes.length} boxes
            </p>
          </header>
          <div style="display:grid;grid-template-columns:repeat(auto-fill, minmax(18rem, 1fr));gap:1rem">
            {s.boxes.map((box) => (
              <BoxCard
                box={box}
                things={s.things}
                canPack={canPack}
                put={putIn}
                takeOut={take}
                fold={foldBox}
              />
            ))}
          </div>
          {canPack && (
            <div style="max-width:24rem">
              <cf-message-input
                aria-label="Room of the next box"
                placeholder="Next box: which room?"
                buttonText="Add a box"
                oncf-send={(e) => addBox(s)({ room: e.message })}
              />
            </div>
          )}
        </div>
      </cf-theme>
    ),
  };
});
