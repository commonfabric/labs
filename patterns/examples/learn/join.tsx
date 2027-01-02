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
  handler,
  type InstanceRef,
  myRole,
  pattern,
  type PatternState,
  UI,
  type Verb,
  type Wish,
} from "@commonfabric/pattern-language";

import {
  nameIn,
  type People,
  type Person,
  type ProfileView,
} from "./people.ts";

/**
 * Adds the sender to the page: under the name in their profile, or under the
 * name that they type. Somebody who joins again changes how they appear. The
 * controls below offer only the first time, so that they take no room later.
 *
 * A person may have a private profile, whose name they may read and others may
 * not. The server refuses to store such a name where others can read it, so a
 * page always has to offer a field for a name too.
 */
export const join = handler<{ name?: string }, People>(
  ({ name = "" }, s, { issuer }) => {
    const typed = name.trim();
    const shown = typed === "" ? nameIn(s.profile, issuer) : typed;
    if (shown === "") throw new Error("Enter your name first.");
    const profile = typed === "" ? s.profile : undefined;
    const me = s.people.find((p) => p.principal === issuer);
    if (me === undefined) {
      s.people.push({ principal: issuer, name: shown, profile });
    } else {
      me.name = shown;
      me.profile = profile;
    }
  },
);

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
              <div style="display:grid;gap:0.25rem">
                <cf-button
                  color="primary"
                  variant="solid"
                  size="lg"
                  onClick={() => s.join({})}
                >
                  Join as {ownName}
                </cf-button>
                <small style="color:var(--cf-theme-color-text-muted)">
                  If your profile is private, type a name below instead.
                </small>
              </div>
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
      </div>
    ),
  };
});
