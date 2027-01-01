/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Choosing a sleeve, and the name under which the viewer appears. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Side, Sleeve } from "./schemas.ts";
import { ASIDE, BUTTON, HEADING } from "./styles.ts";
import { NO_NAME, NO_PROFILE } from "./wording.ts";

/** What the page knows about the viewer. */
interface SeatingInput {
  /** The viewer's sleeve, or the left one without a sleeve. */
  side: Side;
  seated: boolean;
  /** Whether the viewer may take a sleeve and has none. */
  choosing: boolean;
  sleeves: Sleeve[];
  /** The name in the viewer's own profile, or empty without one. */
  name: string;
  sit: Verb<{ side: Side }>;
}

/**
 * Offers the free sleeves by the name in the viewer's own profile. It offers
 * the new name after the profile changes.
 */
export const Seating = pattern(
  (s: PatternState<SeatingInput>) => {
    const shownAs = s.sleeves.find((row) => row.side === s.side)?.knitter;
    const free = s.sleeves.some((row) => row.knitter === "");
    return {
      [UI]: (
        <div>
          {s.choosing && free && (
            <section style={ASIDE}>
              <h2 style={HEADING}>Which sleeve do you knit?</h2>
              <div style="display: flex; flex-wrap: wrap; gap: 10px">
                {s.sleeves.filter((sleeve) => sleeve.knitter === "").map((
                  sleeve,
                ) => (
                  <button
                    type="button"
                    style={BUTTON}
                    onClick={() => s.sit({ side: sleeve.side })}
                  >
                    The {sleeve.side} one, {sleeve.done} rounds knit
                  </button>
                ))}
              </div>
              <p style="margin: 10px 0 0; font-size: 15px">
                {s.name === "" ? NO_PROFILE : `You will appear as ${s.name}.`}
              </p>
              {s.sleeves.some((sleeve) => sleeve.example !== "") && (
                <p style="margin: 6px 0 0; font-size: 15px">
                  Tiril and Ingunn are invented. They began this sweater as an
                  example, and you can knit on.
                </p>
              )}
            </section>
          )}
          {s.seated && s.name === "" && shownAs === NO_NAME && (
            <section style={ASIDE}>{NO_PROFILE}</section>
          )}
          {s.seated && s.name !== "" && shownAs !== s.name && (
            <section style={ASIDE}>
              <button
                type="button"
                style={BUTTON}
                onClick={() =>
                  s.sit({ side: s.side })}
              >
                Appear as {s.name}
              </button>
            </section>
          )}
        </div>
      ),
    };
  },
);
