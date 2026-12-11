/**
 * The fit of a display sink's labels against a render policy (CFC §8.10.6):
 * the decision a render makes for each read that reaches the page, and that a
 * host's own read of a cell has to pass as well. It is a set of functions over
 * the policy and the sources the decision consults, rather than a part of the
 * reconciler, so that every display sink in the worker decides by the same
 * code: the reconciler for what it renders, and the worker for what the host
 * reads.
 *
 * What a decision consults beyond the labels themselves arrives as
 * {@link DisplayFitSources}: the exchange-rule resolver that rewrites a label
 * before the fit, and the providers a decision subscribes to so that it is
 * made again when the membership or a module policy its labels name changes.
 */

import type { CfcAtom } from "@commonfabric/api/cfc";
import {
  areLinksSame,
  type Cancel,
  type Cell,
  ContextualFlowControl,
  type JSONSchema,
  type SinkConsumedLabel,
} from "@commonfabric/runner";
import type { CfcConfClause } from "@commonfabric/runner/cfc";
import {
  CFC_LABEL_READ_FAILED_ATOM,
  type CfcLabelView,
  type CfcLabelViewSource,
  cfcLabelViewSourceForCell,
  exchangeEachObservation,
  type ExchangeRuleKind,
  membershipSpacesInConfidentiality,
  modulePolicyRefsInConfidentiality,
  type RenderConfidentialityResolver,
  type SpaceMembershipProvider,
} from "@commonfabric/runner/cfc";
import { getLogger } from "@commonfabric/logger";

import {
  atomRenderableUnderPolicy,
  confidentialityFitsPolicy,
  confidentialityWithinAudience,
  integrityLabels,
} from "./display-fit-atoms.ts";
import type { RenderPolicy, WorkerReconcilerOptions } from "./types.ts";

export {
  atomRenderableUnderPolicy,
  canRenderConfidentialityAtom,
  confidentialityFitsPolicy,
  confidentialityWithinAudience,
  defaultDisplayFit,
  integrityLabels,
  type LabelDisplayFit,
  normalizeAtomBound,
  rootRenderPolicyFor,
  viewerAudienceOf,
} from "./display-fit-atoms.ts";

const logger = getLogger("display-fit", { enabled: false, level: "debug" });

/**
 * What a display decision consults beyond the labels it fits: the resolver
 * that rewrites a label through the display boundary's exchange rules before
 * the fit, and the sources whose changes can change the decision, which a
 * {@link FitWatch} subscribes to. A source left out is one the decision does
 * without: no resolver fits labels by exact match, and no provider leaves a
 * decision unrevisited when what it would watch changes, which still decides
 * soundly on what has synced.
 */
export type DisplayFitSources = {
  readonly resolveConfidentiality?: RenderConfidentialityResolver;
  readonly membership?: Pick<
    SpaceMembershipProvider,
    "readerRole" | "subscribe"
  >;
  readonly modulePolicies?: WorkerReconcilerOptions["modulePolicySource"];
};

/**
 * The label a display decision was made on, as a denial reports it: a cell's
 * stored label (`stored`), the one its schema declares (`schema`), a read's
 * consumed labels (`consumed`), or none it could read (`unreadable`). Labels
 * could not be read where a read reports no consumed labels, as one reaching
 * a document whose stored envelope this build cannot interpret does, where a
 * cell's own labels cannot be resolved, and where its schema cannot be walked
 * for the labels it declares.
 */
export type RenderLabelSummary = {
  labelSource: "stored" | "schema" | "consumed" | "unreadable";
  confidentiality: readonly CfcConfClause[];
  integrity: readonly CfcAtom[];

  /**
   * Set when what refused is a Shelf's audience: the value can be read by
   * someone the Shelf does not name, whatever the ceiling makes of it.
   */
  outsideAudience?: true;
};

/** The decision on a read whose labels could not be read at all. */
export const UNREADABLE_LABELS: RenderLabelSummary = Object.freeze({
  labelSource: "unreadable",
  confidentiality: Object.freeze([]),
  integrity: Object.freeze([]),
});

/**
 * How a decision that is made again watches what it consulted: each label it
 * fits names documents its outcome depends on, such as a space's membership
 * or a module policy's manifest, and the watch subscribes to each, once, so
 * that the decision is made again when one changes. It holds the documents
 * already watched, the cancel group the watches join, and what to run when
 * one changes. Every entry point of the fit takes one, and watches what that
 * entry point fits; a decision made once and not again is given none.
 */
export type FitWatch = {
  readonly watched: Set<string>;
  readonly addCancel: (cancel: Cancel) => void;
  reeval: () => void;
};

