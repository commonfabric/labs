import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import {
  atomsOutsideCeiling,
  type CfcConfClause,
  type CfcObservationMaxConfidentiality,
  clauseAlternatives,
} from "@commonfabric/runner/cfc";
import { clauseBearsReadFailedMarker } from "@commonfabric/runner/cfc/observation";
import { isObjectNotArray } from "@commonfabric/js-values/types";

/** Whether `atom` is a caveat, of one of `kinds` where they are given. */
const isCaveat = (atom: unknown, kinds?: readonly string[]): boolean =>
  isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Caveat &&
  typeof atom.kind === "string" &&
  (kinds === undefined || kinds.includes(atom.kind));

/**
 * The clauses of `confidentiality` a run may not observe: those outside its
 * read ceiling (`atomsOutsideCeiling`) that its observation policy does not
 * admit either. CFC §18.3 has every agent-kernel node declare an observation
 * policy beside its confidentiality ceiling, one that may admit caveat kinds.
 * Here the policy is `caveatKinds`, and it admits a clause made up of caveats
 * alone, one of them of a listed kind, whatever the caveat's source. A clause
 * with any other alternative, such as a principal, answers to the ceiling
 * alone, and one bearing the read-failed marker is never admitted.
 *
 * With no ceiling every clause is admitted, whatever the policy. A clause the
 * policy admits keeps its caveat: admission is not discharge.
 */
export const clausesOutsideObservationBound = (
  confidentiality: readonly CfcConfClause[],
  ceiling: CfcObservationMaxConfidentiality,
  caveatKinds: readonly string[] = [],
): readonly CfcConfClause[] => {
  const outside = new Set<unknown>(
    atomsOutsideCeiling(confidentiality, ceiling),
  );
  return confidentiality.filter((clause) => {
    const alternatives = clauseAlternatives(clause);
    return outside.has(clause) &&
      (clauseBearsReadFailedMarker(clause) ||
        !alternatives.every((atom) => isCaveat(atom)) ||
        !alternatives.some((atom) => isCaveat(atom, caveatKinds)));
  });
};

/**
 * Whether a run under `ceiling` and the observation policy `caveatKinds` may
 * observe `confidentiality`: no clause of it falls outside that bound
 * ({@link clausesOutsideObservationBound}). With no kinds this is the read
 * ceiling's own fit, `cfcObservationFitsCeiling`.
 */
export const cfcObservationFitsBound = (
  confidentiality: readonly CfcConfClause[],
  ceiling: CfcObservationMaxConfidentiality,
  caveatKinds?: readonly string[],
): boolean =>
  clausesOutsideObservationBound(confidentiality, ceiling, caveatKinds)
    .length === 0;
