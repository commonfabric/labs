/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The line that says whose yes a rule is waiting for.
 *
 * It is a pattern of its own because a profile can be private. Everything that
 * an element of a list computes after it has looked at a private name can count
 * as private too, and the server refuses the page if such a value reaches a
 * property of a `cf-` component. The note around this line has several of those.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import type { Person } from "../../people.ts";
import { inFavor, missing, type Rule, type Yes } from "./rules.ts";
import { quiet } from "./styles.ts";

interface WaitingInput {
  people: Person[];
  yeses: Yes[];
  rule: Rule;
}

export const Waiting = pattern((s: PatternState<WaitingInput>) => ({
  [UI]: (
    <p style={quiet}>
      Waiting for {missing(s.people, inFavor(s.people, s.yeses, s.rule))}
    </p>
  ),
}));