/**
 * Whether `policy` admits every cell, having no ceiling to fit and no Shelf
 * audience to hold what it shows to.
 */
export function admitsEverything(policy: RenderPolicy): boolean {
  return policy.maxConfidentiality === undefined &&
    policy.declassifyConfidentiality.length === 0 &&
    policy.privateAudience === undefined;
}

/**
 * What keeps the Shelf audience of `policy` from admitting what `reads`
 * show, or undefined when it admits them or the policy names no audience.
 * Each read of a document's payload has to be covered by a stored clause
 * that admits no reader outside the audience
 * (`confidentialityWithinAudience()`), in the label in force at the path it
 * was made at and in the label in force at each labeled path below it that
 * it took in. The reads are fitted one by
 * one and as stored: the labels they consumed are a join, which holds the
 * clauses of the most restricted part read and is silent about a part with
 * no label, and an exchange rule rewrites a clause naming a space into one
 * naming the viewer for each of the space's readers. Reads that reported no
 * labels refuse, and so does a value behind which no payload was read, since
 * nothing then says who can read it.
 *
 * `markup` says the reads delivered a part of the view itself: a view node,
 * or text stored in one. A pattern's view is stored in documents its setup
 * writes, which carry no label, so a read of markup that no stored entry
 * labels is admitted as the pattern's own source. A read of markup that an
 * entry does label, as the output of a computation over labeled data is, is
 * held to the audience like any other. What this leaves open is a pattern
 * that copies an unlabeled value into its markup as literal content.
 */
export function audienceRefusal(
  reads: readonly (SinkConsumedLabel | undefined)[],
  policy: RenderPolicy,
  markup = false,
): RenderLabelSummary | undefined {
  const audience = policy.privateAudience;
  if (audience === undefined) return undefined;
  if (reads.some((read) => read === undefined)) {
    return { ...UNREADABLE_LABELS, outsideAudience: true };
  }
  const payload = reads.flatMap((read) => read?.payloadReads() ?? []);
  // SPEC-PENDING https://github.com/commonfabric/specs/pull/124 §8.10.6 gives a display one audience, the acting user, and a ceiling to fit; a display region that declares an audience and admits only what no one outside it can read is not in it.
  if (
    payload.length > 0 &&
    payload.every((read) =>
      confidentialityWithinAudience(read.covering, audience) &&
        read.parts.every((part) =>
          confidentialityWithinAudience(part, audience)
        ) ||
      // CFC debt: unlabeled markup is admitted by its shape. Real CFC would
      // admit it on an integrity claim the runtime mints on a view document,
      // naming the pattern that wrote it; no such claim exists. "CFC debt:
      // the markup rule" in docs/specs/cfc-render-boundary-composition.md
      // lists what this admits beyond a pattern's own source.
      markup && !read.labeled
    )
  ) {
    return undefined;
  }
  return {
    labelSource: "consumed",
    confidentiality: reads.flatMap((read) => read?.confidentiality ?? []),
    integrity: [],
    outsideAudience: true,
  };
}

/**
 * The label that keeps `policy` from admitting what `reads` of `cell` show,
 * or undefined when the policy admits it. The policy has to admit both the
 * labels the reads consumed, which reach every document a read passed
 * through, including one behind a link crossed part way along the path, and
 * the labels at `cell`'s own node, as {@link cellLabelRefusal} fits them,
 * which include those its ancestors' labels cover (see
 * {@link nodeLabelSources}). What lies below `cell` is fitted as the reads
 * consumed it, so a read that stops short of a labeled field is not refused
 * for that field, and one that reaches it is (spec §8.10.6: a display
 * boundary evaluates the consumed labels). A read that reports no consumed
 * labels counts as consuming the marker no policy admits, and reads that
 * consumed none are fitted by the cell's schema. A refusal names the schema
 * as its source when what the schema declares refused, and names the labels
 * as unreadable when a read reported none or the schema could not be walked
 * for its labels.
 */
