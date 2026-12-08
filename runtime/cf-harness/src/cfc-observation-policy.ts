import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import {
  atomsOutsideCeiling,
  type CfcConfClause,
  type CfcObservationMaxConfidentiality,
  type CfcSandboxResult,
  type CfcStreamObservation,
  clauseAlternatives,
  type IFCLabel,
} from "@commonfabric/runner/cfc";
import { clauseBearsReadFailedMarker } from "@commonfabric/runner/cfc/observation";
import { isObjectNotArray } from "@commonfabric/js-values/types";

/**
 * A run's observation policy beside its read ceiling (CFC §18.3). The field
 * names are those of the fabric session's config and the tool context, which
 * carry the policy, so either one is a policy as it stands.
 */
export interface CfcObservationPolicy {
  /** The caveat kinds it admits, whatever each caveat's source. */
  cfcReadCaveatKinds?: readonly string[];
}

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
 * Here the policy admits a clause made up of caveats alone, one of them of a
 * kind in `cfcReadCaveatKinds`, whatever the caveat's source. A clause with
 * any other alternative, such as a principal, answers to the ceiling alone,
 * and one bearing the read-failed marker is never admitted.
 *
 * With no ceiling every clause is admitted, whatever the policy. A clause the
 * policy admits keeps its caveat: admission is not discharge.
 */
export const clausesOutsideObservationBound = (
  confidentiality: readonly CfcConfClause[],
  ceiling: CfcObservationMaxConfidentiality,
  policy: CfcObservationPolicy = {},
): readonly CfcConfClause[] => {
  const { cfcReadCaveatKinds = [] } = policy;
  const outside = new Set<unknown>(
    atomsOutsideCeiling(confidentiality, ceiling),
  );
  const admitted = (alternatives: readonly unknown[]): boolean =>
    alternatives.every((atom) => isCaveat(atom)) &&
    alternatives.some((atom) => isCaveat(atom, cfcReadCaveatKinds));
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

/**
 * `result` as a run under `ceiling` and `policy` observes it. CFC §18.3: the
 * disposition of a tool output "as `observed` or `opaque` MUST be determined by
 * sink fit against that node's ceiling and observation policy". A channel the
 * sandbox reports as observed stays observed where its label, and the label of
 * each of its segments, fits that bound ({@link cfcObservationFitsBound}). It
 * becomes opaque otherwise, keeping its label and nothing of its content, not
 * even its length. An opaque or denied channel stays as it is.
 */
export const disposeCfcSandboxResult = (
  result: CfcSandboxResult,
  ceiling: CfcObservationMaxConfidentiality,
  policy?: CfcObservationPolicy,
): CfcSandboxResult => {
  const fits = (labels: readonly IFCLabel[]): boolean =>
    labels.every((label) =>
      cfcObservationFitsBound(label.confidentiality ?? [], ceiling, policy)
    );
  const stream = (observation: CfcStreamObservation): CfcStreamObservation =>
    observation.policy !== "observed" ||
      fits([
        observation.label,
        ...observation.segments.map((segment) => segment.label),
      ])
      ? observation
      : {
        channel: observation.channel,
        policy: "opaque",
        label: observation.label,
      };
  const { exitCode } = result;
  return {
    ...result,
    stdout: stream(result.stdout),
    stderr: stream(result.stderr),
    exitCode: exitCode.policy !== "observed" || fits([exitCode.label])
      ? exitCode
      : { policy: "opaque", label: exitCode.label },
  };
};
