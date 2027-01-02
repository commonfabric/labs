/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Fills the log quickly, to test what happens at its end. */

import {
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import { join } from "../people.ts";
import { save, type State, typeMinutes } from "./handlers.ts";

const fill = handler<{ count: number }, State>(({ count }, s, { utcDay }) => {
  const piece = s.pieces.at(0);
  const by = s.people.at(0);
  if (piece === undefined || by === undefined) return;
  for (let i = 0; i < count; i++) {
    s.log.push({ piece, by, minutes: 10, tempo: 72, note: "", day: utcDay });
  }
});

export const Full = pattern((s: PatternState<State>) => ({
  count: s.log.length,
  pieces: s.pieces,
  join: join(s),
  typeMinutes: typeMinutes(s),
  save: save(s),
  fill: fill(s),
  [UI]: <p>{s.log.length} entries</p>,
}));
