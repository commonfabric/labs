/** The people who keep a map or a line, as their own profiles name them. */

import {
  type BlobRef,
  type InstanceRef,
  isUnavailable,
  type Principal,
  principalOf,
  type RepresentsCurrentUser,
} from "@commonfabric/pattern-language";

/**
 * What a profile exports (`patterns/system/profile`). The runtime refuses a
 * profile unless every field of the record is declared, so `picture` is here
 * although a page cannot show it.
 */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** A person who opened a given line. */
export interface Keeper {
  /** The runtime vouches that this person made the row. */
  principal: RepresentsCurrentUser<Principal>;
  /** The name in their profile then. Empty if they had none. */
  name: string;
}

/**
 * The name in the profile of `actor`, or "" for a person without one. This is
 * for handlers. If the profile cannot be read, the runtime refuses the event.
 */
export function profileName(
  profile: InstanceRef<ProfileView> | undefined,
  actor: Principal,
): string {
  if (profile === undefined) return "";
  const record = profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === actor
    ? record.displayName.trim()
    : "";
}

/** The same for views, which show "" while the profile cannot be read. */
export function shownName(
  profile: InstanceRef<ProfileView> | undefined,
  viewer: Principal,
): string {
  if (profile === undefined || isUnavailable(profile.profile)) return "";
  const record = profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === viewer
    ? record.displayName.trim()
    : "";
}

/** One or two letters that stand for a person: `BF` for Bruno Ferrer. */
export function initials(name: string): string {
  const words = name.trim().split(" ");
  const last = words.length > 1 ? words.at(-1) ?? "" : "";
  return `${(words.at(0) ?? "").slice(0, 1)}${last.slice(0, 1)}`.toUpperCase();
}
