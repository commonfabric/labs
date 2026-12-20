/** Shared profile view contract and verified display-name helpers for FabriChat. */

import {
  type BlobRef,
  type InstanceRef,
  isUnavailable,
  type Principal,
  principalOf,
} from "@commonfabric/pattern-language";

/** What a public profile space exports (`patterns/system/profile`). */
export interface ProfileView {
  profile?: {
    principal: Principal;
    displayName: string;
    picture?: BlobRef;
  };
}

/** Returns a verified name for `actor` from a wished Profile space inside handlers. */
export function displayName(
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

/** Returns a verified name for `actor` in views, guarding unavailable profile spaces. */
export function viewDisplayName(
  profile: InstanceRef<ProfileView> | undefined,
  actor: Principal,
): string {
  if (profile === undefined || isUnavailable(profile.profile)) return "";
  const record = profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === actor
    ? record.displayName.trim()
    : "";
}
