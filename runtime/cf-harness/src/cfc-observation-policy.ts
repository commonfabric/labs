import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import {
  atomsOutsideCeiling,
  type CfcConfClause,
  type CfcObservationMaxConfidentiality,
  clauseAlternatives,
} from "@commonfabric/runner/cfc";
import { clauseBearsReadFailedMarker } from "@commonfabric/runner/cfc/observation";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import { WEB_ACCOUNT_DATA_CLASS } from "./cfc-browsing.ts";

/**
 * A run's observation policy beside its read ceiling (CFC §18.3). The field
 * names are those of the fabric session's config and the tool context, which
 * carry the policy, so either one is a policy as it stands.
 */
export interface CfcObservationPolicy {
  /** The caveat kinds it admits, whatever each caveat's source. */
  cfcReadCaveatKinds?: readonly string[];

  /**
   * The person, as a DID, whose account data on any site it admits: a
   * `web-account-data` resource whose subject is this DID. The ceiling names
   * this person as a `User` principal.
   */
  cfcReadAccountDataOf?: string;
}

/** Whether `atom` is a caveat, of one of `kinds` where they are given. */
const isCaveat = (atom: unknown, kinds?: readonly string[]): boolean =>
  isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Caveat &&
  typeof atom.kind === "string" &&
  (kinds === undefined || kinds.includes(atom.kind));

/** Whether `atom` is `person`'s account data, on whatever site. */
const isAccountDataOf = (atom: unknown, person: string): boolean =>
  isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Resource &&
  atom.class === WEB_ACCOUNT_DATA_CLASS && atom.subject === person;

/**
 * The clauses of `confidentiality` a run may not observe: those outside its
 * read ceiling (`atomsOutsideCeiling`) that its observation policy does not
 * admit either. CFC §18.3 has every agent-kernel node declare an observation
 * policy beside its confidentiality ceiling, one that may admit caveat kinds.
 * Here the policy admits two kinds of clause:
 *
 * - a clause made up of caveats alone, one of them of a kind in
 *   `cfcReadCaveatKinds`, whatever the caveat's source;
 * - a clause made up of `cfcReadAccountDataOf`'s account data alone, on
 *   whatever site. Another person's account data is not admitted.
 *
 * A clause with any other alternative, such as a principal, answers to the
 * ceiling alone, and one bearing the read-failed marker is never admitted.
 *
 * With no ceiling every clause is admitted, whatever the policy. A clause the
 * policy admits keeps its caveat or resource: admission is not discharge.
 *
 * §18.3 names caveat kinds as what a policy admits; admitting account data is
 * a case it lacks, and specs#117 proposes the ruling. The admission is off
 * unless the run is given a person (`--admit-account-data-of`), so the default
 * is the pinned text's.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/117
export const clausesOutsideObservationBound = (
  confidentiality: readonly CfcConfClause[],
  ceiling: CfcObservationMaxConfidentiality,
  policy: CfcObservationPolicy = {},
): readonly CfcConfClause[] => {
  const { cfcReadCaveatKinds = [], cfcReadAccountDataOf } = policy;
  const outside = new Set<unknown>(
    atomsOutsideCeiling(confidentiality, ceiling),
  );
  const admitted = (alternatives: readonly unknown[]): boolean =>
    (alternatives.every((atom) => isCaveat(atom)) &&
      alternatives.some((atom) => isCaveat(atom, cfcReadCaveatKinds))) ||
    (cfcReadAccountDataOf !== undefined && alternatives.length > 0 &&
      alternatives.every((atom) =>
        isAccountDataOf(atom, cfcReadAccountDataOf)
      ));
  return confidentiality.filter((clause) =>
    outside.has(clause) &&
    (clauseBearsReadFailedMarker(clause) ||
      !admitted(clauseAlternatives(clause)))
  );
};

/**
 * Whether a run under `ceiling` and the observation policy `policy` may
 * observe `confidentiality`: no clause of it falls outside that bound
 * ({@link clausesOutsideObservationBound}). With an empty policy this is the
 * read ceiling's own fit, `cfcObservationFitsCeiling`.
 */
export const cfcObservationFitsBound = (
  confidentiality: readonly CfcConfClause[],
  ceiling: CfcObservationMaxConfidentiality,
  policy?: CfcObservationPolicy,
): boolean =>
  clausesOutsideObservationBound(confidentiality, ceiling, policy)
    .length === 0;
