/**
 * Canonical CFC authoring surface.
 *
 * These aliases are compile-time carriers only. They preserve the authored
 * runtime value shape while providing a stable namespace for schema lowering
 * and diagnostics in downstream packages.
 */

import { deepFreeze } from "@commonfabric/data-model";

/**
 * The carrier `Cfc` intersects `T` with: the policy's stamp, beside the `null`
 * and `undefined` `T` holds, which an intersection with the stamp alone would
 * reduce to `never`. The intersection distributes over `T`'s members, so
 * `string | null` keeps its `null`. While `T` holds a type parameter the tag is
 * a conditional the checker defers, so `Cfc<T, Meta>` around a bare type
 * parameter is one intersection; around `T | null` it is a union, as around
 * any other union. The conditional checks `[T]`, and both its branches are the
 * same type, so where `T`'s constraint excludes `null` and `undefined`
 * (`T extends {}`), a value of the payload's type is assignable to the deferred
 * tag, and to `Cfc<T, Meta>`, as it is once `T` is known. The stamp records
 * the whole payload, `T`, on every member.
 */
type CfcTag<T, Meta, Stamp = CfcStamp<T, Meta>> = [T] extends [unknown]
  ? { readonly __ct_cfc__?: Stamp } | Extract<T, null | undefined>
  : { readonly __ct_cfc__?: Stamp } | Extract<T, null | undefined>;

/**
 * `T` under the policy `Meta`: `T` carrying the policy's stamp, except for
 * `null` and `undefined`, which it holds as they are. So
 * `Confidential<string | null, L>` is `(string & carrier) | null`. The type
 * keeps the alias it is reached by, `Confidential<…>` or an author's own, which
 * is how a reader of a type finds the declaration it came from.
 */
export type Cfc<T, Meta> = T & CfcTag<T, Meta>;

/**
 * What a CFC carrier records: the policy's metadata, and the payload it was
 * written around. TypeScript merges the carrier into whatever the value is
 * merged into, by an intersection, a spread or a mapped type, and the payload
 * it records says which part of the merged value the policy names.
 */
export type CfcStamp<T, Meta> = {
  readonly meta?: Meta;
  readonly of?: T;
};

export type CfcJsonValue =
  | null
  | boolean
  | number
  | string
  | CfcJsonArray
  | CfcAtomObject;

export interface CfcJsonArray extends ReadonlyArray<CfcJsonValue> {}

export interface CfcAtomObject extends Readonly<Record<string, CfcJsonValue>> {}

export type CfcAtom = CfcJsonValue;

