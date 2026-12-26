/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** What the station measured, or that it is still hidden. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { HEADING, MEASURED, MUTED, verdict } from "./styles.ts";

/** Everything here is text that the viewer may see. */
interface ReadingInput {
  title: string;
  /** The dates of a week that has a name of its own, or nothing. */
  dates: string;
  /** The reading, or nothing while it is hidden. */
  answer: string;
  /** Whether the station has measured this week. */
  measured: boolean;
  /** Whether the viewer has written a memory and not opened the book. */
  written: boolean;
  detail: string;
  /** The keeper's remark, or nothing. */
  remark: string;
  /** Whether the regulars have struck the reading. */
  struck: boolean;
}

/** The question or the week, and the reading for it. */
export const Reading = pattern((s: PatternState<ReadingInput>) => ({
  [UI]: (
    <div style="margin:14px 0 0">
      <h2 style={HEADING}>{s.title}</h2>
      {s.dates !== "" && <p style={MUTED}>{s.dates}</p>}
      <div role="status" style="margin:6px 0 0">
        {s.answer === ""
          ? (
            <p style={MUTED}>
              {!s.measured
                ? "The station has not measured this yet."
                : s.written
                ? "Your memory is written down. Nobody can change it after you open the book."
                : "The station's reading is hidden until you write down what you remember."}
            </p>
          )
          : <p style={MEASURED}>{s.answer}</p>}
      </div>
      {s.detail !== "" && <p style={MUTED}>{s.detail}</p>}
      {s.remark !== "" && (
        <p style={MUTED}>In the station's book: “{s.remark}”</p>
      )}
      {s.struck && (
        <p style={verdict(true)}>
          Three people say that the station was wrong. The reading no longer
          counts, and everyone who remembered this week is confirmed.
        </p>
      )}
    </div>
  ),
}));
