/** The parts of the cards that repeat: a pin's facts and a line of history. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import {
  INITIALS,
  KICKER,
  NOTE,
  PIN_TEXT,
  TEXT,
  WARNING,
  WHEN,
} from "./look.ts";
import { initialsOf } from "./people.ts";

/** What the cards say about a pin. */
type About = {
  /** Where the pin hangs. */
  place: string;
  text: string;
  /** Why it may no longer be true, or nothing. */
  warning: string;
  /** Who found it true. */
  trust: string;
  /** The author's name, or nothing for a pin of the invented example. */
  by: string;
};

/** What a line of history says. */
type Line = {
  /** The name of whoever did it, or nothing for a line of the example. */
  by: string;
  said: string;
  when: string;
};

// A page can hold a component only once, and only a component can hold markup.
// So each kind of pin has its own copy.

/** The facts of a pin that only bakers read. */
export const BakerFacts = pattern((s: PatternState<About>) => ({
  [UI]: (
    <div>
      <p style={KICKER}>{s.place} · only bakers read this</p>
      <h2 style={PIN_TEXT}>{s.text}</h2>
      {s.warning === "" ? null : <p style={WARNING}>{s.warning}</p>}
      <p style={TEXT}>
        {s.by === "" ? null : <span style={INITIALS}>{initialsOf(s.by)}</span>}
        {" "}
        {s.trust}
      </p>
    </div>
  ),
}));

/** The facts of a pin that the repair person reads too. */
export const SharedFacts = pattern((s: PatternState<About>) => ({
  [UI]: (
    <div>
      <p style={KICKER}>{s.place} · bakers and the repair person read this</p>
      <h2 style={PIN_TEXT}>{s.text}</h2>
      {s.warning === "" ? null : <p style={WARNING}>{s.warning}</p>}
      <p style={TEXT}>
        {s.by === "" ? null : <span style={INITIALS}>{initialsOf(s.by)}</span>}
        {" "}
        {s.trust}
      </p>
    </div>
  ),
}));

/** One line in the history of a pin that only bakers read. */
export const BakerLine = pattern((s: PatternState<Line>) => ({
  [UI]: (
    <p style={NOTE}>
      {s.by === "" ? null : <span style={INITIALS}>{initialsOf(s.by)}</span>}
      {" "}
      {s.said}
      <br />
      <span style={WHEN}>{s.when}</span>
    </p>
  ),
}));

/** One line in the history of a pin that the repair person reads too. */
export const SharedLine = pattern((s: PatternState<Line>) => ({
  [UI]: (
    <p style={NOTE}>
      {s.by === "" ? null : <span style={INITIALS}>{initialsOf(s.by)}</span>}
      {" "}
      {s.said}
      <br />
      <span style={WHEN}>{s.when}</span>
    </p>
  ),
}));

/** One line on the whiteboard. */
export const BoardLine = pattern((s: PatternState<Line>) => ({
  [UI]: (
    <p style={NOTE}>
      {s.by === "" ? null : <span style={INITIALS}>{initialsOf(s.by)}</span>}
      {" "}
      {s.said}
      <br />
      <span style={WHEN}>{s.when}</span>
    </p>
  ),
}));