export const CFC_ATOM_TYPE = {
  // Generic sink-time context minted by trusted boundaries per evaluation
  // (sink name, sink class, field role, purpose — spec §15.4/§8.10.5). Feeds
  // exchange-rule `boundary` guards; never persisted onto values (Epic B).
  BoundaryContext: "https://commonfabric.org/cfc/atom/BoundaryContext",
  Builtin: "https://commonfabric.org/cfc/atom/Builtin",
  Caveat: "https://commonfabric.org/cfc/atom/Caveat",
  // Scoped assessor/verifier judgment for caveat-bearing profiles (spec
  // §15.4): evidence for policy, not global clearance. Trusted-minted.
  CaveatAssessment: "https://commonfabric.org/cfc/atom/CaveatAssessment",
  // Screening evidence for caveat-bearing profiles (spec §15.4/§10.1):
  // ingress-stage evidence claims the source was screened; value-stage
  // evidence binds the exact current value via `valueRef`. Trusted-minted.
  CaveatScreened: "https://commonfabric.org/cfc/atom/CaveatScreened",
  // Conceptual principal (spec §15.5/§4.8.1): names an abstract requirement
  // in trust statements and exchange-rule integrity guards. A guard of this
  // shape is satisfied via the acting principal's trust closure — never by a
  // literal Concept atom in carried integrity.
  Concept: "https://commonfabric.org/cfc/atom/Concept",
  // Context principal (confidentiality; spec §4.1.2/§5.1): the CI-context
  // form of a policy reference — same field shape and selection semantics as
  // `Policy` (see there).
  Context: "https://commonfabric.org/cfc/atom/Context",
  // Trusted evidence that a source-linked disclaimer was attached to content
  // emitted through a sink (spec §15.4). Trusted-minted.
  DisclaimerAttached: "https://commonfabric.org/cfc/atom/DisclaimerAttached",
  // Explicit user acknowledgment bound to a rendered disclosure (spec §15.4).
  // Trusted-minted by the UI runtime.
  DisclosureAcknowledged:
    "https://commonfabric.org/cfc/atom/DisclosureAcknowledged",
  // Trusted disclosure evidence that a caveat-linked warning/notice was
  // rendered for a particular sink (spec §15.4). Trusted-minted.
  DisclosureRendered: "https://commonfabric.org/cfc/atom/DisclosureRendered",
  // Absolute expiration constraint (confidentiality; spec §4.2.3): the clause
  // is satisfiable only while `now <= timestamp`. The one atom family with an
  // entailment ORDER (`atomEntails`): an earlier deadline entails a later one.
  Expires: "https://commonfabric.org/cfc/atom/Expires",
  // Runtime-minted external-ingest provenance: this value arrived through a
  // trusted host boundary. The atom carries a discriminated origin claim: a
  // vouched channel identifies an owner-granted append authority, while a
  // fetch identifies only the immutable source read by the host. Evidence,
  // not authorable in schemas; neither variant vouches for the contents.
  ExternalIngest: "https://commonfabric.org/cfc/atom/ExternalIngest",
  // Role-membership fact (integrity; spec §4.9.3/§15.4) minted by the trusted
  // runtime from verified space membership — the guard that derives user
  // access from `Space(...)` confidentiality via exchange rules.
  HasRole: "https://commonfabric.org/cfc/atom/HasRole",
  InjectionSafe: "https://commonfabric.org/cfc/atom/InjectionSafe",
  // Retired (CFC §15.4): no link write mints it. A label stored before the
  // retirement still carries it, under this name, and it stays
  // non-authorable: a schema that spells it has it stripped.
  LinkReference: "https://commonfabric.org/cfc/atom/LinkReference",
  // Runtime-minted LLM-derivation provenance: these bytes were produced by a
  // model (assistant content, or a tool result entering the dialog
  // transcript). Makes "untrusted model output" EXPLICIT provenance rather
  // than mere absence of integrity, so requiredIntegrity floors fail
  // positively on model-derived values (Epic D1,
  // docs/history/specs/cfc-trusted-agent-tool-integrity.md piece B). Evidence — not
  // authorable in schemas.
  LlmDerived: "https://commonfabric.org/cfc/atom/LlmDerived",
  // Runtime-minted transport provenance (spec §5.6.1, §15): the host that
  // answered a fetch with exactly these bytes, and whether over TLS.
  NetworkProvenance: "https://commonfabric.org/cfc/atom/NetworkProvenance",
  Origin: "https://commonfabric.org/cfc/atom/Origin",
  // Policy principal (confidentiality; spec §4.1.2 PolicyRefAtom, §4.4.2):
  // references a policy record whose exchange rules may rewrite the clause
  // the atom sits in — and ONLY that clause (CT-1874 clause-local scoping).
  // Runtime labels must carry the record's content `hash`; selection fails
  // closed on mismatch or absence (§4.4.3). Interpreted only by trusted
  // evaluators at boundary points, never satisfiable as an access principal.
  Policy: "https://commonfabric.org/cfc/atom/Policy",
  // Hereditary certification (spec §15.1.1 / §3.1.6.1): survives combination
  // via the class-aware meet — present on an output only when present on
  // every input.
  PolicyCertified: "https://commonfabric.org/cfc/atom/PolicyCertified",
  // Personal-space principal (confidentiality; spec §15.2): a per-user space,
  // a convenience form for `Space(...)` that names its owner directly. The
  // default display ceiling (§8.10.6) admits `PersonalSpace(actingUser)` by
  // exact match — the acting user is the audience — so it needs no exchange
  // rule, unlike a shared `Space(...)`.
  PersonalSpace: "https://commonfabric.org/cfc/atom/PersonalSpace",
  PromptSlotBound: "https://commonfabric.org/cfc/atom/PromptSlotBound",
  PromptSlotInfluence: "https://commonfabric.org/cfc/atom/PromptSlotInfluence",
  Resource: "https://commonfabric.org/cfc/atom/Resource",
  // Space principal (confidentiality; spec §15.2): access is typically
  // derived via exchange rules from `HasRole` integrity, not satisfied
  // directly.
  Space: "https://commonfabric.org/cfc/atom/Space",
  // Runtime-minted derivation provenance (spec §8.9.3): which implementation
  // produced this value. Evidence — not authorable in schemas.
  TransformedBy: "https://commonfabric.org/cfc/atom/TransformedBy",
  // User principal (confidentiality; spec §15.2): readable by this user.
  User: "https://commonfabric.org/cfc/atom/User",
  UserSurfaceInput: "https://commonfabric.org/cfc/atom/UserSurfaceInput",
} as const;

export const CFC_RUNTIME_SUBJECT = "did:web:commonfabric.org#runtime";

/**
 * Compile-cache attestation atoms. String-shaped (not a `CFC_ATOM_TYPE`
 * record) so the cache's label checks stay plain string comparisons. The
 * prefix is the runtime-minted evidence family: prepare's
 * `gateRuntimeMintedIntegrity` strips any `cf-compiled-by:` atom from a write
 * not authored by a trusted builtin, so pattern-authored schemas cannot mint
 * one (audit S4 posture).
 */
export const CFC_COMPILED_BY_ATOM_PREFIX = "cf-compiled-by:" as const;

/**
 * The single compiler attestation: stamped on compiled-cache document roots and
 * on mutable source-document delegation metadata. Deliberately NOT bound to a
 * user identity — the atom attests to the system compiler's write, not to who
 * ran it, so every member of a shared space can reuse the result. The hard
 * (cryptographic) guarantee lands when compilation becomes server-only and the
 * server attaches real attestation data; until then minting is gated to
 * builtin-authored writes (see prefix doc above).
 */
export const CFC_COMPILED_BY_ATOM = "cf-compiled-by:cf-compiler" as const;

/**
 * An external account identifier Loom observed after its connector
 * authenticated as the profile owner. Loom's verifier writes these assertions
 * into the owner's home space, and People merges on them, so a self-asserted
 * one would merge two people on the asserter's word. A system atom (see
 * {@link CFC_SYSTEM_STRING_ATOMS}); stored assertions carry this exact
 * literal, so it keeps its spelling.
 */
export const CFC_LOOM_VERIFIED_EXTERNAL_IDENTITY_ATOM =
  "loom-verified-external-identity" as const;

