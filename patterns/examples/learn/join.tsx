/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The controls with which somebody joins a page, under the name from their
 * profile or under one that they type. 21 and the later examples with `People`
 * use it as an element. It shows nothing to a person who can only read.
 *
 * It is a pattern of its own because a profile can be private. Everything that
 * a pattern computes after it has looked at a private value counts as private
 * too, and a private value cannot go to every place. Here only these controls
 * look at the profile, so the page around them is not affected.
 */

import {
  type InstanceRef,
  myRole,
  pattern,
  type PatternState,
  UI,
  type Verb,
  type Wish,
} from "@commonfabric/pattern-language";

import { nameIn, type Person, type ProfileView } from "./people.ts";

interface JoinInput {
  /** Why somebody would join, as a sentence. */
  why: string;

  people: Person[];

  /** The profile of whoever looks at the page. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;

  join: Verb<{ name?: string }>;
}

export const Join = pattern((s: PatternState<JoinInput>, { viewer }) => {
  const role = myRole();
  const canJoin = role === "owner" || role === "writer";
  const me = s.people.find((person) => person.principal === viewer);
  const ownName = nameIn(s.profile, viewer);
  return {
    [UI]: (
      // With this style the element takes no room of its own if it is empty.
      <div style="display:contents">
        {canJoin && me === undefined && (
          <section
            aria-label="Join"
            style="display:grid;gap:0.75rem;max-width:34rem"
          >
            <p style="margin:0">{s.why}</p>
            {ownName !== "" && (
              <cf-button
                color="primary"
                variant="solid"
                size="lg"
                onClick={() => s.join({})}
              >
                Join as {ownName}
              </cf-button>
            )}
            <cf-message-input
              aria-label="Your name"
              placeholder={ownName === ""
                ? "Your name"
                : "Or under another name"}
              buttonText="Join"
              oncf-send={(e) => s.join({ name: e.message })}
            />
          </section>
        )}
        {me !== undefined && me.profile === undefined && ownName !== "" && (
          <div>
            <cf-button variant="ghost" size="sm" onClick={() => s.join({})}>
              Use the name in my profile, {ownName}
            </cf-button>
          </div>
        )}
      </div>
    ),
  };
});
