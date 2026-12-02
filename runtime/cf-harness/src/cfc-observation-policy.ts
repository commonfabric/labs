import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import {
  atomsOutsideCeiling,
  type CfcConfClause,
  type CfcObservationMaxConfidentiality,
  clauseAlternatives,
} from "@commonfabric/runner/cfc";
import { clauseBearsReadFailedMarker } from "@commonfabric/runner/cfc/observation";
import { isObjectNotArray } from "@commonfabric/js-values/types";

/**
 * The clauses of `confidentiality` a run may not observe: those outside its
 * read ceiling (`atomsOutsideCeiling`) that its observation policy does not
 * admit either. CFC §18.3 has every agent-kernel node declare an observation
 * policy beside its confidentiality ceiling, one that may admit caveat kinds;
 * here the policy is `caveatKinds`, and it admits a clause any of whose
 * alternatives is a `Caveat` of one of those kinds, whatever the caveat's
 * source. That is the clause a ceiling listing every caveat of those kinds
 * would admit, so the fit stays the clause subsumption of §8.10.3. A clause
 * bearing the read-failed marker is never admitted.
 *
 * The policy admits nothing where there is no ceiling, since no ceiling
 * already admits every clause. A clause the policy admits keeps its caveat:
 * admission is not discharge.
 */
export const clausesOutsideObservationBound = (
  confidentiality: readonly CfcConfClause[],
  ceiling: CfcObservationMaxConfidentiality,
  caveatKinds: readonly string[] = [],
): readonly CfcConfClause[] => {
  const outside = new Set<unknown>(
    atomsOutsideCeiling(confidentiality, ceiling),
  );
  return confidentiality.filter((clause) =>
    outside.has(clause) &&
    (clauseBearsReadFailedMarker(clause) ||
      !clauseAlternatives(clause).some((atom) =>
        isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Caveat &&
        typeof atom.kind === "string" && caveatKinds.includes(atom.kind)
      ))
  );
};
