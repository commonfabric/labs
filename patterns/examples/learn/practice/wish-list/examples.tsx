/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** What the page shows until somebody has written the first wish. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import {
  big,
  heading,
  note,
  notes,
  quiet,
  row,
  stack,
  tape,
} from "./styles.ts";

export const Examples = pattern((p: PatternState<{ title: string }>) => ({
  [UI]: (
    <section aria-label="Examples" style={stack}>
      <h2 style={heading}>{p.title}</h2>
      <div style={notes}>
        {["🚲", "📚", "🎟️"].map((sticker) => (
          <div style={note(sticker, false)}>
            <div style={tape} />
            <div style={row}>
              <span aria-hidden="true" style={big}>{sticker}</span>
              <strong style="flex:1;min-width:0;font-size:1.25rem">
                {sticker === "🚲"
                  ? "A bicycle with a bell"
                  : sticker === "📚"
                  ? "The next book about the owls"
                  : "A day at the swimming pool with Grandpa"}
              </strong>
            </div>
            <p style={quiet}>
              {sticker === "🚲"
                ? "For example, for two people who give it together."
                : sticker === "📚"
                ? "For example, for somebody who likes bookshops."
                : "For example, for somebody with time."}
            </p>
          </div>
        ))}
      </div>
    </section>
  ),
}));
