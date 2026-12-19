// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Publishes the home owner's display name to readers of the home root. */

// deno-lint-ignore cf-package/no-self-import -- Use the compiled row authoring surface.
import {
  type AuthoredByCurrentUser,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  type RepresentsCurrentUser,
  UI,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

/** The home owner and their public display name. */
interface Profile {
  /** Identity attested when the owner creates the profile. */
  principal: RepresentsCurrentUser<Principal>;

  /** Display name editable by the owner. */
  name: AuthoredByCurrentUser<WriteAuthorizedBy<string, typeof save>>;
}

/** One durable profile and a private editor for each open tab. */
interface Home {
  /** The owner's profile, created on first save. */
  profiles: Default<Profile[], []>;

  /** Name awaiting confirmation. */
  draft: PerSession<Default<string, "">>;
}

const edit = handler<{ detail: { value: string } }, Pick<Home, "draft">>(
  ({ detail }, s) => {
    s.draft = detail.value;
  },
);

const save: (s: Home) => Verb<void> = handler<void, Home>(
  (_, s, { issuer }) => {
    const name = s.draft.trim();
    if (name === "") throw new Error("Enter a display name.");
    const current = s.profiles.at(0);
    if (current === undefined) {
      s.profiles.push({ principal: issuer, name });
    } else {
      if (current.principal !== issuer) {
        throw new Error("Only the owner can edit.");
      }
      current.name = name;
    }
    s.draft = "";
  },
);

/** Exports the authenticated viewer's profile from their private home. */
export const HomeRoot = pattern((s: PatternState<Home>, { viewer }) => {
  const current = s.profiles.at(0);
  const name = current !== undefined && current.principal === viewer
    ? current.name
    : "";
  return {
    profile: { principal: viewer, name },
    [UI]: (
      <section style="max-width:420px;margin:48px auto;padding:24px;border:1px solid currentColor;border-radius:16px">
        <h2>Your profile</h2>
        <p>
          {name === ""
            ? "Choose a name to use in your spaces."
            : "Display name · " + name}
        </p>
        <cf-input
          aria-label="Display name"
          placeholder="Display name"
          value={s.draft}
          oncf-input={edit(s)}
          oncf-submit={save(s)}
        />
        <button
          type="button"
          style="margin-top:12px;padding:10px 16px;border:0;border-radius:12px;cursor:pointer;background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)"
          onClick={save(s)}
        >
          Save name
        </button>
      </section>
    ),
  };
});