export function readRefusal(
  cell: Cell<unknown>,
  reads: readonly (SinkConsumedLabel | undefined)[],
  policy: RenderPolicy,
  sources: DisplayFitSources,
  watch?: FitWatch,
  markup = false,
): RenderLabelSummary | undefined {
  if (admitsEverything(policy)) return undefined;
  const outside = audienceRefusal(reads, policy, markup);
  if (outside !== undefined) return outside;
  const confidentiality = reads.flatMap((read) =>
    read?.confidentiality ?? [CFC_LABEL_READ_FAILED_ATOM]
  );
  const integrity = reads.flatMap((read) => read?.integrity ?? []);
  const spaces = reads.flatMap((read) =>
    [...(read?.modulePolicySpaces.values() ?? [])].flatMap((set) => [...set])
  );
  if (confidentiality.length === 0) {
    const declared = schemaLabelsOf(cell);
    return schemaAdmits(declared, policy)
      ? cellLabelRefusal(cell, nodeLabelSources(cell), policy, sources, watch)
      : schemaRefusal(declared, integrity);
  }
  // The reads behind one rendered value are one access. Its clauses are
  // watched as read, since the exchange at each location may consult a
  // membership or a manifest for a clause the fit below no longer sees.
  if (watch !== undefined) {
    watchLabelSources(confidentiality, spaces, watch, sources);
  }
  const access = exchangedAccessLabel(
    confidentiality,
    integrity,
    reads,
    () => spaces,
    policy,
    sources,
  );
  return canRenderLabelUnderPolicy(
      access.confidentiality,
      access.integrity,
      () => spaces,
      policy,
      sources,
      watch,
      "not-value-intrinsic",
    )
    ? cellLabelRefusal(cell, nodeLabelSources(cell), policy, sources, watch)
    : {
      labelSource: reads.some((read) => read === undefined)
        ? "unreadable"
        : "consumed",
      confidentiality,
      integrity: access.integrity,
    };
}

/** The information-flow atoms a cell's schema declares, as read from it. */
type SchemaLabels = {
  readonly atoms: readonly unknown[];

  /** Whether the schema could not be walked for its labels at all. */
  readonly readFailed: boolean;
};

/** Whether `policy` admits what `declared` says the cell's schema declares. */
function schemaAdmits(declared: SchemaLabels, policy: RenderPolicy): boolean {
  return !declared.readFailed &&
    declared.atoms.every((atom) => atomRenderableUnderPolicy(atom, policy));
}

/**
 * The refusal of a read by its cell's schema, `declared`, which names the
 * labels unreadable where the schema could not be walked for them, and the
 * schema otherwise, even where what it declares is the read-failure marker,
 * as a runtime secret's schema does.
 */
function schemaRefusal(
  declared: SchemaLabels,
  integrity: readonly CfcAtom[],
): RenderLabelSummary {
  return declared.readFailed ? { ...UNREADABLE_LABELS, integrity } : {
    labelSource: "schema",
    confidentiality: declared.atoms as readonly CfcConfClause[],
    integrity,
  };
}

/**
 * `cell`'s labels as {@link cellLabelSources} reads them, each view narrowed
 * to the entries at the node it was read at. A cell's label view holds an
 * entry for each labeled path at or below the cell, and folds what its
 * ancestors' labels cover into the entries at the node itself, so these are
 * the labels of the node and of every ancestor, and none of what lies below
 * it. A view whose entries all lie below the node narrows to an empty one,
 * not to none: the cell is labeled, at its fields, and what a read takes in
 * of those is fitted as the read consumed it, not by the schema a cell with
 * no label falls back to.
 */
function nodeLabelSources(
  cell: Cell<unknown>,
): CfcLabelViewSource[] | undefined {
  return cellLabelSources(cell)?.map((source) =>
    source.view === undefined ? source : {
      ...source,
      view: {
        ...source.view,
        entries: source.view.entries.filter((entry) => entry.path.length === 0),
      },
    }
  );
}

/**
 * The label the reads behind one rendered value consumed, as a release
 * boundary evaluates it (spec §5.3, §4.6.3): the value-intrinsic rules run at
 * each location the reads consumed, on that location's own evidence, through
 * the resolver among `sources` (`exchangeEachObservation()`), and the result
 * carries the class-aware join of the locations' integrity (§3.1.6.2), over
 * which the other rules then run. With no resolver or no ceiling the label is
 * fitted atom by atom, which reads no integrity, and with none of it consumed
 * no rule could fire; either way the label is the one the reads consumed.
 */
function exchangedAccessLabel(
  confidentiality: readonly CfcConfClause[],
  integrity: readonly CfcAtom[],
  reads: readonly (SinkConsumedLabel | undefined)[],
  spaces: () => readonly string[],
  policy: RenderPolicy,
  sources: DisplayFitSources,
): {
  confidentiality: readonly CfcConfClause[];
  integrity: readonly CfcAtom[];
} {
  const resolve = sources.resolveConfidentiality;
  if (
    resolve === undefined || policy.maxConfidentiality === undefined ||
    integrity.length === 0
  ) {
    return { confidentiality, integrity };
  }
  return exchangeEachObservation(
    confidentiality,
    reads.flatMap((read) => read?.locations() ?? []),
    (clauses, evidence) =>
      resolve({
        confidentiality: clauses,
        integrity: evidence,
        spaces,
        rules: "value-intrinsic",
      }),
  );
}

