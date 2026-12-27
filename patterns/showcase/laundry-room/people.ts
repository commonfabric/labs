/**
 * The people who use the laundry room, with the name and picture from the
 * profile in each person's own home. A change there shows here without another
 * event.
 */

import {
  type AuthoredByCurrentUser,
  type BlobRef,
  type InstanceRef,
  isUnavailable,
  type Principal,
  principalOf,
  type RepresentsCurrentUser,
} from "@commonfabric/pattern-language";

import type { Flat } from "./bookings.ts";

/** What a profile space exports (`patterns/system/profile`). */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** A signed-in person in their flat. */
export interface Resident {
  principal: RepresentsCurrentUser<Principal>;
  flat: number;

  /** The name on settling in, or "Flat 5" for a person without a profile. */
  name: AuthoredByCurrentUser<string>;
  profile?: InstanceRef<ProfileView>;

  /** Whether somebody who lives in the flat still has to let them in. */
  waiting?: boolean;
}

/** The name in a profile, if the profile is that person's own. */
export function nameIn(
  profile: InstanceRef<ProfileView> | undefined,
  person: Principal,
): string {
  if (profile === undefined) return "";
  const record = profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === person
    ? record.displayName.trim()
    : "";
}

/** The name that the viewer's own profile would show the neighbors. */
export function ownName(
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

/** The person's present name, or the one they settled in with. */
export function shownName(person: Resident): string {
  if (person.profile === undefined || isUnavailable(person.profile.profile)) {
    return person.name;
  }
  const record = person.profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === person.principal
    ? record.displayName
    : person.name;
}

/** The picture in the person's profile. */
export function face(person: Resident): BlobRef | undefined {
  if (person.profile === undefined || isUnavailable(person.profile.profile)) {
    return undefined;
  }
  const record = person.profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === person.principal
    ? record.picture
    : undefined;
}

/** The name of the example neighbor in a flat, or "" without one. */
export function exampleIn(flat: number, flats: Flat[]): string {
  return flats.find((f) => f.number === flat)?.name ?? "";
}

/** The names of the people who live in a flat. */
export function peopleIn(flat: number, residents: Resident[]): string {
  return residents.filter((r) => r.flat === flat && r.waiting !== true)
    .map((r) => shownName(r)).join(", ");
}

/** Names whoever is behind a door, and says so when it is an example. */
export function household(
  flat: number,
  flats: Flat[],
  residents: Resident[],
): string {
  const example = exampleIn(flat, flats);
  return example === "" ? peopleIn(flat, residents) : `${example} (example)`;
}
