/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Everybody who has joined, with their voice. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { nameOf, type Person } from "../../people.ts";
import type { Singer } from "./choir.ts";
import { column, heading, line, quiet } from "./styles.ts";

export const WhoSings = pattern(
  (p: PatternState<{ people: Person[]; singers: Singer[] }>) => ({
    [UI]: (
      <section aria-label="Who sings" style={column}>
        {p.people.length > 0 && <h2 style={heading}>Who sings</h2>}
        {p.people.map((person) => (
          <div style={line}>
            <cf-avatar name={nameOf(person)} size="sm" />
            <span style="min-width:0;overflow-wrap:anywhere">
              {nameOf(person)}
            </span>
            <span style={quiet}>
              {p.singers.find((x) => x.by === person.principal)?.voice ??
                "has not chosen a voice"}
            </span>
          </div>
        ))}
      </section>
    ),
  }),
);
