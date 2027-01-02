/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One round table with a place card on each taken chair.
 *
 * The part stores nothing. It gets all guests and finds its own among them, and
 * it reports each press with what it showed.
 */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { ChairPress } from "./actions.ts";
import {
  type Apart,
  freeChairs,
  type Guest,
  type Table,
  tooClose,
} from "./plan.ts";

interface RoundTableInput {
  table: Table;
  guests: Guest[];
  apart: Apart[];

  /** The card that the person holds, or 0. */
  held: number;

  /** Whether that person may change the plan. */
  canEdit: boolean;

  /** Whether the middle shows the controls for the table itself. */
  arranging: boolean;

  pressChair: Verb<ChairPress>;
  join: Verb<{ table: number; held: number }>;
  changeChairs: Verb<{ table: Table; by: number }>;
  remove: Verb<{ table: Table }>;
}

/**
 * Places a card on the circle: out from the middle in the direction of its
 * chair, and turned back so that the name stays level.
 */
function cardStyle(
  chair: number,
  chairs: number,
  look: "free" | "taken" | "held" | "close",
): string {
  const turn = (chair - 1) * 360 / chairs;
  const border = look === "free"
    ? "1px dashed var(--cf-theme-color-primary-foreground)"
    : look === "close"
    ? "3px solid var(--cf-theme-color-error)"
    : look === "held"
    ? "3px solid var(--cf-theme-color-text)"
    : "1px solid var(--cf-theme-color-border)";
  const fill = look === "free"
    ? "background-color:transparent;color:var(--cf-theme-color-primary-foreground)"
    : "background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);box-shadow:0 2px 4px rgba(0,0,0,0.3)";
  return `position:absolute;left:50%;top:50%;transform:translate(-50%, -50%) rotate(${turn}deg) translateY(-8rem) rotate(${-turn}deg);box-sizing:border-box;width:4.625rem;height:2.75rem;padding:0 0.125rem;overflow:hidden;border:${border};border-radius:0.25rem;${fill};font-family:inherit;font-size:0.8125rem;line-height:1.15;overflow-wrap:anywhere`;
}

/** What a screen reader says for a chair. */
function chairLabel(
  chair: number,
  table: Table,
  guest: Guest | undefined,
  close: boolean,
): string {
  const place = `chair ${chair}, ${table.name}`;
  if (guest === undefined) return `Free: ${place}`;
  return `${guest.name}: ${place}${close ? ", too close" : ""}`;
}

/** Such as "Aunt Hilde is beside Uncle Bert". */
function closeText(close: readonly { a: Guest; b: Guest }[]): string {
  return close.map(({ a, b }) => `${a.name} is beside ${b.name}`).join(", ");
}

export const RoundTable = pattern((p: PatternState<RoundTableInput>) => {
  const seated = p.guests.filter((guest) => guest.table === p.table.number);
  const close = tooClose(p.table, p.guests, p.apart);
  const isHere = seated.some((guest) => guest.card === p.held);
  const full = freeChairs(p.table, p.guests).length === 0;
  return {
    [UI]: (
      <section
        aria-label={p.table.name}
        style="position:relative;flex-shrink:0;width:21.5rem;height:21.5rem;border-radius:50%;background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);box-shadow:0 6px 18px rgba(0,0,0,0.25)"
      >
        {[1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map((chair) => {
          const guest = seated.find((one) => one.chair === chair);
          const card = guest?.card ?? 0;
          const tooNear = close.some(({ a, b }) =>
            a.card === card || b.card === card
          );
          return chair <= p.table.chairs && (
            <button
              type="button"
              aria-label={chairLabel(chair, p.table, guest, tooNear)}
              aria-pressed={card !== 0 && card === p.held}
              disabled={!p.canEdit || (card === 0 && p.held === 0)}
              style={cardStyle(
                chair,
                p.table.chairs,
                card === 0
                  ? "free"
                  : card === p.held
                  ? "held"
                  : tooNear
                  ? "close"
                  : "taken",
              )}
              onClick={() =>
                p.pressChair({
                  table: p.table.number,
                  chair,
                  guest: card,
                  held: p.held,
                })}
            >
              <span style="display:block;max-height:2.3em;overflow:hidden">
                {guest === undefined ? "free" : guest.name}
              </span>
            </button>
          );
        })}
        <div style="position:absolute;left:25%;top:25%;width:50%;height:50%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:0.25rem;overflow:hidden;text-align:center">
          <strong style="max-width:100%;overflow-wrap:anywhere;line-height:1.2">
            {p.table.name}
          </strong>
          <span style="font-size:0.875rem">
            {seated.length} of {p.table.chairs}
          </span>
          {p.arranging
            ? (
              <div style="display:flex;gap:0.375rem">
                <cf-button
                  color="neutral"
                  aria-label={`One chair less, ${p.table.name}`}
                  onClick={() => p.changeChairs({ table: p.table, by: -1 })}
                >
                  −
                </cf-button>
                <cf-button
                  color="neutral"
                  aria-label={`One chair more, ${p.table.name}`}
                  onClick={() => p.changeChairs({ table: p.table, by: 1 })}
                >
                  +
                </cf-button>
              </div>
            )
            : p.held !== 0 && !isHere && full
            ? (
              <span style="font-size:0.875rem">
                Full. Press a card to swap.
              </span>
            )
            : p.held !== 0 && !isHere
            ? (
              <cf-button
                color="neutral"
                aria-label={`Any chair, ${p.table.name}`}
                onClick={() => p.join({ table: p.table.number, held: p.held })}
              >
                Any chair
              </cf-button>
            )
            : (
              <strong style="font-size:0.8125rem;overflow-wrap:anywhere">
                {closeText(close)}
              </strong>
            )}
          {p.arranging && seated.length === 0 && (
            <cf-button
              size="sm"
              color="neutral"
              aria-label={`Take away the table ${p.table.name}`}
              onClick={() => p.remove({ table: p.table })}
            >
              Take away
            </cf-button>
          )}
        </div>
      </section>
    ),
  };
});
