/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The names for one evening. They are in parts of their own because a name can
 * come from a private profile. What a pattern computes after it has read a
 * private value counts as private too, and the buttons of the page could not use
 * it. See `join.tsx`.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import type { Person } from "../../people.ts";
import { inWords } from "./dates.ts";
import { type Answer, namesFor, namesWaiting } from "./dinner.ts";
import { Leaf } from "./leaf.tsx";
import { nameLine, quiet, resultCard } from "./styles.ts";

interface NamesInput {
  day: number;
  people: Person[];
  answers: Answer[];
}

/** Who has said what. */
export const Names = pattern((p: PatternState<NamesInput>) => {
  const yes = namesFor(p.people, p.answers, p.day, "yes");
  const maybe = namesFor(p.people, p.answers, p.day, "maybe");
  const no = namesFor(p.people, p.answers, p.day, "no");
  const waiting = namesWaiting(p.people, p.answers, p.day);
  return {
    [UI]: (
      <div style={quiet}>
        {yes !== "" && <div style={nameLine}>Yes: {yes}</div>}
        {maybe !== "" && <div style={nameLine}>If need be: {maybe}</div>}
        {no !== "" && <div style={nameLine}>No: {no}</div>}
        {waiting !== "" && <div style={nameLine}>No answer yet: {waiting}</div>}
      </div>
    ),
  };
});

interface ResultInput extends NamesInput {
  /** How many other evenings suit as well. */
  others: number;
}

/**
 * The evening that suits most, and who is missing on it. It says "nobody" in
 * place of an empty line, so that the list below stays where it is.
 */
export const Result = pattern((p: PatternState<ResultInput>) => {
  const can = p.answers.filter((a) => a.day === p.day && a.can !== "no");
  const no = namesFor(p.people, p.answers, p.day, "no");
  const waiting = namesWaiting(p.people, p.answers, p.day);
  return {
    [UI]: (
      <div style={resultCard}>
        <Leaf day={p.day} />
        <div style={nameLine}>
          <div role="status">
            <strong>{inWords(p.day)}</strong> suits most
          </div>
          <div style={quiet}>
            {can.length} of {p.people.length} can come{p.others === 0
              ? ""
              : p.others === 1
              ? ", also on 1 other day"
              : `, also on ${p.others} other days`}
          </div>
          <div>Missing: {no === "" ? "nobody" : no}</div>
          <div>No answer yet: {waiting === "" ? "nobody" : waiting}</div>
        </div>
      </div>
    ),
  };
});

export default Names;
