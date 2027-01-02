/**
 * The people on a shared page, under the names from their own profiles.
 *
 * Three things belong together here:
 *
 * - A principal is the identity that a person is signed in with. The server
 *   knows who sent an event, so nobody can act as somebody else. A principal is
 *   a key and has no name that a person would recognize.
 * - A profile is a small page on which a person keeps their own name and
 *   picture. A person's home offers it to the pages that they open.
 * - A `Person` is a row that connects the two for one page.
 *
 * Everybody chooses their own name, so two people can have the same one. Compare
 * people by `principal` and never by name.
 */

import {
  type BlobRef,
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  type Principal,
  principalOf,
  type Wish,
} from "@commonfabric/pattern-language";

/** What a page can read of a profile. */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** Somebody who has joined the page. */
export interface Person {
  principal: Principal;

  /** The name on joining, for when there is no profile or it cannot be read. */
  name: string;

  /** A reference, so a new name in the profile shows here too. */
  profile?: InstanceRef<ProfileView>;
}

/** The part of a page's state that `join()` uses. */
export interface People {
  /**
   * A wish asks for something by name instead of by address. This one asks the
   * home of whoever looks at the page, so each viewer gets their own profile.
   * It is `undefined` for a person who has none.
   */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;

  people: Default<Person[], []>;
}

/**
 * The name in a profile, or "" without one.
 *
 * `principalOf()` reads from the stored value whom the server recorded as the
 * person behind it. A profile that belongs to somebody else therefore gives no
 * name.
 */
export function nameIn(
  profile: InstanceRef<ProfileView> | undefined,
  owner: Principal,
): string {
  // Ask first. A home or a profile may still be loading or may be private.
  if (isUnavailable(profile) || profile === undefined) return "";
  if (isUnavailable(profile.profile)) return "";
  const card = profile.profile;
  if (card === undefined) return "";
  const subject = principalOf(card.principal, "represents-principal");
  return subject === owner ? card.displayName.trim() : "";
}

/** The name to show for a person: from their profile, or as they joined. */
export function nameOf(person: Person): string {
  const current = nameIn(person.profile, person.principal);
  return current === "" ? person.name : current;
}

/** The picture in a person's profile, if there is one. */
export function pictureOf(person: Person): BlobRef | undefined {
  // nameIn() is "" unless the profile can be read and belongs to the person.
  if (nameIn(person.profile, person.principal) === "") return undefined;
  return person.profile?.profile?.picture;
}

/**
 * Adds the sender to the page: under the name in their profile, or under the
 * name that they type. Somebody who joins again changes how they appear.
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
