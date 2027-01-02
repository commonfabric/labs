/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The people who look after the cat. */

import {
  myRole,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import { nameOf, type Person } from "../../people.ts";
import {
  CARD,
  GROW,
  HEADING,
  LIST,
  MORE,
  OPEN,
  QUIET,
  REMOVE,
  ROW,
} from "./styles.ts";

interface CrewInput {
  cat: string;
  people: Person[];

  /** The person that shows the button to remove it. */
  opened?: Person;
  open: Verb<{ person: Person }>;
  leave: Verb<void>;
  remove: Verb<{ person: Person }>;
}

export const Crew = pattern((s: PatternState<CrewInput>, { viewer }) => {
  const role = myRole();
  const isOwner = role === "owner";
  const canWrite = role === "owner" || role === "writer";
  return {
    [UI]: (
      <section aria-label="Who looks after the cat" style={CARD}>
        <h2 style={HEADING}>Who looks after {s.cat}</h2>
        {s.people.length === 0 && <p style={QUIET}>Nobody has joined.</p>}
        <ul style={LIST}>
          {s.people.map((person) => (
            <li style={ROW}>
              <cf-avatar name={nameOf(person)} size="sm" />
              <span style={GROW}>{nameOf(person)}</span>
              {canWrite && (isOwner || person.principal === viewer) && (
                <div style={MORE}>
                  <button
                    type="button"
                    style={OPEN}
                    aria-label={`More: ${person.name}`}
                    aria-expanded={s.opened === person}
                    onClick={() =>
                      s.open({ person })}
                  >
                    More
                  </button>
                  {s.opened === person && (
                    <button
                      type="button"
                      style={REMOVE}
                      aria-label={person.principal === viewer
                        ? "Leave"
                        : `Take off: ${person.name}`}
                      onClick={isOwner
                        ? () => s.remove({ person })
                        : s.leave}
                    >
                      {person.principal === viewer ? "Leave" : "Take off"}
                    </button>
                  )}
                </div>
              )}
            </li>
          ))}
        </ul>
      </section>
    ),
  };
});
