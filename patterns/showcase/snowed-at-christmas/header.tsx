/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The title of the page, and the viewer's own record. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { AVATAR, LEDE, RECORD, TITLE_STYLE } from "./styles.ts";
import { count } from "./words.ts";

/** What the viewer has done here. */
interface HeaderInput {
  /** The name from the viewer's profile, or nothing before they sign. */
  name: string;
  memories: number;
  confirmed: number;
}

/** What this place is, and a line such as "Dag: 7 memories, 3 confirmed". */
export const Header = pattern((s: PatternState<HeaderInput>) => ({
  [UI]: (
    <header style="display:flex;flex-wrap:wrap;gap:12px 40px;align-items:flex-end;margin:0 0 20px">
      <div style="flex:1 1 420px;min-width:0">
        <h1 style={TITLE_STYLE}>It always snowed at Christmas</h1>
        <p style={LEDE}>
          The harbor station in Holmsby has measured the weather every week
          since July 1961. Write down what you remember of a week. Then open the
          station's book and see what was measured.
        </p>
      </div>
      {s.name !== "" && (
        <p style={RECORD}>
          <cf-avatar name={s.name} alt="" size="sm" style={AVATAR} /> {s.name}:
          {" "}
          {count(s.memories, "memory", "memories")}, {s.confirmed} confirmed
        </p>
      )}
    </header>
  ),
}));
