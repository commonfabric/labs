// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A configured team decides who can accept an offer. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

import type { Private, ReactionInput, Team } from "./interfaces.ts";

/** State of one offer, shared only after publication. */
interface Input extends ReactionInput {
  /** Live reference captured at installation. */
  team: InstanceRef<Team>;

  /** Names for display, joined by opaque principal. */
  people?: Wish<{ principal: Principal; name: string }[], "space", "people">;

  /** Unpublished words in the opening session. */
  draft?: PerSession<Private<string>>;

  /** Committed words and their author. */
  offer?: { issuer: Principal; text: string };

  /** First team member to accept. */
  accepted?: Principal;
}

const edit = handler<{ detail: { value: string } }, Input>(
  ({ detail }, state) => {
    if (state.offer !== undefined) throw new Error("Offer already published.");
    state.draft = detail.value;
  },
);

const offer = handler<void, Input>((_, state, { issuer }) => {
  if (
    state.offer !== undefined || state.draft === undefined ||
    state.draft.trim() === ""
  ) {
    throw new Error("Enter a new offer.");
  }
  state.offer = { issuer, text: state.draft };
  state.publish();
  state.draft = "";
});

const accept = handler<void, Input>((_, state, { issuer }) => {
  if (
    !state.team.members.includes(issuer) || state.offer === undefined ||
    state.accepted !== undefined
  ) throw new Error("Acceptance refused.");
  state.accepted = issuer;
});

/** Team offer with a single acceptance checked against current membership. */
export const OfferHelp = pattern((state: PatternState<Input>, { viewer }) => {
  const { team, people, offer: published, accepted } = state;
  const names: { principal: Principal; name: string }[] = people ?? [];
  return {
    [UI]: published === undefined
      ? (
        <section>
          <cf-input
            aria-label="Offer"
            value={state.draft ?? ""}
            oncf-input={edit(state)}
          />
          <button type="button" onClick={offer(state)}>Offer</button>
        </section>
      )
      : (
        <section>
          <p>
            {names.find((person) => person.principal === published.issuer)
              ?.name ?? "Participant"} offers to {published.text}
          </p>
          <p>{team.name}</p>
          {accepted === undefined
            ? team.members.includes(viewer) && (
              <button type="button" onClick={accept(state)}>Accept</button>
            )
            : (
              <p>
                Accepted by{" "}
                {names.find((person) => person.principal === accepted)
                  ?.name ??
                  "Participant"}
              </p>
            )}
        </section>
      ),
  };
});
