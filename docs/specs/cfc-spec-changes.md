# CFC specification change list

This list tracks proposals for `commonfabric/specs` under `cfc/`. It is closed
to new entries. File new questions and migrate open entries through the
[correspondence procedure](../development/cfc-spec-correspondence.md).
Archive the list once every outstanding question has a specs pull request.

Each SC number identifies a specification question. `open` and `proposed`
identify questions awaiting submission and proposals with a linked pull
request, respectively. `applied` and `adopted` refer to specification text,
either as proposed or in the specification's own words. Check the governing
section before migrating an entry.

For implementation coverage, use the [runtime conformance statement](compiled-row-runtime/conformance-statement.md).
The [archived change list](../history/specs/cfc-spec-changes-runner.md)
preserves the Cell implementation notes, evidence and decision history.

## Propagation and persistence

SC-1 through SC-16 are `applied` in the specification.

- **SC-1** separates declared, derived and link-carried labels (§§8.12.8, 4.6.4).
- **SC-2** treats derived labels as facts about the write-time derivation (§8.9).
- **SC-3** includes trigger reads in the program counter (§8.9.2).
- **SC-4** covers the existence channel under whole-path labels (§§4.6.3, 8.12.8).
- **SC-5** binds verification to the activity covered by the commit digest (§8.10.1).
- **SC-6** concerns relevance and exclusions (§§18.6.1–2).
- **SC-7** covers precision by transaction decomposition (§8.9.1).
- **SC-8** maps reads to observation classes (§4.6.3).
- **SC-9** describes stages of integrity propagation (§8.9.3).
- **SC-10** assigns propagation classes to atoms (§15).
- **SC-11** covers idempotent label persistence (§4.6.4).
- **SC-12** concerns deduplication in the join of singleton clauses (§8.9.3).
- **SC-13** describes the propagation and enforcement matrix (§18.6.3).
- **SC-14** covers cross-space metadata exposure (§4.6.4.1, see SC-25).
- **SC-15** reconciles the integrity meet in §§4.6.1 and 8.9.3.
- **SC-16** defines the default display release profile (§8.10.6).

## Integrity and writer fit

**SC-17 [reconcile] Provenance on exact copies — §§3.1.6.2, 8.4, 15.1.1.**
The owner decision preserves all input integrity on a verified pass-through
or exact copy. Limit the prohibition on carrying provenance to registry
claims, including endorsed transformations and projection scoping. Check
the matching lemmas in `formal/Cfc/Proofs/PropagationClass.lean`.

**SC-18 [normative] Writer fit under derived labels — §§8.12.4, 18.6.3.**
The [kernel decision](../../runtime/core/kernel/src/decisions/mod.rs)
`can_write` compares the written confidentiality with the declared store
policy. The strict rejection and stable refusal reason in §§18.6.3–18.6.3.1
are specification provisions. The runtime has no deployment-wide enforcement
ladder or independent auxiliary dials.

- **Default (a).** Which enforcement posture should a standard profile select?
- **Measurement (b) and reporting (c).** Distinguish payload writes from
  envelope metadata (§4.6.5). Clarify whether the ceiling applies to internal
  computed values, stream entries and compilation records. The proposed
  exception is limited to same-space inputs and retains derived labels,
  including the label of a decision selecting a module. Cross-space inputs
  still need a residency check. Host and sink releases need separate checks.
