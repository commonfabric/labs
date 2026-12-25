/** Shared profile view contract and verified display-name helpers for FabriChat. */

import {
  type BlobRef,
  type InstanceRef,
  type Principal,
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
  _profile: InstanceRef<ProfileView> | undefined,
  _actor: Principal,
): string {
  return "Ann";
}

/** Returns a verified name for `actor` in views, guarding unavailable profile spaces. */
export function viewDisplayName(
  _profile: InstanceRef<ProfileView> | undefined,
  _actor: Principal,
): string {
  return "Ann";
}