/** Whether `policy` admits `cell`'s labels, as {@link cellLabelRefusal} decides. */
export function canRenderCellUnderPolicy(
  cell: Cell<unknown>,
  policy: RenderPolicy,
  sources: DisplayFitSources,
  watch?: FitWatch,
): boolean {
  return admitsEverything(policy) ||
    cellLabelRefusal(cell, cellLabelSources(cell), policy, sources, watch) ===
      undefined;
}

/**
 * The label of `cell` that keeps `policy` from admitting it, or undefined
 * when the policy admits each of `labelSources`, the cell's labels as
 * {@link cellLabelSources} reads them. Each is fitted separately, through
 * {@link canRenderLabelUnderPolicy}. Labels that could not be read refuse. A
 * cell with no label is fitted by its schema's information-flow constraint,
 * atom by atom, since that constraint is not the data label and does not
 * carry the runtime `Space(...)` principals exchange resolution targets.
 */
export function cellLabelRefusal(
  cell: Cell<unknown>,
  labelSources: readonly CfcLabelViewSource[] | undefined,
  policy: RenderPolicy,
  sources: DisplayFitSources,
  watch?: FitWatch,
): RenderLabelSummary | undefined {
  if (
    labelSources === undefined ||
    labelSources.some((source) => source.readFailed)
  ) {
    return UNREADABLE_LABELS;
  }
  if (labelSources.every((source) => source.view === undefined)) {
    const declared = schemaLabelsOf(cell);
    return schemaAdmits(declared, policy)
      ? undefined
      : schemaRefusal(declared, []);
  }
  // A stored label is fitted on the integrity at its root. A label view
  // carries no origin, folds an ancestor's entry in beside a narrower cell's
  // own, and merges a linked target's view into the slot's, so it cannot be
  // resolved location by location as the reads behind a value are.
  for (const { view, spaces } of labelSources) {
    if (view === undefined) continue;
    const confidentiality = confidentialityLabels(view);
    const integrity = integrityLabels(view);
    if (
      !canRenderLabelUnderPolicy(
        confidentiality,
        integrity,
        () => spaces,
        policy,
        sources,
        watch,
      )
    ) {
      return { labelSource: "stored", confidentiality, integrity };
    }
  }
  return undefined;
}

/**
 * The CFC labels of `cell`, each with the spaces of the documents it was read
 * from, where a module policy the label selects has its manifest (spec
 * §4.4.1): the cell's own label, which includes a label its handle carries,
 * and, when its path resolves through links to another place, the label
 * there, which reflects every link the resolution followed (spec §8.2.7).
 * The place is the resolved target's stored address, where the labels a
 * dereference consumes are read (spec §8.2.4); an inline array element is
 * named there rather than by a snapshot of its content, which stores no
 * label. {@link cellLabelRefusal} fits each separately, so integrity
 * evidence in one does not discharge a clause of the other. Undefined when
 * the labels cannot be read, as when the resolution throws.
 */
export function cellLabelSources(
  cell: Cell<unknown>,
): CfcLabelViewSource[] | undefined {
  try {
    const own = cfcLabelViewSourceForCell(cell);
    const resolved = cell.resolveAsCell({ inlineArrayItemsInPlace: true });
    return areLinksSame(cell, resolved)
      ? [own]
      : [own, cfcLabelViewSourceForCell(resolved)];
  } catch {
    return undefined;
  }
}

/**
 * Whether a label may render under `policy`, resolved through the
 * display-boundary exchange rules when a resolver is among `sources` and a
 * ceiling is in force, and fitted atom by atom otherwise. `spaces` names where
 * a module policy the label selects has its manifest. Watches, through
 * `watch` when given, the membership and the manifests the label names, so
 * that the decision is made again when one changes. `rules`, when given, is
 * the one kind of rule the resolver evaluates.
 */
