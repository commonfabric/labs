/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The visits to the vet, and the next date of each vaccination. */

import {
  myRole,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import type { Person } from "../../people.ts";
import { dateText } from "./clock.ts";
import { type Visit, who } from "./rows.ts";
import {
  dueStyle,
  GROW,
  LIST,
  MORE,
  OPEN,
  QUIET,
  REMOVE,
  ROW,
  SUBHEADING,
} from "./styles.ts";
import { daysTo, dueText, isDue } from "./vet.ts";

interface VetBookInput {
  visits: Visit[];
  people: Person[];
  today: string;

  /** The visit that shows the button to remove it. */
  opened?: Visit;
  open: Verb<{ visit: Visit }>;
  remove: Verb<{ visit: Visit }>;
  removeAny: Verb<{ visit: Visit }>;
}

export const VetBook = pattern((s: PatternState<VetBookInput>, { viewer }) => {
  const role = myRole();
  const isOwner = role === "owner";
  const canWrite = role === "owner" || role === "writer";
  const due = s.visits.filter((v) => isDue(v, s.visits))
    .toSorted((a, b) => (a.next ?? "") < (b.next ?? "") ? -1 : 1);
  // Of two visits on one day, the later entry comes first.
  const visits = s.visits.toReversed()
    .toSorted((a, b) => a.day < b.day ? 1 : a.day > b.day ? -1 : 0);
  return {
    [UI]: (
      <div style={LIST}>
        {s.visits.length === 0 && (
          <p style={QUIET}>
            Nothing yet. For example: March 4, yearly check, vaccination against
            rabies, next one in a year.
          </p>
        )}
        {due.length > 0 && <h3 style={SUBHEADING}>Next vaccinations</h3>}
        {due.map((v) => (
          <div style={ROW}>
            <span style={GROW}>
              <strong>{v.vaccine}</strong>, next on{" "}
              {dateText(v.next ?? s.today)}
            </span>
            <span style={dueStyle(daysTo(v.next ?? s.today, s.today))}>
              {dueText(daysTo(v.next ?? s.today, s.today))}
            </span>
          </div>
        ))}
        {visits.length > 0 && <h3 style={SUBHEADING}>Visits</h3>}
        <ul style={LIST}>
          {visits.slice(0, 20).map((v) => (
            <li style={ROW}>
              <span style={GROW}>
                {dateText(v.day)}: {[v.reason, v.vaccine]
                  .filter((text) => text !== "").join(", ")}
                <span style={QUIET}>, {who(s.people, v.by)}</span>
              </span>
              {canWrite && (isOwner || v.by === viewer) && (
                <div style={MORE}>
                  <button
                    type="button"
                    style={OPEN}
                    aria-label={`More: the visit of ${v.day}`}
                    aria-expanded={s.opened === v}
                    onClick={() => s.open({ visit: v })}
                  >
                    More
                  </button>
                  {s.opened === v && (
                    <button
                      type="button"
                      style={REMOVE}
                      aria-label={`Remove the visit of ${v.day}`}
                      onClick={isOwner
                        ? () => s.removeAny({ visit: v })
                        : () => s.remove({ visit: v })}
                    >
                      Remove
                    </button>
                  )}
                </div>
              )}
            </li>
          ))}
        </ul>
      </div>
    ),
  };
});