/**
 * System integrity atoms: string-shaped atoms that name a fact only a trusted
 * system writer may assert. Like the compiler attestation above, prepare's
 * `gateRuntimeMintedIntegrity` strips them from any write not authored by a
 * trusted builtin, so a pattern-authored or unattributed write schema that
 * names one persists without it, and a `requiredIntegrity` floor naming it
 * refuses the value.
 *
 * Host code can attribute its transaction to a builtin, so this restricts
 * minting to trusted code rather than to one verifier; binding the atom to a
 * verifier key is the hardening that follows once host writes stop being
 * trusted by default.
 */
export const CFC_SYSTEM_STRING_ATOMS = [
  CFC_LOOM_VERIFIED_EXTERNAL_IDENTITY_ATOM,
] as const satisfies readonly string[];

export const CFC_CONCEPT_KIND = {
  PromptInfluence: "https://commonfabric.org/cfc/concepts/prompt-influence",
  // The §10.1 screening-gradient risk tiers. A tier upgrade ADDS the
  // higher-tier caveat as an alternative in the same clause (never replaces
  // the lower tier), guarded by `CaveatScreened` evidence whose stage matches:
  // `ingress` evidence for `-ingress-screened`; `value` evidence (with a
  // `valueRef` binding the exact current value) for `-value-screened`.
  PromptInjectionRiskIngressScreened:
    "https://commonfabric.org/cfc/concepts/prompt-injection-risk-ingress-screened",
  PromptInjectionRiskUnscreened:
    "https://commonfabric.org/cfc/concepts/prompt-injection-risk-unscreened",
  PromptInjectionRiskValueScreened:
    "https://commonfabric.org/cfc/concepts/prompt-injection-risk-value-screened",
} as const;

export const CFC_FUSE_ATOM_CLASS = {
  ProjectionMetadataIncomplete: "CommonFabricFuseProjectionMetadataIncomplete",
  SymlinkTarget: "CommonFabricFuseSymlinkTarget",
  TopologyObservation: "FilesystemTopologyObservation",
} as const;

export type CfcResourceAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.Resource;
  readonly class: string;
  readonly subject: string;
  readonly scope?: CfcAtom;
};

export type CfcCaveatAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.Caveat;
  readonly kind: string;
  readonly source: CfcAtom;
  readonly by?: CfcAtom;
};

export type CfcBuiltinAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.Builtin;
  readonly name: string;
};

export type CfcInjectionSafeAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.InjectionSafe;
};

export type CfcUserSurfaceInputAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.UserSurfaceInput;
  readonly user: string;
  readonly surface: string;
  readonly valueDigest: string;
};

export type CfcLlmDerivedAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.LlmDerived;
  // The model that produced the bytes, when known. Audit/display metadata —
  // policies match on the atom type, so the default mint omits it to keep
  // the persisted atom canonical across models.
  readonly model?: string;
};

/** Pinned source identity carried by fetch-ingest provenance. */
export type CfcExternalFetchSource = CfcAtomObject & {
  readonly url: string;
  readonly commitSha: string;
};

/**
 * External-ingest provenance for an owner-vouched channel. The audience is a
 * commitment-classified identity because the channel grant vouches for that
 * presenter.
 */
export type CfcVouchedChannelExternalIngestAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.ExternalIngest;
  readonly channel: string;
  readonly audience: string;
  readonly receivedAt: string;
  readonly valueDigest: string;
  readonly kind?: never;
  readonly pinnedSource?: never;
};

/**
 * External-ingest provenance for a pinned host fetch. This is the weaker
 * variant: the host attests only to which immutable source it fetched, and no
 * presenter or audience was vouched.
 */
export type CfcFetchExternalIngestAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.ExternalIngest;
  readonly kind: "fetch";
  readonly pinnedSource: CfcExternalFetchSource;
  readonly receivedAt: string;
  readonly valueDigest: string;
  readonly channel?: never;
  readonly audience?: never;
};

/**
 * External-ingest provenance for a host fetch of an address that names no
 * immutable source. The weakest variant: the host attests only that it
 * asked for `url`, read the answer of `finalUrl` after any redirects, and
 * received bytes with `valueDigest` at `receivedAt`. It says nothing of the
 * transport, which `NetworkProvenance` carries, nor of what the address
 * serves at another time, so it never stands for a pinned fetch.
 */
export type CfcUrlFetchExternalIngestAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.ExternalIngest;
  readonly kind: "url-fetch";
  readonly url: string;
  readonly finalUrl: string;
  readonly receivedAt: string;
  readonly valueDigest: string;
  readonly pinnedSource?: never;
  readonly channel?: never;
  readonly audience?: never;
};

/**
 * The transport facts of a fetch whose answer was exactly the bytes the atom
 * labels: the host, with its port where the address names one, that answered
 * last, and whether that answer came over TLS.
 */
export type CfcNetworkProvenanceAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.NetworkProvenance;
  readonly host: string;
  readonly tls: boolean;
};

/** Provenance for external bytes crossing a trusted host boundary. */
export type CfcExternalIngestAtom =
  | CfcVouchedChannelExternalIngestAtom
  | CfcFetchExternalIngestAtom
  | CfcUrlFetchExternalIngestAtom;

export type CfcUserAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.User;
  readonly subject: string;
};