export function canRenderLabelUnderPolicy(
  confidentiality: readonly CfcConfClause[],
  integrity: readonly CfcAtom[],
  spaces: () => readonly string[],
  policy: RenderPolicy,
  sources: DisplayFitSources,
  watch?: FitWatch,
  rules?: ExchangeRuleKind,
): boolean {
  if (watch !== undefined) {
    watchLabelSources(confidentiality, spaces(), watch, sources);
  }
  // With a resolver and a ceiling in force, the label is exchange-resolved
  // before the fit, which is where `Space(...)`-via-`HasRole` principal forms
  // become admissible. Without a resolver, or on a declassify-only boundary,
  // the label is fitted atom by atom by exact match.
  if (
    sources.resolveConfidentiality !== undefined &&
    policy.maxConfidentiality !== undefined
  ) {
    return confidentialityFitsPolicy(
      sources.resolveConfidentiality({
        confidentiality,
        integrity,
        spaces,
        ...(rules === undefined ? {} : { rules }),
      }),
      policy,
    );
  }
  return confidentiality.every((atom) =>
    atomRenderableUnderPolicy(atom, policy)
  );
}

/** The confidentiality clauses `labelView` holds, at any path. */
export function confidentialityLabels(
  labelView: CfcLabelView,
): readonly CfcConfClause[] {
  return ContextualFlowControl.uniqueAtoms(
    labelView.entries.flatMap((entry) => [
      ...(entry.label.confidentiality ?? []),
    ]),
  );
}

/**
 * The information-flow atoms `cell`'s schema declares, or, when the schema
 * cannot be read for them, the read-failure marker, which no policy admits,
 * not even one with no ceiling that only declassifies.
 */
export function confidentialityLabelsFromCellSchema(
  cell: Cell<unknown>,
): readonly unknown[] {
  const declared = schemaLabelsOf(cell);
  return declared.readFailed ? [CFC_LABEL_READ_FAILED_ATOM] : declared.atoms;
}

/**
 * The label a decision made on `cell`'s schema alone reports, as a denial
 * reports it: what the schema declares, or none it could read where the
 * schema could not be walked for its labels.
 */
export function schemaLabelSummary(cell: Cell<unknown>): RenderLabelSummary {
  return schemaRefusal(schemaLabelsOf(cell), []);
}

/**
 * The information-flow atoms `cell`'s schema declares, and whether the schema
 * could not be walked for them.
 */
function schemaLabelsOf(cell: Cell<unknown>): SchemaLabels {
  const schema = (cell as { schema?: JSONSchema }).schema;
  if (schema === undefined) {
    return { atoms: [], readFailed: false };
  }
  const joined = new Set<unknown>();
  try {
    ContextualFlowControl.joinSchema(joined, schema);
  } catch {
    // TODO(danfuzz): A subschema carrying its own `$id` and `$defs`, nested in
    // another, lands here, since `joinSchema` resolves its `$ref` against the
    // outer root; its labels should be read against its own root instead.
    return { atoms: [], readFailed: true };
  }
  return {
    atoms: ContextualFlowControl.uniqueAtoms(joined),
    readFailed: false,
  };
}

/**
 * Subscribes `watch.reeval` to the access-list documents of the spaces the
 * resolver consults for `confidentiality` (`membershipSpacesInConfidentiality`,
 * which adds module-policy subjects to the spec's `Space(X)` candidates, a
 * committed one through the space of `spaces` it is the digest of, pending
 * commonfabric/specs#110), and
 * to the manifest document of each module policy the label selects in each of
 * `spaces`, the spaces the label was read from, so that a fail-closed refusal
 * is decided again when an access list later grants (or revokes) READ or a
 * manifest arrives (spec §4.9.3). A no-op for a source `sources` leaves out,
 * or when the label carries nothing it would watch; idempotent per watched
 * document via `watch.watched`. A subscription that throws leaves that
 * document unwatched, and the fit itself stays fail-closed independently.
 */
function watchLabelSources(
  confidentiality: readonly CfcConfClause[],
  spaces: readonly string[],
  { watched, addCancel, reeval }: FitWatch,
  sources: DisplayFitSources,
): void {
  const watchDocument = (key: string, subscribe: () => Cancel) => {
    if (watched.has(key)) return;
    try {
      addCancel(subscribe());
      watched.add(key);
    } catch (error) {
      logger.error(
        "display policy watch subscription failed",
        () => ({ key, error }),
      );
    }
  };
  const provider = sources.membership;
  if (provider !== undefined) {
    for (
      const space of membershipSpacesInConfidentiality(
        confidentiality,
        () => spaces,
      )
    ) {
      watchDocument(
        `membership:${space}`,
        () => provider.subscribe(space, reeval),
      );
    }
  }
  const manifests = sources.modulePolicies;
  if (manifests !== undefined) {
    for (
      const reference of modulePolicyRefsInConfidentiality(confidentiality)
    ) {
      for (const space of spaces) {
        watchDocument(
          `manifest:${JSON.stringify([space, reference.policyDigest])}`,
          () => manifests.subscribe(reference, space, reeval),
        );
      }
    }
  }
}
