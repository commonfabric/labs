/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** One day, drawn as a leaf from a tear-off calendar. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { dateOf, inWords, monthName, monthOf, weekdayName } from "./dates.ts";
import {
  bigLeaf,
  bigLeafTop,
  exampleCard,
  leaf,
  leafTop,
  quiet,
  setting,
} from "./styles.ts";

export const Leaf = pattern((p: PatternState<{ day: number }>) => ({
  [UI]: (
    <div style={leaf} aria-hidden="true">
      <span style={leafTop}>{weekdayName(p.day).slice(0, 3)}</span>
      <strong style="display:block;font-size:1.5rem;line-height:1.2">
        {dateOf(p.day).day}
      </strong>
      <span style="display:block;font-size:0.75rem;padding-bottom:0.125rem">
        {monthName(monthOf(p.day)).slice(0, 3)}
      </span>
    </div>
  ),
}));

/** The leaf on the invitation, between a fork and a knife. */
export const BigLeaf = pattern((p: PatternState<{ day: number }>) => ({
  [UI]: (
    <div style={setting} aria-hidden="true">
      <svg viewBox="0 0 20 120" width="20" height="120">
        <path
          d="M4 4v28a6 6 0 0 0 12 0V4M10 4v112"
          fill="none"
          stroke="currentColor"
          stroke-width="3"
          stroke-linecap="round"
        />
      </svg>
      <div style={bigLeaf}>
        <span style={bigLeafTop}>{monthName(monthOf(p.day))}</span>
        <strong style="display:block;font-size:3.5rem;line-height:1.15">
          {dateOf(p.day).day}
        </strong>
        <span style="display:block;padding-bottom:0.5rem">
          {weekdayName(p.day)}
        </span>
      </div>
      <svg viewBox="0 0 20 120" width="20" height="120">
        <path
          d="M8 116V4q9 8 9 34 0 18-9 26"
          fill="none"
          stroke="currentColor"
          stroke-width="3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </div>
  ),
}));

/** What the page will show. A page without any evening shows this instead. */
export const Example = pattern((p: PatternState<{ day: number }>) => ({
  [UI]: (
    <section
      aria-label="Example"
      style={exampleCard}
    >
      <Leaf day={p.day} />
      <div style="min-width:0">
        <span style={quiet}>For example, until somebody taps a day:</span>
        <div>
          <strong>{inWords(p.day)}</strong> suits most
        </div>
        <div style={quiet}>4 of 6 can come</div>
        <div>Missing: Mia</div>
        <div>No answer yet: Jo</div>
      </div>
    </section>
  ),
}));

export default Leaf;