/**
 * Existing hash-bound named policy reference (spec §4.1.2
 * `PolicyRefAtom`): `name` selects
 * the record, `subject` is the principal the policy speaks for, `hash` binds
 * the exact record content (required in runtime labels, §4.4.2 — an unbound
 * name selects nothing). `Policy` and `Context` share the shape.
 */
export type CfcNamedPolicyRefAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.Policy | typeof CFC_ATOM_TYPE.Context;
  readonly name: string;
  readonly subject: string;
  readonly hash: string;
  readonly policyRefKind?: never;
  readonly moduleIdentity?: never;
  readonly symbol?: never;
  readonly policyDigest?: never;
};

/** Commitment-form subject used after cross-space label representation. */
export type CfcPolicySubjectCommitment = CfcAtomObject & {
  readonly digestOf: string;
};

/**
 * Exact reference to a compiler-verified, subject-independent module policy
 * manifest (spec §4.3.6/§4.4.2). Structurally disjoint from the named form.
 */
export type CfcModulePolicyRefAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.Policy;
  readonly policyRefKind: "module";
  readonly moduleIdentity: string;
  readonly symbol: string;
  readonly policyDigest: string;
  readonly subject: string | CfcPolicySubjectCommitment;
  readonly name?: never;
  readonly hash?: never;
};

/** Both runtime label-time policy-reference families. */
export type CfcPolicyRefAtom =
  | CfcNamedPolicyRefAtom
  | CfcModulePolicyRefAtom;

export type CfcPatternVariable = CfcAtomObject & {
  readonly var: string;
};

export type CfcThisPolicySubjectPattern = CfcAtomObject & {
  readonly thisPolicyField: "subject";
};

/**
 * The content identity of the module defining the selected policy, bound at
 * evaluation time. A rule uses it to name a function of its own module in a
 * `TransformedBy` identity pattern without spelling the module's hash.
 */
export type CfcThisPolicyModuleIdentityPattern = CfcAtomObject & {
  readonly thisPolicyField: "moduleIdentity";
};

export type CfcThisPolicyPattern = CfcAtomObject & {
  readonly thisPolicy: true;

  /** Non-enumerable authoring affordance; lowers to `thisPolicyField`. */
  readonly subject: CfcThisPolicySubjectPattern;

  /** Non-enumerable authoring affordance; lowers to `thisPolicyField`. */
  readonly moduleIdentity: CfcThisPolicyModuleIdentityPattern;
};

export type CfcPatternString =
  | string
  | CfcPatternVariable
  | CfcThisPolicySubjectPattern;

export type CfcUserPattern = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.User;
  readonly subject: CfcPatternString;
};

export type CfcHasRolePattern = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.HasRole;
  readonly principal: CfcPatternString;
  readonly space: CfcPatternString;
  readonly role: "owner" | "writer" | "reader" | CfcPatternVariable;
};

export type CfcPatternConstructors = {
  readonly user: (subject: CfcPatternString) => CfcUserPattern;
  readonly hasRole: (
    principal: CfcPatternString,
    space: CfcPatternString,
    role: CfcHasRolePattern["role"],
  ) => CfcHasRolePattern;
};

export type CfcExchangeRuleAuthoringInput = {
  readonly appliesTo: CfcThisPolicyPattern;
  readonly pre?: {
    readonly confidentiality?: readonly CfcAtom[];
    readonly integrity?: readonly CfcAtom[];
  };
  readonly preConfScope?: "targetClause" | "anywhere";
  readonly guard?: {
    readonly policyState: readonly CfcAtom[];
  };
  readonly post:
    | { readonly addAlternatives: readonly CfcAtom[] }
    | { readonly dropClause: true };
};

/** Inert declaration data; this is deliberately not a builder artifact. */
export type CfcExchangeRuleDeclaration<
  T extends CfcExchangeRuleAuthoringInput = CfcExchangeRuleAuthoringInput,
> = Readonly<T> & { readonly __ct_cfc_exchange_rule__?: true };

/** Inert exported rule-set declaration; the transformer assigns its identity. */
export type CfcExchangeRulesDeclaration<
  T extends readonly CfcExchangeRuleDeclaration[] =
    readonly CfcExchangeRuleDeclaration[],
> = Readonly<T> & { readonly __ct_cfc_exchange_rules__?: true };

/** A statically analyzable pattern variable for authored exchange rules. */
export function v(name: string): CfcPatternVariable {
  if (name.length === 0) {
    throw new TypeError("CFC pattern variable names must be non-empty");
  }
  return deepFreeze({ var: name });
}

const thisPolicySubject = deepFreeze(
  {
    thisPolicyField: "subject",
  } as const,
);
const thisPolicyModuleIdentity = deepFreeze(
  {
    thisPolicyField: "moduleIdentity",
  } as const,
);
const thisPolicyValue = { thisPolicy: true } as CfcThisPolicyPattern;
Object.defineProperties(thisPolicyValue, {
  subject: {
    value: thisPolicySubject,
    enumerable: false,
    configurable: false,
    writable: false,
  },
  moduleIdentity: {
    value: thisPolicyModuleIdentity,
    enumerable: false,
    configurable: false,
    writable: false,
  },
});

/** The policy selected by a module-policy reference at evaluation time. */
export const THIS_POLICY: CfcThisPolicyPattern = deepFreeze(thisPolicyValue);

