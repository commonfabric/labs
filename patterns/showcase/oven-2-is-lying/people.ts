/** Who acts, and by what name the others know them. */

import {
  type BlobRef,
  type InstanceRef,
  isUnavailable,
  type Principal,
  principalOf,
} from "@commonfabric/pattern-language";

/**
 * What a profile space exports (`patterns/system/profile`). Nothing here reads
 * the picture, but a page that leaves the field out finds no profile.
 */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** Someone who works in or for the bakery. Their name is in their profile. */
export interface Person {
  principal: Principal;
  /** For example "night shift". */
  job: string;
}

/** Returns whether a row is about this person. */
export function isThem(one: Person, who: Principal): boolean {
  return one.principal === who;
}

/** Longest name that a pin or a note keeps. */
const LONGEST_NAME = 40;

/** Returns the name in a profile, or "" if it is not that person's own. A
 * handler calls this. */
export function nameIn(
  profile: InstanceRef<ProfileView> | undefined,
  who: Principal,
): string {
  if (profile === undefined) return "";
  const record = profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === who
    ? record.displayName.trim().slice(0, LONGEST_NAME)
    : "";
}

/** Returns the same for a view, and "" while the profile cannot be read. */
export function ownName(
  profile: InstanceRef<ProfileView> | undefined,
  viewer: Principal,
): string {
  if (profile === undefined || isUnavailable(profile.profile)) return "";
  const record = profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === viewer
    ? record.displayName.trim().slice(0, LONGEST_NAME)
    : "";
}

/** Returns whether a profile exists that cannot be read now. */
export function waitsFor(
  profile: InstanceRef<ProfileView> | undefined,
): boolean {
  return profile !== undefined && isUnavailable(profile.profile);
}

/** What a person without a readable name is called. */
const NAMELESS = "Someone";

/** Returns what the others see: the name, or the job without a name. */
export function known(name: string, job: string): string {
  if (name !== "") return name;
  return job === "" ? NAMELESS : `${NAMELESS} (${job})`;
}

/** Returns the first character of a word. An emoji takes two units of text. */
function firstOf(word: string): string {
  return word.slice(0, (word.codePointAt(0) ?? 0) > 0xffff ? 2 : 1);
}

/**
 * Returns the first letters of the first and the last name. The component
 * `cf-avatar` draws the same, but a server refuses to give it a name that only
 * the bakers may read.
 */
export function initialsOf(name: string): string {
  if (name === "" || name.startsWith(NAMELESS)) return "?";
  const words = name.split(" ");
  const last = words.length > 1 ? firstOf(words.at(-1) ?? "") : "";
  return `${firstOf(words.at(0) ?? "")}${last}`.toUpperCase();
}

/** Returns a name with the job of its owner, if there is one. */
export function withJob(name: string, job: string): string {
  return name === "" || job === "" ? known(name, job) : `${name}, ${job}`;
}
