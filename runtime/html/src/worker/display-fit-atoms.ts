/**
 * The part of a display's fit decided from the labels alone (CFC §8.10.6): a
 * ceiling, the atoms it admits, and the fit of a display that no authored policy
 * covers. It consults no exchange rule, membership, or module policy, which is
 * what `display-fit.ts` adds and what makes that module read cells and the
 * runtime. A reader outside the runtime that shows a stored value decides by
 * this code without loading those.
 */

import { CFC_ATOM_TYPE, type CfcAtom } from "@commonfabric/api/cfc";
import { uniqueCfcAtoms } from "@commonfabric/memory/v2/cfc-clause-identity";
import { clauseAlternatives } from "@commonfabric/memory/v2/cfc-release-authority";
import type {
  CfcConfClause,
  CfcLabelView,
  IFCLabel,
} from "@commonfabric/runner/cfc";
import { defaultDisplayCeiling } from "@commonfabric/runner/cfc/default-display-ceiling";
import {
  atomsOutsideCeiling,
  CFC_LABEL_READ_FAILED_ATOM,
  clauseBearsReadFailedMarker,
} from "@commonfabric/runner/cfc/observation";
import { readConsumesEntry } from "@commonfabric/runner/cfc/observation-classes";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { isObjectOrArray } from "@commonfabric/js-values/types";

import {
  normalizeRenderConfidentialityCeiling,
  type RenderPolicy,
} from "./types.ts";

/**
 * The policy a display decision starts from at the root, before any authored
 * boundary narrows it: the host's default ceiling when one is configured
 * (spec §8.10.6), or `undefined` for none, when nothing is gated. A malformed
 * ceiling reads as the empty one, which admits public content only, rather
 * than as none.
 */
export function rootRenderPolicyFor(
  configured: unknown,
): RenderPolicy | undefined {
  const ceiling = normalizeRenderConfidentialityCeiling(configured);
  return ceiling === undefined ? undefined : {
    declassifyConfidentiality: [],
    maxConfidentiality: [...(ceiling.atoms ?? [])],
    caveatKindAllow: [...(ceiling.caveatKinds ?? [])],
  };
}

/**
 * Per-atom admission under a render policy. The read-failure marker is
 * ungrantable: it means "the label could not be read", so neither author
 * declassification nor a ceiling entry, even one naming the exported marker
 * string, may admit it. Every other atom checks declassification first, then
 * the ceiling.
 */
export function atomRenderableUnderPolicy(
  atom: unknown,
  policy: RenderPolicy,
): boolean {
  if (deepEqual(atom, CFC_LABEL_READ_FAILED_ATOM)) {
    return false;
  }
  if (
    policy.declassifyConfidentiality.some((declassified) =>
      deepEqual(declassified, atom)
    )
  ) {
    return true;
  }
  return canRenderConfidentialityAtom(atom, policy);
}

/**
 * Whether `atom` sits under `policy`'s ceiling: listed in it, or a caveat of a
 * kind the policy's caveat-kind allowance admits (spec §8.10.6). Admission is
 * not discharge: the caveat stays on the value.
 */
export function canRenderConfidentialityAtom(
  atom: unknown,
  policy: RenderPolicy,
): boolean {
  const max = normalizeAtomBound(policy.maxConfidentiality);
  if (max === undefined) {
    return true;
  }
  if (max.some((allowed) => deepEqual(allowed, atom))) {
    return true;
  }
  const kinds = policy.caveatKindAllow;
  return kinds !== undefined && kinds.length > 0 &&
    isObjectOrArray(atom) && atom.type === CFC_ATOM_TYPE.Caveat &&
    typeof atom.kind === "string" && kinds.includes(atom.kind);
}

/** A ceiling's atoms, deduplicated, or undefined for no ceiling. */
export function normalizeAtomBound(
  labels: readonly unknown[] | undefined,
): readonly CfcConfClause[] | undefined {
  if (labels === undefined) {
    return undefined;
  }
  return uniqueCfcAtoms(labels);
}

/**
 * The integrity a read of the value at the root of `labelView` consumes. An
 * entry describing a link the value was once reached through, rather than
 * the value, contributes none.
 */
export function integrityLabels(labelView: CfcLabelView): readonly CfcAtom[] {
  return uniqueCfcAtoms(
    labelView.entries.flatMap((entry) =>
      entry.path.length === 0 && readConsumesEntry("value", entry)
        ? [...(entry.label.integrity ?? [])]
        : []
    ),
  );
}