/** Pattern-only atom constructors, deliberately distinct from concrete mints. */
export const cfcPattern: CfcPatternConstructors = deepFreeze({
  user(subject: CfcPatternString): CfcUserPattern {
    return deepFreeze({
      type: CFC_ATOM_TYPE.User,
      subject,
    });
  },

  hasRole(
    principal: CfcPatternString,
    space: CfcPatternString,
    role: CfcHasRolePattern["role"],
  ): CfcHasRolePattern {
    return deepFreeze({
      type: CFC_ATOM_TYPE.HasRole,
      principal,
      space,
      role,
    });
  },
});

/** Marks deeply frozen declaration data for compile-time extraction. */
export function exchangeRule<const T extends CfcExchangeRuleAuthoringInput>(
  input: T,
): CfcExchangeRuleDeclaration<T> {
  return deepFreeze(input) as CfcExchangeRuleDeclaration<T>;
}

/** Groups exported declarations into a compiler-identified policy symbol. */
export function exchangeRules<
  const T extends readonly CfcExchangeRuleDeclaration[],
>(rules: T): CfcExchangeRulesDeclaration<T> {
  return deepFreeze([...rules]) as unknown as CfcExchangeRulesDeclaration<T>;
}

export type CfcSpaceAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.Space;
  readonly id: string;
};

export type CfcPersonalSpaceAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.PersonalSpace;
  readonly owner: string;
};

export type CfcExpiresAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.Expires;
  readonly timestamp: number;
};

export type CfcHasRoleAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.HasRole;
  readonly principal: string;
  readonly space: string;
  readonly role: "owner" | "writer" | "reader";
};

export type CfcBoundaryContextAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.BoundaryContext;
  readonly key: string;
  readonly value?: string;
  readonly ref?: CfcAtom;
};

export type CfcCaveatScreenedAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.CaveatScreened;
  readonly kind: string;
  readonly source: CfcAtom;
  readonly stage: string;
  readonly detector: CfcAtom;
  readonly verdict: string;
  readonly valueRef?: CfcAtom;
  readonly profileHash?: string;
  readonly screenedAt?: number;
};

export type CfcDisclosureRenderedAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.DisclosureRendered;
  readonly kind: string;
  readonly source: CfcAtom;
  readonly valueRef?: CfcAtom;
  readonly sink: string;
  readonly renderRef: CfcAtom;
  readonly snapshotDigest: string;
  readonly user?: string;
};

export type CfcDisclosureAcknowledgedAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.DisclosureAcknowledged;
  readonly user: string;
  readonly kind: string;
  readonly source: CfcAtom;
  readonly valueRef?: CfcAtom;
  readonly renderRef: CfcAtom;
  readonly snapshotDigest: string;
  readonly sink?: string;
};

export type CfcDisclaimerAttachedAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.DisclaimerAttached;
  readonly sink: string;
  readonly kind: string;
  readonly source: CfcAtom;
  readonly valueRef?: CfcAtom;
  readonly disclaimerDigest: string;
  readonly formatter?: CfcAtom;
};

export type CfcConceptAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.Concept;
  readonly uri: string;
};

export type CfcCaveatAssessmentAtom = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.CaveatAssessment;
  readonly kind: string;
  readonly source: CfcAtom;
  readonly valueRef?: CfcAtom;
  readonly assessor: CfcAtom;
  readonly evidenceDigest: string;
  readonly result: "supported" | "rejected";
  readonly sink?: string;
  readonly intentId?: CfcAtom;
  readonly purpose?: string;
  readonly assessedAt?: number;
};

export type CfcPromptSlotBoundAtom<
  Source extends CfcAtom = CfcAtom,
  Role extends string = string,
> = CfcAtomObject & {
  readonly type: typeof CFC_ATOM_TYPE.PromptSlotBound;
  readonly source: Source;
  readonly role: Role;
  readonly kernelName: string;
  readonly surface: string;
  readonly subject?: string;
  readonly renderRef?: CfcAtom;
  readonly eventId?: string;
  readonly valueDigest?: string;
  readonly slotDigest?: string;
  readonly snapshotDigest?: string;
  readonly targetPath?: string;
};

export type CfcPromptSlotRunManifest = CfcAtomObject & {
  readonly source?: string;
  readonly wishId?: string;
  readonly dispatchClass?: string;
};

export type CfcPromptSlotInfluenceAtom<Role extends string = string> =
  & CfcAtomObject
  & {
    readonly type: typeof CFC_ATOM_TYPE.PromptSlotInfluence;
    readonly version: 1;
    readonly role: Role;
    readonly kernelName: string;
    readonly surface: string;
    readonly subject?: string;
    readonly eventId?: string;
    readonly valueDigest?: string;
    readonly slotDigest?: string;
    readonly snapshotDigest?: string;
    readonly targetPath?: string;
    readonly runManifest?: CfcPromptSlotRunManifest;
  };

/**
 * Drops explicit-`undefined` entries so minted atoms never carry them: atoms
 * compare by structural equality over canonical JSON (spec §4.1.3), and
 * `{ sink: undefined }` must mint the same record as omitting `sink`.
 */
const pruneOptional = <T extends Record<string, unknown>>(fields: T): T => {
  const pruned: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(fields)) {
    if (value !== undefined) pruned[key] = value;
  }
  return pruned as T;
};