- **Runtime-owned stores.** [specs#78](https://github.com/commonfabric/specs/pull/78),
  option (b), proposes retaining a misfit in the derived component without
  widening the declaration. Distinguish live enrollment and authenticated
  setup from a generic ownership marker. Cover argument, result, internal
  and node-owned stores and their anchored children. Specify how explicit
  declarations, failed reads, foreign clauses, frozen existence labels and
  owner repair under §8.12.7 route 2c affect eligibility.
- **Residency (d).** [specs#68](https://github.com/commonfabric/specs/pull/68),
  option (b) on both questions, proposes joining `Space(S)` into the ceiling
  even with a declaration, plus `User(P)` for a store bound to P.
  [specs#71](https://github.com/commonfabric/specs/pull/71) proposes also
  joining `PersonalSpace(S)` for space-scoped stores only. Use the target
  space's ACL (§4.9.4). User and session stores keep the base rule. See SC-39
  for owner subsumption. Neither proposal changes the stored policy, reader
  taint, or the label evaluated at egress.
- **Integrity.** The owner decision treats `requiredIntegrity` as a minimum
  on each written value, including an overwrite. The proposed test uses
  pattern matching or exchange-rule derivation against the declared floor.
  Two values can each satisfy it without either dominating the other.
  Distinguish that requirement from a store's integrity claims (§8.12.1).
  Specify the write-side check alongside the consume-side check in §8.10.3.

**SC-19 [clarify] Confidentiality joins — §§15.1, 3.1.2.** `open`. Record
that changing the assumption that confidentiality always joins requires
revisiting the rules that depend on it.

**SC-20 [registry] `UserSurfaceInput` — §15.6.** Register the example atom,
specify runtime-only minting and confirm or revise its value-digest binding.

**SC-21 [normative] Read classification — §§18.6.1–2, 8.9.2.** Clarify how
the exclusions cover link resolution and scheduler dependency seeding.
Distinguish those from trigger reads. Specify who may mark a read as internal
and document the asymmetry between excluding an observation, which can leak
data, and counting an internal read, which can coarsen the join. See SC-41
and SC-42 for conditional exclusions.

**SC-22 [normative] Implementation identity — §8.15.6.** The proposed
identity pairs a verified artifact's content hash with the symbol or binding
path inside it. Rebinding changes authority only through an authenticated
delegation. For explicit updates and trusted system releases, match the
entry pair named by the update and match dependencies by canonical filename
under the corresponding roots. An ambiguous match grants nothing. Preserve
the symbol path across the chain of predecessors and authenticate the
delegation map in the target space. The map lies outside the artifact's
identity and needs its own integrity attestation. See SC-45.

## Provenance, policy and release

- **SC-23** and **SC-24** (`applied`, specs#14) cover the read prefix up to
  the last overlapping write, trigger reads, digest binding and the optional
  span-attributed provenance profile (§§8.9.1.1–2). A separate rejection
  for an empty input prefix independent of the write floor would need its
  own ruling.
- **SC-25** (`applied`, specs#14) covers public, commitment and reference
  representations of cross-space label metadata and the interim derived
  component rule (§§4.6.4.1–2).
- **SC-26** (`applied`, specs#14) distinguishes revocable grant records
  from label rewrite events (§§8.12.7, 13.4.3).
- **SC-27** (`applied`, §8.10.7) covers post-commit verification and the
  permanent record of a successful send.
- **SC-28** (`applied`, §§4.4.1, 4.4.5, 5.7.2) covers attested policy
  configuration and limits a referenced policy to its home clause.

Other audit questions awaiting review include setup projection provenance,
claim-only policy markers, carried label views and dereference traces,
trusted events, per-key conflict resolution for composed schemas (§4.2.2.1)
and the scope of schema sanitization (§14). See SC-38 and SC-53 for
principal resolution.

## Exchange rules and pattern authoring

SC-29 through SC-37 are `open`. The proposals below describe possible
specification edits. Check the dependencies and corrections in the
[authoring review](../history/plans/cfc-exchange-rule-authoring.md)
before filing them.

**SC-29 [normative] Module-identity-addressed policy references — §4.4.2 +
§15.3.** The name-based policy reference is `{name, subject, hash}` with a
name→hash discovery step (§4.4.1). For rule sets declared in authored modules,
the reference should carry the SC-22 identity pair —
`{module identity, symbol}` (content-addressed module identity + exported name)
— plus a canonical `policyDigest` and concrete `subject`. The pair names the
defining source export. The digest is canonical `hashStringOf` over `{ domain:
"cfc/policy-manifest/v1", manifest: {formatVersion, moduleIdentity, symbol,
template} }`; an envelope may repeat the digest but excludes
it from its own hash projection.
The subject is bound relative to each invoking piece. A trusted compiler or
verifier must attest the source-closure→export→manifest lowering; checking the
digest alone proves byte integrity, not that derivation. No space may commit a
persisted reference unless it already has, or atomically creates, a verified
local manifest copy, so later evaluation is no less durable than that space and
does not require retaining the defining source closure. Source-closure changes
create a new pair and, because the pair is in the manifest body, a new digest
for future labels; existing labels keep their old tuple until explicit §4.4.4
migration. The subject-independent digest plus the label subject is a new
module-policy binding form that §4.4.2/§4.4.3 must define explicitly. Proposed
edit: add it to §4.4.2 and the §15.3 table alongside the name-addressed form,
define trusted derivation, local verification/retention, and commitment-aware
subject instantiation, and state that home-clause locality (§4.4.5) and
clause-local authority (§5.3.3) apply identically.

**SC-30 [normative] Concept-scoped owner policy records (user defaults) —
§4.3/§4.4.1 + new §13 worked example.** Define the indirect-raise mechanism:
a **concept id** (well-known URI per §4.8.1/§5.7.1, or `{identity, symbol}`
per SC-29) crossed with an **owner subject** selects the owner's policy record
for that concept — the home of user default policies. Normative content
needed: (a) atom shape — extend `Context` with a `concept` field (or a
sibling atom; decide), keyed `(concept, subject)`; (b) the
**stable-kernel-plus-grants** profile: the record is a hash-stable kernel of
generic grant-guarded rules; user defaults are §4.3.5 grant records (reserved
kind `ConceptGrant {concept, owner, audience, requiredIntent, expires?,
singleUse?}`) so default edits are grant CRUD (no label migration), revocation
is grant deletion, one-shot release rides single-use grants; (c) bootstrap —
raising to an unconfigured concept resolves the substrate-shipped kernel
(covered by attested deployment configuration, SC-28) with zero grants:
owner-only until granted. This discharges the open questions recorded in
`notes/WORKING_GOVERNANCE_EXAMPLES.md` (how "Alice's medical policy at the
time" is represented; what changes automatically for future vs existing data).
The proposal assumes reserved grant paths, single-use commit receipts
and selection of referenced records within the home clause (CT-1874).
SC-30 is the spec-side profile plus the reserved grant kind.

**SC-31 [registry] `ConsumerIntent` integrity atom — §15.** Runtime-minted
evidence that a consuming pattern's module statically declares an intent for
what flows in (`{intent, surface, pattern}`); matched by concept-kernel grant
rules' `requiredIntent`. Evidence, not authorable in schemas — same posture
as `UserSurfaceInput`/`LlmDerived`. Needs a registry row and a minting rule.

**SC-32 [clarify] Concept identity coordination — §4.8.1 + §5.7.1.** State
that concept ids have exactly two forms — well-known URIs (ecosystem
coordination) and module-relative `{identity, symbol}` (no registration;
globally identifiable once deployed) — and that bare string names are not a
coordination form. Note the same concept id may appear in confidentiality
position (context principal selecting an owner's record, SC-30), in integrity
guards (trust-closure satisfaction, §4.8.9), and in caveat kinds; position
selects the machinery. §5.7.1's "public concept directory" should say who
mints well-known URIs or point to the process.

**SC-33 [normative] Adoption paths for third-party-authored rules — new §13
worked example.** Publishing a pattern that declares exchange rules is not
adoption. Enumerate the three adoption paths and their evidence: (a)
**instantiation** — owner instantiates the pattern; its rules govern only
clauses the pattern itself raises (authoring authority bound; conjunctive-join
rule); (b) **grant** — owner accepts a standing concept default via the
trusted review surface: state-scoped intent → trusted policy writer → grant
record (§13.4.3 + §4.3.5 write gate); (c) **verifier trust statement**
(§4.8.2) for concept-guard satisfaction. Add the parameter-integrity rule:
the policy writer MUST source grant parameters (audience, requiredIntent,
expiry) from endorsed intent evidence minted at the review surface, never
from the proposing pattern's data — this is §3.8.4 applied to adoption, and
it is what makes "propose" safe as a pure out-of-code workflow.

**SC-34 [normative] Bulk migration for concept kernels — §4.4.4.** §4.4.4
defines per-label migration only. Grants make kernel changes rare, not never
(kernel bugs, new guard families). Define the owner-initiated sweep: re-pin
every value carrying `(concept, owner)` from kernel hash A to B, as an
intent-gated batch declassification event with an auditable record (the
§8.12.7 route-2b shape, batched).

**SC-35 [clarify] Grant-set recombination — §14.3.2 pointer from SC-30.**
Multiple grants on one concept are multiple declassification paths; the
§14.3.2 recombination attack applies directly to user defaults. No mechanism
proposed; require that owner-facing surfaces can enumerate a concept's active
grants (the precondition for any future budget mechanism) and cross-reference
§14.3.2 from the SC-30 text.

**SC-36 [normative] Pattern-requested execution-policy envelopes — §5.5.2.**
§5.5.2 says patterns don't request certification — it's a consequence of the
execution environment — but never says how a pattern comes to execute under
policy P in the first place. Add the request surface: a pattern MAY declare an
execution-policy envelope (by policy reference, SC-29 pair form); the runtime
either enforces P for that pattern's execution (outputs then gain
`PolicyCertified(P)` exactly as §5.5.2 already specifies) or refuses to run
the pattern — never runs it unenforced. State the monotonicity: a
pattern-requested envelope can only constrain its own execution; it adds no
authority, and the attestation remains runtime-minted (§5.5.7's trust model
unchanged).

**SC-37 [registry] Reserved `ConsentEvidence` integrity family — §5.3.4 +
§15.** §5.3.4 requires consent evidence to "bind scope, audience, and purpose
strongly enough that the shared-result rewrite is clause-local and
reviewable," while deliberately not privileging a payload. Reserve the family
shape so profiles interoperate: `ConsentEvidence {participant, scope,
audience, purpose, expires?}`, minted only by trusted consent surfaces (the
§13.4.3 state-scoped-intent shape per participant), matched per participant
clause by ordinary rules (each participant's evidence rewrites only that
participant's clause; the multi-party conjunction dissolves exactly when all
are present — §5.3.3 stated operationally). Registry row + a note in §5.3.4
pointing at the reserved shape.

## Attribution and personal spaces

**SC-38 [normative] Principal resolution in served execution — §§6, 8.15.**
`open`. Bind current-principal subjects to the acting principal in the run's
trust snapshot. The proposed source is the event's authenticated actor, the
principal of the demanded instance or the actor of a delegation. A run with
no actor retains the service snapshot, subject to SC-53's restrictions on
minting claims. A literal DID supplied by a pattern cannot establish the
actor's identity. Specify the evidence of delegation separately from the
resulting labels.

**SC-39 [normative] A personal space's owner is one of its readers —
§8.12.1's `atomLe`.** `open`. §8.12.1 defines the alternative-level relation
`atomLe` as structural equality for every atom type but `Expires`, and
§8.12.4's `canWrite` restates it that way. Under that relation a store
declaring `User(P)` refuses a value labeled `PersonalSpace(P)`, even though
P is an owner of that space and therefore one of its readers. Under
`enforce-strict` that is a refused write. The proposal adds one case on the
label side only. A `PersonalSpace(owner)` alternative satisfies a ceiling
alternative naming that owner.

The criterion is the one §8.12.1 gives for `atomLe` itself — satisfying the
more restrictive side implies satisfying the other. The guarantee comes from
the role order rather than from any ACL configuration: §3.6.2 states `owner
⊃ writer ⊃ reader` — "owners are implicitly writers; writers are implicitly
readers" — and §3.6.4 makes the named principal the space's sole owner, so
that principal is one of its readers normatively. A ceiling whose audience
is that owner is therefore inside the label's audience however the
membership has since changed, which is the containment the fit test asks
for. Grounding this in §3.6.4's `readers: {Alice}` would not do: that is a
starting configuration, and this entry declines to treat it as an invariant
when it refuses the reverse rule.

The reverse does not hold, and the reverse is the tempting rule. A ceiling
declaring `PersonalSpace(P)` would have to be read by P ALONE for it to admit
a `User(P)` label. §3.6.4's fixed membership does not deliver that, and the
reason is not that a personal space's membership grows — its own sharing
bullet has adding a member CONVERT the space into a social space, so
membership is fixed exactly as long as the space stays personal. What
defeats the one-person reading is that the label outlives the conversion:
§3.6.5 rewrites **no labels** when a member is added, so a
`PersonalSpace(P)` clause stamped beforehand goes on naming a space that has
stopped being personal. §4.9.4 agrees
from the other side: it generates `HasRole(user, PersonalSpace(User), reader)`
by a §4.9.3 point query against that space's own ACL record and calls the
form one of "the two `Space(...)` atoms", and §15.2 and §4.1.2 both call it a
convenience form for a per-user space principal. A store declaring it would
take data labeled for the owner alone and replicate it to a member added
later.

The proposal does not extend to a general `Space(id)` or a bare DID.
The former requires verified membership (§15.2). The latter lacks the
structured type and parameters of §4.1.1.

Only canonical shapes participate, the discipline §8.12.1 already applies to
`Expires`: a two-field `PersonalSpace` whose `owner` is a plaintext DID or
its §4.6.4.1 `{digestOf}` commitment. A record carrying further fields is not
the atom it resembles. The owner value carries across untouched, so a
committed field still meets its plaintext twin under the same-form
comparison.

Clause IDENTITY is untouched: `clausesEqual`, the canonical clause digest,
and the ceiling meet all still tell the two atoms apart, so a
mutually-subsuming pair can carry different digests. Every place that shows
is fail-closed — a §8.12.7 route-2b exemption naming one does not exempt the
other, and a meet keeps both alternatives rather than collapsing them.

The open questions are whether to put the rule in `atomLe` or normalize
before it, whether the rule remains one-sided if conversion rewrites labels,
and whether a commitment should carry the field's type so the verifier can
validate an owner in committed form.

## Label persistence

**SC-40 [editorial] The redundant-entry collapse spans components —
§4.6.4.** `open`. §4.6.4's idempotent-label-persistence paragraph closes
with a redundancy rule: "A derived-component entry whose label equals the
effective label of its parent entry for the same component is redundant and
SHOULD be dropped at persist time." The qualifier bounds the rule to an
ancestor of the entry's own component. Should a declaration covering the
same clauses at the same path also count?

Three parts of the specification make the broader rule sound, and the entry
proposes writing them into the sentence rather than leaving an
implementation to assemble them. §8.12.8 makes the effective label at a path
the join of the components present there, and that join is a clause union.
§8.11.4 stores content and flow clauses in one array and does not track them
apart at runtime, so a clause is the same clause whichever component supplies
it. §10's compact observer model states that boundary noninterference is
"not about forcing hidden clauses to be literally identical", and that a
label map reached outside the first-layer introspection API is an
"enforcement and proof/model artifact, not a public raw-label surface".
§4.6.4's own operational guidance already permits avoiding a redundant stored
template "as long as effective observation labels computed at boundaries are
identical", which is the test the broader rule meets.

The supplying component's update discipline is the part that has to be said
out loud. A declared entry may supply the cover because §8.12.1 forbids it to
shrink, so a clause it carries today it carries tomorrow. A link-carried
entry may not: §8.12.8 has it replaced when the reference at the path is
rewritten, which would take the covered clauses with it and leave nothing
stating them.

One boundary-visible difference follows from the drop rather than from the
rule. §4.6.4.2 has metadata population fail closed for a declared entry —
"This interim does not extend to declared or authored entries" — so a path
left carrying its declaration alone reports its atoms' source-bearing fields
as unobservable, where the derived entry that was dropped supplied them the
interim label. That is §4.6.4.2's own treatment of a declared-only path,
reached by removing an entry rather than by changing what any entry means.

Proposed edit: restate the redundancy sentence over the effective label
rather than over one component. A per-value entry whose clauses the
components present at its path already carry is redundant and SHOULD be
dropped at persist time, provided every supplying component's discipline
forbids it to lower them — which admits the declared component and excludes
the link-carried one. Name the observation-class axis in the same breath: the
cover has to hold under each read class that consumes the entry, since a
class-scoped declared entry can shadow a covering one for some classes and
not others.

## Write-destination and wiring reads

**SC-41 [normative] Write-destination reads — §18.6.2.** `adopted`.
The conditional exclusion depends on unobservability and private guard
state. A deployment claiming it documents the marker, scopes, affected
consumed sets and any observable write elision (§18.6.4). For example, a
skipped write can reveal equality with a stored value to an observer of
the write set. The [runtime profile](compiled-row-runtime/conformance-statement.md)
reports no marked destination-read scope, no claimed exemption from either
consumed set and no guarantee of write-set invisibility.

**SC-42 [normative] Wiring reads — §§4.6.3, 18.6.2.** `adopted`. The
conditional exclusion concerns a reference written unchanged to another
slot. Materializing its content is an observation. The specification
requires a comment at each marking site.

## Transformer witnesses and membership

**SC-43 [reconcile] `TransformedBy`'s input witnesses as standalone summary
atoms — §8.9.3, §8.7.1, §15.** `open`. Three passages give the atom three
shapes: §15's registry row and §4.5.4 carry `inputs: Array<{ ref, witnesses?
}>`, §8.7.1 carries parallel `inputs` and `inputIntegrity` arrays, and §8.9.3's
code sketch carries the §15 form. None says how an exchange rule reads a
per-input list, and the §4.4.5 pattern calculus has no quantifier to do it with:
an array pattern matches elementwise at equal length. The proposal uses
standalone atoms for the conservative summary that §8.9.3 permits, with
`TransformedBy{identity}` beside one `TransformedBy{identity, inputWitness: W}`
per atom `W` that held at every confidential input location, with no input
references. Proposed edit: make the summary form a registered alternative to
`inputs` in §15, with its meaning stated once (the transformer wrote the value,
and every confidential input it consumed carried `W`), and give §8.7.1's
parallel `inputs` and `inputIntegrity` arrays the §15 shape; state in §8.7.2
that a rule releasing an endorsed transformer's output guards on the
witness-bearing form, since the identity alone admits any caller's choice of
input; and note in §8.9.3 that input references are a read-path channel when
persisted, which is a reason to prefer the summary where no consumer
dereferences them.

**SC-44 [normative] A module policy's subject space is a membership candidate
— §4.9.3 + §18.4.5.** `open`. §4.9.3 discovers the spaces to point-query for
`HasRole` facts "from the `Space(...)` atoms present in the label being
evaluated", and §18.4.5 subscribes a gated cell to the ACL documents of exactly
those spaces. A module policy's rules release on evidence about
`THIS_POLICY.subject`, and §4.4.2's own example guards on
`HasRole(reviewer, subject, reader)`. A label selecting that policy carries the
subject inside the `Policy` reference, not as a `Space(...)` atom, so under the
text as written no point query is ever addressed to it: the rule can fire for
a viewer whose own or session space is the subject, and for no other reader.

The proposal adds the plaintext `subject` of each exact module-policy reference
the label selects to the candidate set and includes that space's ACL
document in the render subscription. The discipline is
unchanged: one point query per `(principal, space)`, no member enumeration, and
no inference from residency.

Two things are left as they are. A subject in commitment form (§4.6.4.1) names
no space and is not a candidate: a committed subject is never opened (§4.3.6);
minted facts for other candidates still unify with it. Those are the facts the
boundary mints for another reason — the viewer's own or session space, or a
`Space` atom the same label names — so the commitment adds no candidate and no
new fact. A space a module rule adds from
any binding other than the subject is not a candidate either, and its `Space`
alternative stays sealed; consulting spaces that first appear in the rewritten
label would need a watch set that depends on evaluation, which §18.4.5's
reactive model does not have.

The same reactive obligation extends to manifests. A label whose manifest
has not reached the local replica fails closed (§4.4.3), and nothing in
§18.4.5 re-evaluates it when the manifest arrives. The proposal subscribes a
gated cell to the manifest document at `policyDigest` in each space its label
was derived from — the local digest-addressed store of §4.4.1, where the
persisting transaction installed it — until one verifies. For a label view
carried on a cell rather than stored on its document, those are the spaces the
carried view was derived from: the holder's, per §4.4.1, such as the document
holding a link the cell was resolved through, not the space of the value it
reaches.

Proposed edit: add the plaintext module-policy subject to §4.9.3's
candidate-discovery sentence, with the commitment-form carve-out; and add
subject-space ACL documents and unverified manifest documents to §18.4.5's
reactive re-render paragraph.

## Stored write requirements

**SC-45 [normative] A module delegation is a verifier step — §8.15.6.**
`open`. §8.15.6 says an updated handler MUST NOT inherit its predecessor's
write authority. SC-22 proposes a verifier step for explicit updates and
trusted system releases. Specify who may attest the succession, how it is
bound to a space and how an attested successor satisfies a claim naming
the predecessor.

**SC-46 [normative] Claims beneath a link position belong to the linked
document — §8.15 + §8.12.** `open`. A schema can describe, beneath a position
that holds a link, the fields of the document linked there, with their writer
claims (a home document's profile links carry the profile pattern's field
claims). Nothing in §8.15 or §8.12 says whose claims those are. The proposal
treats them as the linked document's: that document's own envelope enforces
them. The link position's own claims (`writeAuthorizedBy`/`uiContract` at the
position) govern pointing it at another link, setting it from absent, and
clearing it. Replacing inline data with a link, or a link with inline data,
answers to the claims beneath as stored. Link positions are judged from the
stored and new values, per item for a list. Proposed edit: a §8.15 subsection
stating these rules, and a note in §8.15.3 ("authority is a property of the
schema, not the value") that which document a schema position describes
depends on whether the value there is a link.

**SC-47 [normative] Release — §8.15.12 (new) + §8.12.3.** `open`. §8.12.3's
strictly additive label evolution has no carve-out for re-describing what a
store's schema says about other documents. Proposed clause: in the
runtime-authorized transaction that installs a pattern over its own piece's
stores (setup, a pattern swap, a start repair), (a) claims the stored schema
describes beneath a position that, as the document stood before the
transaction, held only links, or held nothing under a position that itself
carries a writer claim, belong to the linked documents and are re-described
by the release; (b) a stamped claim may adopt a stored
unstamped claim per SC-48. Every other writer is held to strict monotonicity.
Note that both rules rest on swap authority (who may move a piece's pattern
pointer), which §8.15 should name.

**SC-48 [normative] Adopting an unstamped writer claim — §8.15.1.** `open`.
§8.15.1 names a writer by artifact hash and symbol. The proposal covers
claims that identify a file without that stamp. An unstamped claim grants
no authority. Allow a one-time authenticated migration only when file and
export match under a known pattern root and the stamp belongs to the
release (SC-47) or the verified writer. Retire file matching after adoption.

## Row-set members

**SC-49 [normative] Member addresses — §8.17.6 rule 4.** `proposed` in
[specs#47](https://github.com/commonfabric/specs/pull/47), option A.
Allow a keyed address derivation with a key unavailable to untrusted code.
The slot then carries the selection label `S` alone. Reading a member
also consumes that member's payload label. Document disclosure of the key
and observable address equality under §18.6.4.

**SC-50 [normative] Constructed references — §8.17.6 rule 4, fifth item.**
`proposed` in [specs#47](https://github.com/commonfabric/specs/pull/47),
option A. Cover both acquiring an address by writing the same content
and constructing a reference from an identifier. A protected namespace
addresses the first route. SC-49 covers guessing on the second route.

**SC-51 [clarify] Member existence — §8.17.6 rule 4, last item.**
`proposed` in [specs#47](https://github.com/commonfabric/specs/pull/47),
option C. Use the root label when present and otherwise join field labels.
Use the full join for unkeyed addresses.

## Membership and principal claims

**SC-52 [reconcile] A space's own DID is not a member of the space — §4.9.3,
§18.4.5, `Cfc/Membership.lean`.** `open`. §4.9.3's `resolveCapability` returns
implicit OWNER when `principal === space`, and the Lean model's `readerRoleB`
carries the same `p = space` disjunct. Distinguish authority to sign a
genesis commit from membership granted by the ACL. A Home space can name
the user as owner in its genesis ACL. Clarify how this affects discovery
of the viewer's spaces in SC-44.

Proposed edit: in §4.9.3, drop `principal === space` from the implicit-OWNER
line, keeping service principals, and say that a space identity is authorized
to sign its genesis commit and no more. In §18.4.5, name only the session
workspace, whose reader authority the session's admission already
established. In `Cfc/Membership.lean`, drop the `p = space` disjunct from
`readerRoleB` and its description. The soundness, completeness, and
conjunctive cross-space theorems reason about `readerOf` generically and should
not depend on the disjunct; building the model confirms it.

**SC-53 [normative] What a current-principal claim attests, and what admits
one — the audit-3.5 principal-resolution chain (§6/§8.15), beside SC-38.**
`open`. Under the proposal, an `authored-by` or `represents-principal`
claim resolved from the acting principal attests that a run acted under
that principal's authority. A separate intent atom such as
`UserSurfaceInput` would attest a gesture. Require a declared writer in
every alternative. A UI contract, where present, still requires a gesture
for writes outside protected initialization.

Specify the actor evidence for served runs and demand-driven reads. Refuse
actorless writes that would mint such a claim, including at an
`ownerPrincipal` placeholder (specs#64). Initialization on nobody's behalf
would mint no claim. A service identity alone supplies no user authority.

## Display and remote loads

**SC-54 [normative] The default display ceiling admits the prompt-caveat
family — §8.10.6, §10.1.** `open`. §8.10.6 admits caveat kinds from a
deployment's allow-list. The proposal admits the prompt-caveat family at
display, including screening tiers and `prompt-influence`, and retains the
list for other kinds. Admission leaves the caveat on the value. A screenshot,
accessibility tree or text returned to a model requires a separate model
sink decision. Clarify how to handle a clause containing alternative tiers.
SC-56 covers renders that send requests.

**SC-55 [normative] Value-relative label-map entries — §4.6.4.** `applied`
in [specs#39](https://github.com/commonfabric/specs/pull/39). Payload
paths are relative to `value`. Label metadata uses `root: "document"`.
Lookup selects the root before matching the path (§§4.6.5, 8.10.1.1).

**SC-56 [normative] A render that loads a remote resource is network egress,
decided under the remote-load policy — §8.10.6, §8.10.5.2.** `proposed` in
[specs#53](https://github.com/commonfabric/specs/pull/53), which applies the
display allowance without the material-risk kinds. The compiled row runtime
is stricter for media elements: `src` takes a stored file and no address.
A render can send data to a host without a click. The proposed network
sink decision covers both the property that triggers a load and the data
that selected the enclosing view. Apply the restriction through nested
views and reevaluate on label changes, including changes along a link.
Withhold or remove refused properties and report the refusal.

The proposed default removes material-risk kinds from the display
allowance. Should the default instead permit only public input? Account
for images, CSS and custom properties, Markdown, previews, embedded
documents and maps. A component that suppresses remote loads could still
show text. Consider selection among fixed URLs, sensitive parameters at fixed
endpoints, same-origin requests and user-initiated navigation separately.

## Private parent stores

**SC-57 [normative] A document created beneath a private parent takes the
parent's readers — the `User(CurrentPrincipal)` creator binding, beside
§8.12.4.** `open`, for the CFC spec owner's ruling. A `User` confidentiality
clause naming `CurrentPrincipal` raises a question when a second person
appends to an owner-private list. Binding a new item to the appender can
make the parent's label fail the item's write ceiling.

The proposal binds the item to the concrete `User` readers declared at
each link placement in all parents stored before the transaction. Propagate
the binding to descendants created in the same transaction. Fall back to
the actor only if the parents name no such reader. All clauses still apply.
Appending alone gives the appender no read access and cannot admit data
labeled for an unrelated reader.
