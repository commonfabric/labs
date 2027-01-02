/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** What the page shows after the host has settled the date. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import type { Person } from "../../people.ts";
import { inWords, isOver } from "./dates.ts";
import { type Answer, type Can, namesFor, namesWaiting } from "./dinner.ts";
import { BigLeaf } from "./leaf.tsx";
import { card, quiet } from "./styles.ts";

interface InvitationInput {
  title: string;
  where: string;
  day: number;
  people: Person[];
  answers: Answer[];
}

export const Invitation = pattern(
  (p: PatternState<InvitationInput>, { utcDay }) => {
    const cans: Can[] = ["yes", "maybe", "no"];
    const waiting = namesWaiting(p.people, p.answers, p.day);
    return {
      [UI]: (
        <section aria-label="Invitation" style={card}>
          <span style={quiet}>
            {isOver(p.day, utcDay) ? "This evening is over" : "You are invited"}
          </span>
          <h1 style="margin:0;font-family:Georgia, serif;font-size:2rem;line-height:1.2">
            {p.title}
          </h1>
          <BigLeaf day={p.day} />
          <p role="status" style="margin:0;font-size:1.25rem">
            {inWords(p.day)}
          </p>
          <p style="margin:0">
            {p.where === "" ? "Time and place will follow." : p.where}
          </p>
          {cans.map((can) => {
            const names = namesFor(p.people, p.answers, p.day, can);
            return names !== "" && (
              <div>
                <div style={quiet}>
                  {can === "yes"
                    ? "At the table"
                    : can === "maybe"
                    ? "Will try to come"
                    : "Will be missed"}
                </div>
                <div style="font-size:1.125rem">{names}</div>
              </div>
            );
          })}
          {waiting !== "" && <div style={quiet}>No answer from {waiting}</div>}
        </section>
      ),
    };
  },
);

export default Invitation;