export const cfcAtom = {
  resource(
    className: string,
    subject: string = CFC_RUNTIME_SUBJECT,
    scope?: CfcAtom,
  ): CfcResourceAtom {
    return {
      type: CFC_ATOM_TYPE.Resource,
      class: className,
      subject,
      ...(scope === undefined ? {} : { scope }),
    };
  },

  caveat(kind: string, source: CfcAtom, by?: CfcAtom): CfcCaveatAtom {
    return {
      type: CFC_ATOM_TYPE.Caveat,
      kind,
      source,
      ...(by === undefined ? {} : { by }),
    };
  },

  builtin(name: string): CfcBuiltinAtom {
    return {
      type: CFC_ATOM_TYPE.Builtin,
      name,
    };
  },

  injectionSafe(): CfcInjectionSafeAtom {
    return {
      type: CFC_ATOM_TYPE.InjectionSafe,
    };
  },

  llmDerived(model?: string): CfcLlmDerivedAtom {
    return model === undefined
      ? { type: CFC_ATOM_TYPE.LlmDerived }
      : { type: CFC_ATOM_TYPE.LlmDerived, model };
  },

  userSurfaceInput(
    user: string,
    surface: string,
    valueDigest: string,
  ): CfcUserSurfaceInputAtom {
    return {
      type: CFC_ATOM_TYPE.UserSurfaceInput,
      user,
      surface,
      valueDigest,
    };
  },

  externalIngest(
    channel: string,
    audience: string,
    receivedAt: string,
    valueDigest: string,
  ): CfcVouchedChannelExternalIngestAtom {
    return {
      type: CFC_ATOM_TYPE.ExternalIngest,
      channel,
      audience,
      receivedAt,
      valueDigest,
    };
  },

  externalFetchIngest(
    pinnedSource: CfcExternalFetchSource,
    receivedAt: string,
    valueDigest: string,
  ): CfcFetchExternalIngestAtom {
    return {
      type: CFC_ATOM_TYPE.ExternalIngest,
      kind: "fetch",
      pinnedSource,
      receivedAt,
      valueDigest,
    };
  },

  networkProvenance(host: string, tls: boolean): CfcNetworkProvenanceAtom {
    return { type: CFC_ATOM_TYPE.NetworkProvenance, host, tls };
  },

  externalUrlFetchIngest(
    url: string,
    finalUrl: string,
    receivedAt: string,
    valueDigest: string,
  ): CfcUrlFetchExternalIngestAtom {
    return {
      type: CFC_ATOM_TYPE.ExternalIngest,
      kind: "url-fetch",
      url,
      finalUrl,
      receivedAt,
      valueDigest,
    };
  },

  promptSlotBound<Source extends CfcAtom, Role extends string>(
    source: Source,
    role: Role,
    kernelName: string,
    subject: string,
    surface: string,
    valueDigest: string,
  ): CfcPromptSlotBoundAtom<Source, Role> {
    return {
      type: CFC_ATOM_TYPE.PromptSlotBound,
      source,
      role,
      kernelName,
      subject,
      surface,
      valueDigest,
    };
  },

  user(subject: string): CfcUserAtom {
    return { type: CFC_ATOM_TYPE.User, subject };
  },

  policyRef(
    name: string,
    subject: string,
    hash: string,
  ): CfcNamedPolicyRefAtom {
    return { type: CFC_ATOM_TYPE.Policy, name, subject, hash };
  },

  contextRef(
    name: string,
    subject: string,
    hash: string,
  ): CfcNamedPolicyRefAtom {
    return { type: CFC_ATOM_TYPE.Context, name, subject, hash };
  },

  modulePolicyRef(
    moduleIdentity: string,
    symbol: string,
    policyDigest: string,
    subject: string | CfcPolicySubjectCommitment,
  ): CfcModulePolicyRefAtom {
    return {
      type: CFC_ATOM_TYPE.Policy,
      policyRefKind: "module",
      moduleIdentity,
      symbol,
      policyDigest,
      subject,
    };
  },

  space(id: string): CfcSpaceAtom {
    return { type: CFC_ATOM_TYPE.Space, id };
  },

  personalSpace(owner: string): CfcPersonalSpaceAtom {
    return { type: CFC_ATOM_TYPE.PersonalSpace, owner };
  },

  expires(timestamp: number): CfcExpiresAtom {
    return { type: CFC_ATOM_TYPE.Expires, timestamp };
  },

  hasRole(
    principal: string,
    space: string,
    role: "owner" | "writer" | "reader",
  ): CfcHasRoleAtom {
    return { type: CFC_ATOM_TYPE.HasRole, principal, space, role };
  },

  boundaryContext(
    key: string,
    value?: string,
    ref?: CfcAtom,
  ): CfcBoundaryContextAtom {
    return {
      type: CFC_ATOM_TYPE.BoundaryContext,
      key,
      ...(value === undefined ? {} : { value }),
      ...(ref === undefined ? {} : { ref }),
    };
  },

  // The option-object mint helpers spell their field types explicitly rather
  // than `Omit<CfcXAtom, "type">`: the atom types intersect `CfcAtomObject`'s
  // string index signature, and `Omit` over an index-signatured type collapses
  // `keyof` to `string`, silently dropping every literal (required) key.

  caveatScreened(fields: {
    kind: string;
    source: CfcAtom;
    stage: string;
    detector: CfcAtom;
    verdict: string;
    valueRef?: CfcAtom;
    profileHash?: string;
    screenedAt?: number;
  }): CfcCaveatScreenedAtom {
    return { ...pruneOptional(fields), type: CFC_ATOM_TYPE.CaveatScreened };
  },

  disclosureRendered(fields: {
    kind: string;
    source: CfcAtom;
    valueRef?: CfcAtom;
    sink: string;
    renderRef: CfcAtom;
    snapshotDigest: string;
    user?: string;
  }): CfcDisclosureRenderedAtom {
    return { ...pruneOptional(fields), type: CFC_ATOM_TYPE.DisclosureRendered };
  },

  disclosureAcknowledged(fields: {
    user: string;
    kind: string;
    source: CfcAtom;
    valueRef?: CfcAtom;
    renderRef: CfcAtom;
    snapshotDigest: string;
    sink?: string;
  }): CfcDisclosureAcknowledgedAtom {
    return {
      ...pruneOptional(fields),
      type: CFC_ATOM_TYPE.DisclosureAcknowledged,
    };
  },

  disclaimerAttached(fields: {
    sink: string;
    kind: string;
    source: CfcAtom;
    valueRef?: CfcAtom;
    disclaimerDigest: string;
    formatter?: CfcAtom;
  }): CfcDisclaimerAttachedAtom {
    return { ...pruneOptional(fields), type: CFC_ATOM_TYPE.DisclaimerAttached };
  },

  caveatAssessment(fields: {
    kind: string;
    source: CfcAtom;
    valueRef?: CfcAtom;
    assessor: CfcAtom;
    evidenceDigest: string;
    result: "supported" | "rejected";
    sink?: string;
    intentId?: CfcAtom;
    purpose?: string;
    assessedAt?: number;
  }): CfcCaveatAssessmentAtom {
    return { ...pruneOptional(fields), type: CFC_ATOM_TYPE.CaveatAssessment };
  },

  concept(uri: string): CfcConceptAtom {
    return { type: CFC_ATOM_TYPE.Concept, uri };
  },
} as const;