/**
 * Whether `policy` admits `confidentiality`, fitted by clause subsumption
 * (spec §8.10.3, `atomsOutsideCeiling`): a clause of alternatives fits when
 * one of its alternatives sits under the ceiling, so `anyOf(User(p), X)` fits
 * a ceiling naming `p`. Each clause still outside the ceiling gets a
 * last-chance check, as every clause does under no ceiling at all: the
 * read-failure marker, in either its plain or its committed form, is
 * ungrantable, and author
 * declassification and the caveat-kind allowance admit only bare atoms, which
 * a clause of alternatives never matches, except that declassifying one
 * alternative releases the clause. A render fits a label by this once the
 * exchange rules have resolved it, and a display no authored policy covers
 * fits a label by it as stored.
 */
export function confidentialityFitsPolicy(
  confidentiality: readonly CfcConfClause[],
  policy: RenderPolicy,
): boolean {
  // With no ceiling every clause gets the last-chance check, so that the
  // read-failure marker is refused there too.
  const offending = policy.maxConfidentiality === undefined
    ? confidentiality
    : atomsOutsideCeiling(confidentiality, policy.maxConfidentiality);
  for (const clause of offending) {
    if (clauseBearsReadFailedMarker(clause)) {
      return false;
    }
    if (
      policy.declassifyConfidentiality.some((declassified) =>
        deepEqual(declassified, clause) ||
        clauseAlternatives(clause).some((alternative) =>
          deepEqual(declassified, alternative)
        )
      )
    ) {
      continue;
    }
    if (canRenderConfidentialityAtom(clause, policy)) {
      continue;
    }
    return false;
  }
  return true;
}

/**
 * The audience of a Shelf that shows each viewer their own: the atoms of
 * `ceiling` that name one person, `User(<principal>)`. The ceiling's other
 * entries for the acting user are left out, since a personal space can have
 * readers besides its owner and a bare DID is not a principal atom. A ceiling
 * naming no one gives the empty audience, under which only markup renders.
 */
export function viewerAudienceOf(
  ceiling: readonly CfcConfClause[] | undefined,
): readonly CfcConfClause[] {
  return (ceiling ?? []).filter((atom) =>
    isObjectOrArray(atom) && "type" in atom &&
    atom.type === CFC_ATOM_TYPE.User && "subject" in atom &&
    typeof atom.subject === "string"
  );
}

/**
 * Whether `confidentiality` admits no reader outside `audience`: one of its
 * clauses has every alternative in the audience. A label's readers have to
 * satisfy every clause, so one such clause bounds them. The test is
 * sufficient and not necessary, and it is made on the clauses as given, so a
 * caller that wants who can read a stored value passes its label as stored
 * and not as an exchange rule rewrote it for one viewer. No clause at all
 * admits everyone.
 */
export function confidentialityWithinAudience(
  confidentiality: readonly CfcConfClause[],
  audience: readonly CfcConfClause[],
): boolean {
  return confidentiality.some((clause) => {
    const alternatives = clauseAlternatives(clause);
    return alternatives.length > 0 &&
      alternatives.every((alternative) =>
        audience.some((member) => deepEqual(member, alternative))
      );
  });
}

/** Whether a value with a label may be shown on a display. */
export type LabelDisplayFit = (label: IFCLabel) => boolean;

/**
 * The fit of a display that no authored policy covers, whose audience is
 * `owner` (§8.10.6): a label fits the default display ceiling built for
 * that audience by clause subsumption ({@link confidentialityFitsPolicy}), so
 * a clause of alternatives fits when one of them names the owner. It runs no
 * exchange rule, so a space the owner reads is not admitted, and the fit is
 * never wider than a render's, which runs those rules first. A clause with an
 * alternative that is the read-failure marker never fits. With no owner,
 * only a label naming no one fits, which any display may show. A label too
 * malformed to fit at all does not fit.
 */
export function defaultDisplayFit(owner?: string): LabelDisplayFit {
  const policy = rootRenderPolicyFor(
    owner === undefined
      ? { atoms: [], caveatKinds: [] }
      : defaultDisplayCeiling(owner),
  );
  return (label) => {
    try {
      return policy !== undefined &&
        confidentialityFitsPolicy(label.confidentiality ?? [], policy);
    } catch {
      return false;
    }
  };
}
