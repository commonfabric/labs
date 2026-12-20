/** Reader-private state and the immutable identity of an invitation's creator. */

import {
  type Cfc,
  type CurrentPrincipal,
  handler,
  type Private,
  type RepresentsCurrentUser,
  type WriteAuthorizedBy,
} from "commonfabric";

/**
 * The originator's inbox: one value for the whole space, readable only by the
 * principal whose write creates it. It carries the label `Private<T>` does,
 * on a space-scoped cell, where `Private<T>` itself would read as state each
 * person has their own copy of.
 */
export type CreatorPrivate<T> = Private<T>;

/** Retains the creator's attestation without exposing a mutation operation. */
export const retainOriginator = handler<void, Record<string, never>>(() => {});

/** Stable creator attestation used by the host's sharing confirmation. */
export type OriginatorIdentity = RepresentsCurrentUser<
  Cfc<
    WriteAuthorizedBy<Record<string, never>, typeof retainOriginator>,
    { ownerPrincipal: CurrentPrincipal }
  >
>;