export const CFC_CANONICAL_ALIAS_NAMES = [
  "Cfc",
  "Confidential",
  "Integrity",
  "AddIntegrity",
  "RepresentsCurrentUser",
  "AuthoredByCurrentUser",
  "AuthoredForCurrentUser",
  "RequiresIntegrity",
  "MaxConfidentiality",
  "AnyOf",
  "PolicyOf",
  "WriteAuthorizedBy",
  "WritePolicyAnyOf",
  "TrustedActionWriteWithIntegrity",
  "TrustedActionWrite",
  "CommandByAction",
  "TrustedActionUiContract",
  "ExactCopy",
  "ProjectionPath",
  "ProjectionOf",
  "Projection",
] as const;

export type CfcCanonicalAliasName = typeof CFC_CANONICAL_ALIAS_NAMES[number];

export type Ref<Root, Path extends readonly string[]> = {
  readonly __ct_ref_root__?: Root;
  readonly __ct_ref_path__?: Path;
};

export type PathValue<Root, Path extends readonly string[]> = unknown;
export type RefValue<SourceRef> = unknown;

type EscapePointerSegment<Segment extends string> = Segment extends
  `${infer Head}~${infer Tail}` ? `${Head}~0${EscapePointerSegment<Tail>}`
  : Segment extends `${infer Head}/${infer Tail}`
    ? `${Head}~1${EscapePointerSegment<Tail>}`
  : Segment;

type JoinPointerPath<Path extends readonly string[]> = Path extends readonly []
  ? ""
  : Path extends readonly [
    infer First extends string,
    ...infer Rest extends readonly string[],
  ] ? `${EscapePointerSegment<First>}${Rest extends readonly [] ? ""
      : `/${JoinPointerPath<Rest>}`}`
  : never;

export type CanonicalPointer<Path extends readonly string[]> = Path extends
  readonly [] ? "/" : `/${JoinPointerPath<Path>}`;

export type Confidential<T, X extends readonly unknown[]> = Cfc<T, {
  confidentiality: X;
}>;

export type Integrity<T, X extends readonly unknown[]> = Cfc<T, {
  integrity: X;
}>;

export type AddIntegrity<T, X extends readonly unknown[]> = Cfc<T, {
  addIntegrity: X;
}>;

/** Runtime-resolved placeholder for the principal executing the pattern. */
export type CurrentPrincipal = { readonly __ctCurrentPrincipal: true };

/**
 * `T`, labeled `represents-principal` the principal each write acts for, as a
 * profile's fields are. The position must name its writer, as for
 * `AuthoredByCurrentUser`.
 */
export type RepresentsCurrentUser<T> = Cfc<T, {
  addIntegrity: readonly [{
    readonly kind: "represents-principal";
    readonly subject: CurrentPrincipal;
  }];
}>;

/**
 * `T`, labeled `authored-by` the principal each write acts for: the runtime
 * resolves the subject, and refuses one a pattern supplies. The position must
 * name its writer, through `WriteAuthorizedBy`, `TrustedActionWrite` or
 * `WritePolicyAnyOf`, and refuses a write by any other. A new value of the
 * type that a handler run creates is labeled for that run's principal too. The
 * label is authority, not intent: it shows that a run acting for the principal
 * wrote or created the value, not that they asked for it. Where the position
 * also requires a gesture, as `TrustedActionWrite` does, a write to it came
 * under one. It does not show who first wrote the words: a person who stores a
 * copy of another person's text is the author of the copy. A pattern that
 * quotes keeps a reference to the original, whose own label names its author.
 */
export type AuthoredByCurrentUser<T> = Cfc<T, {
  addIntegrity: readonly [{
    readonly kind: "authored-by";
    readonly subject: CurrentPrincipal;
  }];
}>;

