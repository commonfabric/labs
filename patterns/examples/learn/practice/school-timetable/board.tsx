/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The chalkboard at the top, with the lesson that is on or comes next. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
import { BOARD } from "./styles.ts";

interface BoardInput {
  title: string;
  headline: string;
  detail: string;

  /** The time at the school, for somebody who is in another place. */
  now: string;

  /** A picture for each lesson of that day, such as "📐 📖 ⚽". */
  pictures: string;
}

export const Board = pattern((p: PatternState<BoardInput>) => ({
  [UI]: (
    <header style={BOARD}>
      <div style="min-width:0;display:grid;gap:0.125rem">
        <h1 style="margin:0;font-size:0.9375rem;font-weight:600;opacity:0.85">
          {p.title}
        </h1>
        <p
          role="status"
          style="margin:0;font-size:1.75rem;line-height:1.2;font-weight:700"
        >
          {p.headline}
        </p>
        <span>{p.detail}</span>
        <span style="font-size:0.9375rem;opacity:0.85">{p.now}</span>
      </div>
      <span aria-hidden="true" style="font-size:1.5rem;letter-spacing:0.25rem">
        {p.pictures}
      </span>
    </header>
  ),
}));