/**
 * `T`, labeled with who wrote it for the principal each write acts for: that
 * principal, or an agent whose session acts for them. Use it in place of
 * `AuthoredByCurrentUser` where either is acceptable. A value the principal
 * wrote carries `authored-by`, which also meets a requirement for
 * `authored-for`. A value the agent wrote carries `authored-for`, which never
 * meets a requirement for `authored-by`, and only where the deployment records
 * what agents write. Elsewhere it carries neither. The position must name its
 * writer, as for `AuthoredByCurrentUser`.
 */
export type AuthoredForCurrentUser<T> = Cfc<T, {
  addIntegrity: readonly [{
    readonly kind: "authored-for";
    readonly subject: CurrentPrincipal;
  }];
}>;

export type RequiresIntegrity<T, X extends readonly unknown[]> = Cfc<T, {
  requiredIntegrity: X;
}>;

export type MaxConfidentiality<T, X extends readonly unknown[]> = Cfc<T, {
  maxConfidentiality: X;
}>;

/** Explicitly weakens one confidentiality clause to accept any alternative. */
export type AnyOf<X extends readonly unknown[]> = {
  readonly __ct_cfc_any_of__?: X;
};

/** Compile-time reference to one exported exchangeRules() declaration. */
export type PolicyOf<Rules> = {
  readonly __ct_cfc_policy_of__?: Rules;
};

/**
 * `T`, computed by its piece's creator's own trusted pattern and shared under
 * `Rules`: each clause the value derives that names the creator alone, as a
 * `User` atom, is stored as that clause or `PolicyOf<Rules>`, with the
 * policy's subject the space the value is stored in. Every other clause the
 * value derives is kept. Written as the result type of a `lift` or
 * `computed`, whose output is then readable by whoever `Rules` admits. The
 * release takes effect only where the runtime's `cfcPatternReclassification`
 * and `pieceCreatorRecord` experimental flags are both on, since the first has
 * no effect without the second, and needs a piece with a recorded creator.
 */
export type Reclassified<T, Rules> = Cfc<T, {
  reclassify: readonly [PolicyOf<Rules>];
}>;

export type ExactCopy<T, P extends readonly string[]> = Cfc<T, {
  exactCopyOf: P;
}>;

// NOTE: helper aliases for the spec's `collection` (§8.5) and `opaque`
// (§8.13) claims (SubsetOf / FilteredFrom / LengthPreservedFrom /
// PermutationOf / OpaqueInput) were removed: the runner does not implement
// those transitions and rejects the lowered keys fail-closed, so the
// authoring surface must not advertise them. Reintroduce the aliases
// together with the runner enforcement when those chapters land.

export type ProjectionPath<
  T,
  From extends string,
  Path extends readonly string[],
> = Cfc<T, {
  projection: {
    from: From;
    path: CanonicalPointer<Path>;
  };
}>;

export type ProjectionOf<
  Root,
  PathTuple extends readonly string[],
> = ProjectionPath<Root, "/", PathTuple>;

export type Projection<SourceRef> = SourceRef extends Ref<
  infer Root,
  infer Path extends readonly string[]
> ? ProjectionOf<Root, Path>
  : never;

export type WriteAuthorizedBy<T, Binding> = Cfc<T, {
  writeAuthorizedBy: Binding;
}>;

export type TrustedActionWriteWithIntegrity<
  T,
  Binding,
  Action extends string,
  Pattern extends string,
  Integrity extends readonly [string, ...string[]],
> = Cfc<
  WriteAuthorizedBy<T, Binding>,
  {
    uiContract: {
      helper: "UiAction";
      action: Action;
      trustedPattern: Pattern;
      requiredEventIntegrity: Integrity;
    };
  }
>;

export type TrustedActionWrite<
  T,
  Binding,
  Action extends string,
  Pattern extends string,
> = TrustedActionWriteWithIntegrity<T, Binding, Action, Pattern, [Pattern]>;

/**
 * A `TrustedActionWrite` whose press also gives a command. An agent run that
 * the press starts takes a text that the handler stores here as the command of
 * the person who pressed, if they typed it or the control showed it. In a list,
 * this holds for the text fields of the rows that the handler adds.
 */
export type CommandByAction<
  T,
  Binding,
  Action extends string,
  Pattern extends string,
  Integrity extends readonly [string, ...string[]] = [Pattern],
> = TrustedActionWriteWithIntegrity<T, Binding, Action, Pattern, Integrity>;

/**
 * `T`, writable through any one of `Policies`, each a complete writer policy:
 * a `WriteAuthorizedBy`, `TrustedActionWrite`, or
 * `TrustedActionWriteWithIntegrity` over `unknown`. A write is admitted when
 * one policy admits it whole — its writer, and the reviewed gesture that
 * policy names if it names one — so one writer's gesture never admits
 * another writer. The set is fixed once stored: a later schema can neither add
 * nor drop a policy, nor change one.
 */
export type WritePolicyAnyOf<
  T,
  Policies extends readonly [unknown, ...unknown[]],
> = Cfc<T, { readonly writePolicyAnyOf: Policies }>;

export type TrustedActionUiContract<
  T,
  Action extends string,
  Pattern extends string,
  Integrity extends readonly [string, ...string[]] = [Pattern],
> = Cfc<
  T,
  {
    uiContract: {
      helper: "UiAction";
      action: Action;
      trustedPattern: Pattern;
      requiredEventIntegrity: Integrity;
    };
  }
>;
