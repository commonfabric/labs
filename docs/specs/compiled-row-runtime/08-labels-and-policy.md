# Labels and policy

Module 08 of [the runtime](README.md). It says how the engine
represents labels and policy, where it checks them, what a caller may
observe, how a write through a reference is admitted, and how timing is
handled. Review it with knowledge of Contextual Flow Control (CFC) and of its
specification in `commonfabric/specs`. See the [CFC sections by
requirement](#cfc-sections-by-requirement) for the rule behind each decision
and the [questions without a section](#no-section-yet).

## Scope

The CFC specification decides what is allowed. This module decides where the
engine does that work and how much of it there is. It states no rule about
what CFC decides on its own authority: such a rule is cited from the
specification, or it is a row in [Rulings needed](#rulings-needed). Code
that depends on a row with no ruling is built as this module proposes, and
the row is decided after the build.

How labels are stored in a row is in
[Store and commit](06-store-and-commit.md). How an author declares policy is
in [Pattern language](02-pattern-language.md). How operators share work
across viewers is in
[Queries, views, and rules](07-queries-views-and-rules.md).

## Design

### Representation

- **LABEL-1.** A label in the engine is an interned identifier, local to a
  space. Confidentiality classes, which are few, are interned apart from
  integrity and provenance records, which are many and are reclaimed when
  their row is overwritten.
- **LABEL-2.** The dictionary that gives each identifier its meaning, as
  atoms and clauses, is stored in the space's database in the same
  transaction as the first row that uses the identifier. A space that is
  closed and reopened gives every identifier the same meaning and makes the
  same decisions. No identifier is ever given a placeholder meaning.
- **LABEL-3.** The components the specification distinguishes in §8.12.8
  have separate places in the row header: declared, derived, link-carried,
  and existence. A field whose declared label differs from its row's has its
  own label column.
- **LABEL-90.** A nested record none of whose fields declares a policy has
  one label: the one its field declares, or its row's. A nested field that
  declares a policy, such as a street inside an address, has a label of its
  own (DATA-68), and a read that returns the enclosing record carries the
  join of the labels of the fields it returns. An array of values has one
  label, the join of its elements'. Elements that need separate labels are
  rows of a collection (LANG-11).
- **LABEL-92.** A reader can require integrity of what it reads, with
  `RequiresIntegrity` on an input, on a field of a query's row type, or on
  an event's argument. The kernel decides whether a value meets the
  requirement with the comparison that decides a write (LABEL-47), over
  the label the value has at the read. A value that does not meet it is
  withheld from that reader, as a value above the reader's clearance is.
  An array of values has one label, so it is withheld as a whole.
  Everything that holds for a withheld value holds here: a single value is
  unavailable and refused (VIEW-79), a row in a row-set read falls under
  the read's row mode (LABEL-40, VIEW-82), and an aggregate over the rows
  is typed as LABEL-91 says. The outcome carries the confidentiality of
  the value tested, and where it decides which rows appear it goes to
  their existence (LABEL-36). Nothing gains integrity by being read. An
  input that its page leaves out has no value to test. It reads as the
  default that the reader declares, which carries no integrity. This
  requirement is proposed, and is a row of
  [Rulings needed](#rulings-needed).
- **LABEL-93.** An input of a handler that requires integrity is tested by
  the instruction that uses its value, and a member of an instance by the
  instruction that reads it. If the value does not carry the integrity, the
  run stops there without effects, and its event is refused as an event of
  the wrong type is (VIEW-84). An instruction that only hands the value on,
  to a nested block, to the next turn of a loop, to a local variable or to a
  function, does not use it. What a function returns is used. A requirement
  on an input that no instruction of the run uses decides nothing, as CFC
  §8.10.3 says for inputs that are not consumed. This includes an input that
  only an arm uses that the run does not take. A derived computation that
  requires integrity
  is not run either, and its result is unavailable and refused, which its
  consumers propagate (VIEW-80). Where declared labels already show that
  the requirement holds, the static check accepts the site and nothing is
  tested at run time (LABEL-89).
- **LABEL-94.** A person's gesture on a reviewed surface that names a
  pattern reference and the place to install it, such as adding a kind of
  reaction to a chat, is evidence (LABEL-25) that the person intends that
  place to hold the reference. Given that evidence, the write of the
  reference there is checked without the confidentiality the reference
  carries from where it was found, so the stored reference and the
  instances made from it carry the destination's label and not the label
  of the conversation the kind was suggested in. The release covers that
  reference and that destination only (LABEL-76), changes no stored label
  at the source, and does not cover the labels of values bound into the
  reference. Without the evidence, DATA-76 applies in full. This
  requirement is proposed, and is a row of
  [Rulings needed](#rulings-needed).
- **LABEL-95.** A text field's string, its version, and each of its kept
  edits carry the field's label, and an edit is a write to the field that
  integrity admits like any other (LABEL-46). An anchor's offset carries
  the join of the label of the value its writer supplied and the label of
  the text field, because the core computes the offset from the field's
  edits, and which anchors an edit moved says where the edit fell. A
  presence record is released only to sessions that may read the field,
  because a caret's offset says where text is and how long it is. This
  requirement is proposed, and is a row of
  [Rulings needed](#rulings-needed).
- **LABEL-4.** An expiry time is kept beside the label and not inside it, so
  a sliding expiry creates no new identifier.
- **LABEL-5.** Joins and checks are memoized by identifier. A memo entry is
  keyed on the policy position and the grant position it was computed at.
  Both positions advance when policy or grants change, so a revocation makes
  the entry unusable. Neither position is a constant.
- **LABEL-6.** A join or a comparison of two identifiers that has no entry
  is computed by the kernel from their meanings. If it cannot be computed it
  is a fault. The numeric order of two identifiers decides nothing.
- **LABEL-7.** Identifiers are local to a space. A row that crosses to
  another space or server is given the receiver's identifiers through the
  dictionary, field by field, so per-field integrity and provenance survive
  the crossing.
- **LABEL-8.** At commit and at each attempt, the kernel checks whether
  the person who asks may read what the request carries. That is enough
  when only the service of the deployment receives it. When the recipient
  is everyone, the payload must be readable by everyone, for example
  through a release rule. The space must also be readable by everyone
  because a value without declared readers carries no label
  that names the readers of its space. The request's integrity plays no
  part in this check. The decision is not interned as a class, because
  classes would otherwise multiply with every combination of viewers.
- **LABEL-61.** A dictionary entry is immutable. Interning an atom or a
  record whose attributes differ from the stored entry's is a fault, and no
  caller obtains a view of an entry that it can change.
- **LABEL-62.** The dictionary stores a label in the canonical form the
  specification gives for it, so two computations that produce the same
  class produce the same identifier within a space. Some kinds of atom are
  the exception: they are kept as they are and are not normalized into the
  clauses around them. An exchange unit,
  `default_ceiling ⊓ (lower_ceiling ⊔ release_condition)`, is the first
  such kind. It is interned as one atom, and a join with it is not
  distributed through its meet, because distributing multiplies the
  clauses with every exchange rule combined. Normalizing such an atom
  fully would rarely give a more compact label, since these atoms rarely
  repeat or absorb one another. The kernel's table lists the kinds kept as
  they are. Two labels that mean the same class and differ only inside
  such atoms may get two identifiers, so whether two labels are equal is
  computed by the kernel and memoized (LABEL-5, LABEL-6), and is never
  read from whether their identifiers are equal.
- **LABEL-63.** The key of a memo entry holds every input of the decision
  it records: both identifiers, the sink, the viewer's principal where the
  decision is relative to a viewer, and the policy and grant positions. A
  decision that consumes evidence, or that depends on evidence supplied
  with the check, is not memoized.
- **LABEL-64.** Expiry is evaluated at each check, against the time of the
  event or of the delivery. No check treats a label as live after its
  expiry, whatever state a timer is in. A view over rows that expire takes
  their next expiry as one of its inputs (VIEW-38).
- **LABEL-65.** Which partition a row is stored in is decided from its
  existence label. That decision is not copied into the row's declared
  label.
- **LABEL-66.** Policy state is durable: grants, revocations, the
  access-control list, consumed claims, retired fields, and declared
  policies are stored in the space's database and are the same after a
  reopen.

### Policy representation

Policy that an author declares reaches enforcement in a _portable policy
representation_: a canonical encoding of the specification's own structures,
carried in the plan and stored in the `policies` table.

A source-entry `Caveat` (§4.1, §10.1) occupies a confidentiality
clause of its own (§3.1.8). The compiled declaration uses a concept URI and
a public 32-byte source reference. It carries no claim about the writer.
The dictionary, the wire and the reference interpreter use the kernel's
ordinary confidentiality join. A labeled delivery keeps the prompt clauses
for the receiving display or agent. The harness gives a caveated part the
role `quote`, including when the same text also has evidence of a press.
The declaration authorizes no discharge (§8.10.5).

- **LABEL-9.** The representation carries structured atoms with typed
  parameters, clauses with alternatives, guard parameters, and evidence
  bindings, as §4 and §15 of the specification define them. A policy is
  never a list of strings.
- **LABEL-10.** A confidentiality clause keeps its alternatives. "Either of
  two tasters, until Friday" is one clause with two alternative principals
  and a separate expiry clause, and each taster alone satisfies it.
- **LABEL-11.** Authorship, the principal a row represents, and the
  principal authorized to write it are three separate declarations and stay
  separate through to the check. An authorship declaration records the writer
  of each edit. A separate list of writers still limits who can edit. An
  optional field declared with `RepresentsCurrentUser` represents nobody when
  empty. When present, its value identifies the acting principal.
- **LABEL-12.** An integrity requirement keeps every parameter the
  specification gives its atom. A requirement that binds a source, a role, a
  surface, and a value digest is checked against all of them.
- **LABEL-13.** A declaration that the compiler cannot carry into the
  representation exactly is a compile error. A policy value that does not
  resolve at compile time is a compile error. No declaration is dropped,
  weakened, or replaced by a default.
- **LABEL-14.** No policy behavior depends on the spelling of a type's name.
  A policy type has its meaning by its definition in the authoring types,
  resolved by symbol.
- **LABEL-15.** Which atoms survive a computation follows the classes of
  the specification's atom registry (§15): an atom the registry makes
  hereditary survives a computation over qualifying inputs, and one it binds
  to a value does not survive a change to the value.

### The kernel

- **LABEL-16.** The kernel is the part of the core that implements joins,
  flow checks, clearance, and exchange rules. It is written from the
  specification's pseudocode, function by function, in Rust, and is not
  ported from another implementation (D9).
- **LABEL-17.**
  [The correspondence procedure](../../development/cfc-spec-correspondence.md)
  and `check-cfc-correspondence` are extended to the kernel's sources before
  its first function is merged. A kernel function takes no input the
  pseudocode lacks.
- **LABEL-18.** While the Cell runtime is also in use, both implementations
  run one shared set of test vectors, and a difference between them is a
  finding against one of them, decided by the specification.
- **LABEL-19.** Every lattice entry a plan relies on is validated by the
  kernel when the plan is installed. A static label derivation in a plan is
  accepted only if the plan verifier shows it is at least as restrictive as
  the conservative join of what its function reads. §8.9.1 requires the
  component that asserts a narrower label to be trusted, and making the
  verifier that component is a ruling this module needs.
- **LABEL-20.** A host does not declare that it trusts a check the verifier
  does not perform. Where the verifier does not check a derivation, labels
  for that function are computed dynamically by the reference rule.
- **LABEL-67.** No code outside the kernel decides a flow, a clearance, or
  an exchange. The executor, the view operators, and the hosts call the
  kernel and act on its verdict. Every crate that calls the kernel for a
  decision is in the governed set of the correspondence gate from its first
  commit.
- **LABEL-68.** Every citation of the specification in this engine's code
  and documents names a section, and the gate checks each against the
  committed snapshot. A statement that something conforms, is proved, or is
  tested against another implementation names an artifact that exists at
  that commit.
- **LABEL-69.** A static label derivation removes a run-time check only for
  a flow whose two labels the plan fixes. A check that depends on a row's
  stored label, the acting principal, a grant, an expiry, or a sink's
  ceiling runs every time. A static derivation is bound to the plan's hash
  and to the policy position it was verified at.
- **LABEL-70.** The plan carries a label derivation for each observation
  and each effect of a function: each returned value, each write, each
  outbox entry, and each fault. For a query it carries them separately for
  values, membership, absence, order, and count.
- **LABEL-101.** The proposed prompt check compares a `PromptSlotBound`
  record with the host's independent capture. Source, kernel, surface,
  subject, slot and value digests, optional event, snapshot and path,
  and the source label all match exactly. The requested role is exactly
  `direct-command`, `context`, or `quote`. Only the first can supply command
  authority. The source fits the destination's confidentiality and the
  reader's integrity floor. `PromptSlotInfluence` records one invocation,
  grants no permission and does not survive a join.
- **LABEL-102.** The proposed ingest check uses host measurements of
  receipt time and the digest of the admitted bytes. It preserves the
  host's confidentiality and adds the audience for a vouched channel or
  a tool. It checks the channel and sender, pinned revision, or skill and
  endpoint against independently authenticated metadata. A URL-only fetch
  records the requested and final HTTP or HTTPS addresses and claims no
  pin. Each receipt is an `ExternalIngest` witness bound to those bytes.

### Where checks run

Checks run in four places:

| Place | What is checked | Cost |
| --- | --- | --- |
| Compile time | A flow whose labels are all declared, asked of the kernel by the compiler ([static flow checking](03-compiler-and-plan.md#static-flow-checking)) | None at run time, where the verifier accepts the derivation |
| Commit | Each written row, each outbox entry, each fault | One memoized lookup per distinct pair of source and destination label in the commit |
| Delivery | Each row or delta sent to a session | One memoized lookup per distinct label class in the delivery |
| Consumption | Exchange rules, which never change a stored label | Per consumption point |

- **LABEL-21.** The cost of a commit check depends on the number of distinct
  labels in the commit and not on the number of rows. Reads are grouped by
  label identifier as they happen. A written row takes its label from its
  handler's derivation. Where a derivation is static, the pairs are known
  before the handler runs.
- **LABEL-22.** An integrity floor is checked against the integrity record
  a write produces. Two rows written at one site can produce different
  records, because stored integrity is derived from the values that were
  read (LABEL-71). The check is therefore made for each distinct pair of
  produced record and requirement, and memoized on that pair with the
  policy and grant positions (LABEL-5). Rows of a batch that produce one
  record are checked once.
- **LABEL-23.** The verdict on a commit is reached before anything is
  written. A refused event writes nothing but its outcome.
- **LABEL-71.** The commit check receives what the run computed: its final
  branch label and, for each written field, the field's label and
  integrity. Stored integrity is derived from the integrity of the values
  that flowed into the field, by the specification's transition rules, in
  the kernel. It is never set from the acting principal alone.
- **LABEL-72.** One function computes the label of a read from the
  components of the row header and the declarations of the installed plan,
  and every path that reads a row uses it: a lookup by reference, a scan, a
  window, a search, a binding, an export, a branch, a mirror, a rule, and a
  read from another space. So a declared label that is tightened applies to
  rows already stored, and the update that tightens it writes nothing into
  them. In a declaration, the current principal is whoever reads. A rule
  that names it therefore closes a row only if a value of the row brought a
  label.
- **LABEL-73.** Every path that writes passes the same admission: a
  handler's write, a statement, a rule's write, a migration, an undo, and a
  merge.
- **LABEL-130.** A declaration of readers can name the acting principal
  (`CurrentPrincipal`). At a read, that is whoever reads. So a write stores
  the clause bound to the principal of its event: in the label of the field,
  and, where the declaration is on a collection, in the existence label of
  the row and in the label of each of its fields. Every later reader is
  checked against the stored clause (§8.12.5). The principal is the one of
  LABEL-24 and LABEL-99. For the values given at an installation it is
  whoever installs. A default in a pattern's source has no writer and gets
  no clause. For a field that each principal or session has for itself, the
  engine puts the declared readers on the written value and includes them in
  the observation of the outcome. A role in the clause is stored with the
  members it has at the write. The
  clause is added after the event is admitted, so it does not limit the
  other writes of the event. This requirement is proposed, and is a row of
  [Rulings needed](#rulings-needed).
- **LABEL-131.** A write that replaces a value in such a place does not
  depend on the label of that value, if everybody who may know the row may
  also know what decided the event. Otherwise the label of the replaced
  value counts as something that decided the event, because the person who
  stored the value finds it gone (§8.12.5). A write to a collaborative text
  always depends on it: the edit says how long the text before it was, and
  the field keeps its edits (LABEL-95). This requirement is proposed, and is
  part of the same row as LABEL-130.
- **LABEL-132.** An event commits with the calls that it makes in its space, or
  stores nothing (CALL-8). So whoever may read something that one of the
  handlers stores learns that none of the others failed. What any of these
  handlers read therefore counts for each write, each request and each new
  instance of the event, as if one handler had read and written all of it
  (§8.12.5). That holds also for a handler that changes something before it
  calls, and for what an earlier call changed. The engine runs the event, and if
  a handler changed something that was not checked against the reads of the
  others, it runs the event again with the joined label. If a change still lacks
  a part of the joined label after that, the event stops with a fault, and the
  server logs it.

  Open problem: a value can also decide how much fuel a handler uses, and so
  whether the event runs out of it. The check of a write does not count that, for
  one handler or for several. The label of a run's fuel names every value that
  the run read, so checking writes against it would refuse events whose cost is
  the same for each value.

  The outcome of the event, the answer that a rule keeps of its event, and an
  error about one of the handlers also show whether all of them succeeded. So
  each carries the joined label of the handlers that ran, including one that
  failed ([VIEW-68](07-queries-views-and-rules.md#rules)).

  A call into another space is an event of that space. It runs after this event
  has committed, so its own failure decides nothing here. It is made only if
  none of these handlers failed, so what they read is part of its label. In a
  space that not everybody can read, that includes the limit to its members, if
  any of the handlers read something that the space stores.

  This requirement is proposed, and is listed under
  [Rulings needed](#rulings-needed).
- **LABEL-74.** A check that lacks an input it needs stops the operation with
  a fault. Only a decision of the kernel can give the reason `label`. This holds
  for a missing baseline in a comparison of declared labels, a missing set
  of members, a grant lookup that names no resource or no grantee, a
  missing time, and missing context for evidence.
- **LABEL-75.** Every input of a decision comes from stored state or from
  the authenticated session: a principal's clearance and integrity, a
  row's labels, the declared floor and the write ceiling of a field from
  the declared schema (PLAN-87), the partition a read includes, and the
  lattice from the dictionary. None is
  a parameter of a request, an operand a compiler chose, a value a host
  passes in, or a field of an object a caller holds. No argument selects
  an exemption from a check.

### The acting principal and evidence

- **LABEL-24.** The acting principal of an event is the principal that the
  session authenticated as. No field of a request selects it.
- **LABEL-25.** Evidence that a person made a gesture on a reviewed surface
  comes from something the server did not construct itself. The server never
  builds the evidence it then verifies, and no evidence field has a default
  that passes.
- **LABEL-99.** An event that no session sent has the acting principal that a
  record fixes, where that principal's own act made the record. A rule's
  firing has the rule's principal (VIEW-63). That of an event issued once in
  the space scope is the creator of the instance, whom the record of its
  creation names (VIEW-90). An upgrade that a follow admits has the follow's
  issuer
  ([FOLLOW-27](25-releases-and-following.md#which-principal-an-upgrade-under-a-follow-acts-as)).
  A runtime update has no acting principal and names the host (LIFE-90).
  The server chooses no acting principal for any event, and it tests the
  record against current state at each such event: a rule's principal and
  its installer for access (VIEW-67), and a follow for whether it holds,
  which does not depend on the role its issuer has now (FOLLOW-12). Such
  an event carries no evidence of a gesture. For an upgrade under a follow
  the owner ruled this, and it is a row of
  [Rulings needed](#rulings-needed).
- **LABEL-108.** A firing of an issue (VIEW-90) is an event of the principal
  it runs as for every decision: its role, what it reads, its user partition,
  and the integrity of what its handler writes (LABEL-46). It is not that
  person's gesture and it states nothing new in their name. It carries no
  evidence (LABEL-25), and it adds no authorship to a value. It does not
  attest that a row represents that person, because the handler chose which
  values the row holds. A value keeps the integrity it had: a field a person
  authored keeps that authorship where a firing passes it on unchanged
  (LABEL-116), also into an optional field or one of several types, and text
  that a handler composes has the integrity of the handler's plan and no
  person's. A connector's response and a tool call the engine makes for a
  model follow the same rule. A request to an agent harness is judged by this
  ([EFFECT-62](10-effects-and-agents.md)).
- **LABEL-112.** An event from a session that acts for a principal
  ([IDENT-13](22-identity-and-delegation.md#acting-for-a-principal)) adds no
  `AuthoredBy` for that principal, to a field or to a file it uploads. It
  can attest that a row represents the principal. A session adds no claim
  about the acting principal to a value that carries another person's
  authorship unchanged (LABEL-116). What the delegate writes
  to a field that declares authorship carries
  `AuthoredFor { principal, delegate }` (§4.9.6), minted by the server from
  the authenticated delegation. The atom states that the
  delegate wrote the value in a session that acts for the principal. It does
  not state that the principal asked for the value or saw it. It belongs to
  one value, as `AuthoredBy` does: a computed or replaced value does not
  inherit it, and a firing that passes the value on unchanged keeps it. A
  requirement for `authored-for` a principal is met by `AuthoredFor` that
  principal and by `AuthoredBy` that principal, so direct authorship ranks
  above writing for someone. A requirement for `authored-by` is never met by
  `AuthoredFor`. Replacing a requirement for `authored-for` a principal with
  one for `authored-by` the same principal raises the floor (LABEL-53), and
  the reverse is refused. A delegate that sends the principal's own words again is
  still their writer. No sink's configured integrity may hold either atom. A
  branch refuses a write to a relation that declares authorship, whoever
  sends it. Every reader of the field can read the delegate's identifier in
  its label.
- **LABEL-26.** The context a boundary check receives carries what §8.10 of
  the specification gives it, including the purpose and the identifier of a
  consumed intent.
- **LABEL-27.** A discharge, such as an approval of a document, is bound to
  the version of the content that was approved. A check that the discharge
  applies compares the digest and not only the reference. A change to the
  content after approval makes the discharge inapplicable.
- **LABEL-28.** The commit check receives the entity and the position being
  written, so evidence that is scoped to one write cannot be used for
  another.
- **LABEL-76.** A discharge applies only to the value it names.
- **LABEL-77.** Consuming a grant or a claim that can be used once is part
  of the transaction of the event that uses it. A refused or failed attempt
  consumes nothing, and a second use is refused, after a restart as well.
- **LABEL-78.** A record of consumed claims is kept apart for each
  confidentiality class, so a caller at one class can neither detect nor
  consume ahead of a claim at a class it may not read.
- **LABEL-79.** Evidence that this engine calls a signature is an
  asymmetric signature verified through `@commonfabric/identity`. A keyed
  hash is called a keyed hash, and the holders of its key are named as
  trusted.
- **LABEL-129.** A text that a person gave by a press can keep the evidence of
  it, in a field that declares this with `CommandByAction` (LANG-121). When the
  server has verified the gesture, it binds the texts of the press: the texts
  that the person entered, those that the control disclosed, and the whole text
  of the control, which has each disclosed value in its place. A control that
  shows words beside a value that it does not disclose, or beside a component
  with words of its own, has no such text, because its words alone are not what
  the person saw. A control without words has the name of its action instead,
  also if it shows only a computed label. The control's name,
  its surface and the evidence that it requires are literals of the pattern
  (LANG-122), so no value can take the name of a declared control. A nonempty
  text that the handler of this event writes into a field that declares this
  handler, action, surface and evidence, and that equals one of the bound texts
  or one of these after `trim()`, carries `PromptSlotBound` in its integrity,
  with the role `direct-command`. The plan lists these fields for each control
  (`commands` in its interface section). The verifier requires that each is a
  text and that a reviewed press calls the handler, and the engine checks at
  each write who may write the field. When the event runs, the server evaluates
  the page of this person again, and accepts only a control that its templates
  then show. The browser checks visibility and occlusion at the press
  (CLIENT-65). The server can verify only what the template shows. The evidence has the kind of
  the program that checked the press as the kernel, the person as the subject,
  the control as the surface, the event of the press as its space and its event
  number, and the digest of the text.
  The surface names the control by the names of its surface and its action, and
  by its plan, its template and its node. The evidence has no digest of what the
  control disclosed, because a reader of the text need not be a reader of every
  value there. A pattern cannot write or declare it, and a delegate's session
  and a review that the server's challenge starts give none. It is a claim about
  one value, as authorship is: an unchanged copy that a firing writes keeps it
  (LABEL-108), and any other value, a join, and a copy that a person's own later
  event writes do not. It adds no reader of the text. Who reads the text can
  also read who pressed which control. The evidence goes where the text goes,
  also to another space or server, as the rest of its label does. Each press
  makes a label of its own.
  A command holds only for the chain of events that the press began. Where the
  server builds the request of an `agent` call, it leaves out the evidence of
  every press that did not begin the chain of this request. The run then has the
  text as background. The store names the events that began a chain in the space
  (VIEW-90), also after a restart. The answer to a request begins a chain of its
  own. An event that the pressed handler sends to another instance does not
  carry the texts of the press, so what its handler stores has no such evidence.
  The search for a press ends after 1,000 commits of a chain. A rule that a
  change of another space starts gets the presses with the queued change.
  When the rule handles several queued changes together, it gets their
  combined presses. If the server stops before it has queued the change, or
  a pattern was installed or changed in the same commit, the rule gets none. A run that a read of a page starts has
  no press.
  A harness decides what it accepts, and tells the model which control gave the
  command (RUN-15, CFC §18.3.1.1).
- **LABEL-110.** When evaluating exchange rules and policy clauses that
  name a space, the kernel generates the `HasRole` point fact (`reader` or
  higher under
  [SPACE-10, SPACE-15](21-spaces-and-membership.md#members-and-roles),
  §4.9.3, §18.4.5) in `O(1)` per cached `(principal, space)` pair against
  that space's published role snapshot before running fixed-point clause
  and alternative evaluation (§§4.3.4, 4.4.5), memoizing decisions under
  LABEL-5 and LABEL-63 with `(space, policy_pos, grant_pos)`. When the
  named space is hosted on another server, the lookup reads a current
  per-principal role-membership lease from that server for display,
  triggers an asynchronous lease fetch and reactive subscription
  reevaluation (§18.4.5) when a lease is initially absent so an arriving or
  renewed grant upgrades without a row write, takes the freshness fence for
  a dependent commit, and fails closed under LABEL-74 whenever no current
  lease is held
  ([XSPACE-65](12-across-spaces-and-servers.md#chains-diamonds-parked-rules-and-membership-across-servers)).
  A space's member list is never expanded into a disjunction
  of per-principal atoms inside an interned or stored label, so dictionary
  entries stay bounded at any member count and a membership change
  invalidates clearance decisions in proportion to active viewer classes
  without rewriting row labels.
- **LABEL-111.** Every durable client event in `batch_log` carries an
  asymmetric ML-DSA-65 signature verified against the session's
  authenticated key ([CLIENT-112](09-client-and-rendering.md)), or belongs
  to a micro-frame chain sealed by one (CLIENT-115). An unsealed
  micro-frame carries a 16-byte session keyed hash (CONN-26), which is a
  transport authenticator between client and server (LABEL-79) and never
  evidence of a gesture (LABEL-25). While unsealed, a micro-frame is
  admitted only to a handler the plan verifier marks
  `speculative-coalescing`—a shared `Text` `applyChanges` handler whose
  steps compose into one `DATA-82` change set or a pure value-replacement
  setter whose final step replaces earlier steps in the burst, never a
  non-composable accumulator—and is refused for any `TrustedActionWrite`
  (LABEL-103), any gesture release of a pattern reference (LABEL-94), any
  change to the monotone plane (LABEL-51), any `outbox` effect, and any
  cross-space write or published head (XSPACE-12), and its writes pass the
  kernel's confidentiality and integrity checks before entering the
  speculative live root (STORE-88) or any provisional delta (VIEW-93).

### Labels inside a function

The reference interpreter in [Core execution](04-core-execution.md) gives
the meaning. In summary:

- **LABEL-29.** Each value carries a label. Each run of a function has one
  _branch label_, which starts empty and only grows (D12). When a run
  branches on a value, the value's label is joined into the branch label.
- **LABEL-30.** Everything a run returns, writes, enqueues, or faults with
  after that point carries the branch label, whether or not the branch
  assigned it. A value that an untaken arm would have assigned, an early
  return, and a failed assertion are therefore all covered.
- **LABEL-116.** A value that a function passes on unchanged keeps its
  integrity, however it was chosen (§8.4.3). This holds for an element read by
  its position, an element of a list made with `concat`, `with`, `toSpliced`,
  or `toSorted`, a value of a `Map`, the result of an arm or of a loop, an
  argument and a result of a call, a value held in a local, and a value that
  an instance reads from the output of another one. An input linked to a
  field takes that field's evidence at each read. The class supplied with a
  link or a literal contributes only confidentiality. The server records who
  submitted a literal from the authenticated session (§4.9.6, LABEL-112),
  including when a delegate adds limits on its readers. A minimum, maximum,
  distinct value or group key keeps only the evidence common to all sources
  of that equal value. A change of stored encoding, such as replacing negative
  zero with positive zero, computes a new value. A record rebuilt from its
  fields is new, and each field keeps its own evidence. What led to the choice
  adds its confidentiality and takes no integrity away (§8.9.2): the
  condition, the position, and the branch label. A text that Ada wrote is
  therefore Ada's wherever a pattern shows it, stores it from a firing
  (LABEL-108), or sends it. The value's integrity does not state who made the
  choice. Evidence that an endorsed operation produced the value (§8.7.2)
  covers what the operation read, so the value loses it where a module policy
  governs what led to the choice (§3.8.4). A value that an operation computes,
  from one operand or from several, is a new value. It has only the integrity
  that all operands and the branch label share and that LABEL-15 lets survive
  a computation. A record of which an instance reads only some fields from
  another one is a new value too, and each field keeps what it had. A constant
  chosen by a condition has no author either, also where a person wrote what
  the condition reads.
- **LABEL-117.** An array, a record, a `Map`, a `Set`, or an optional value that
  a function makes has a label of its own, and each value in it keeps the label
  it came with.
  The container's own label covers how many values it holds and where they
  are. It carries the labels of what decided that: the position given to
  `list[i] = value`, the positions given to `fill`, the position and the count
  given to `splice`, the key of a `Map`, and each value of a `Set`, which leaves
  out a value that it holds already. The branch label covers a change under a
  condition (LABEL-30). So `own.push(text)` leaves `own.length` public if `text`
  is private, and `if (text === "x") own.push("a")` makes it private.
  - A use of the whole container carries the label of everything in it at that
    moment. Examples are a text from `join` or `JSON.stringify`, a stored field,
    an argument of an event, an argument of a new instance, the key by which a
    query groups its rows, and a value by which a handler looks up a row. An
    array inside a record counts with what it holds then, not with what it held
    when the record was made.
  - What a view shows has the label of everything that was read for it, not only
    of its result. A page that counts such an array is still refused for a
    person who may not read an element.
  - A value that is too deep to go into another fails with the label of
    everything in it and of everything that the function has read. An element
    that `pop`, `shift` or `list[i] = value` took away can still count toward
    the depth ([open questions](#open-questions)).
  - A value that is added takes away the container's own integrity that it does
    not have too.
  - CFC §8.5.6.1 keeps the confidentiality of a container's members apart from
    that of its structure. This label is narrower than the join of all that the
    function read, which §8.9.1 allows to a trusted implementation: the
    interpreter in the core, which gives each operation its explicit inputs
    (§8.9.1.2).
- **LABEL-31.** Ending a branch's contribution where the branch ends is a
  narrowing, and this design has none (PLAN-40). A list of the values the
  arms assign is not enough to make one sound: an arm that returns, faults,
  or leaves an outer block assigns nothing and still tells an observer
  which way the branch went, a local array, `Map`, or `Set` is changed in
  place without an assignment, and two arms that cost different fuel
  differ in whether a later step runs. The depth of a control stack is not
  evidence either: two paths that reach a branch at the same depth can
  carry different labels. The owner has ruled that there is no narrowing
  for now ([Rulings needed](#rulings-needed)).
- **LABEL-80.** A test for whether a row is present carries the same label
  whether it finds the row or not: the label of the key, joined with the
  existence label the relation declares for rows the test could match.
- **LABEL-81.** A value that advances with writes is visible only at the
  label of the writes that advance it. This covers positions, the version
  in a row header, order keys, and counts of rule runs. Each scope
  partition has its own positions, and a row's version is a position in its
  own partition.
- **LABEL-82.** A rule's run starts with a branch label that carries the
  labels of the row that triggered it, before and after the change.

### Observations

An _observation_ is anything a caller can tell apart: a result, a refusal, a
fault and its code, the fuel a run used, a count of rows read or withheld, a
timing the engine reports, and an audit record.

- **LABEL-32.** Every observation carries the label of what it depends on.
  When an argument names an instance of the same space, the server joins
  the label of its existence to the reference before running the event.
  A handler can keep the reference only where that label allows it. A sender
  who may not know of the instance gets the refusal for one that does not
  exist.
- **LABEL-33.** A caller who may not read that label receives one uniform
  refusal in the observation's place. The refusal is the same whether the
  cause was a result, a fault, or an assertion.
- **LABEL-34.** Fuel used, work counters, and timings are not returned to a
  caller who could not read everything the run read. They are available to
  an operator through the server's instrumentation.
- **LABEL-88.** A refusal by a commit check records the site whose flow was
  refused, as a function and an instruction of the plan, and the
  identifiers of the source and destination labels. The record is an
  observation, labeled with what the refusal depends on. A caller who may
  read that label receives it, and a tool that has the plan's debug section
  shows the source locations of the site and of its influences (PLAN-82).
  Any other caller receives the uniform refusal of LABEL-33, with no site.
  The record holds positions in the plan and label identifiers, and never a
  value of a row.
- **LABEL-96.** A reader or writer in their own unrestricted session may
  read the source of a version that runs on an instance they can see in
  the space (LIFE-15). An owner may also read an unused pattern (LIFE-72).
  The server checks at each request, independently of subscriptions and of
  the plans the client holds. The rule covers the bundle, lock, guest files,
  source record and debug section, including linked declarations in the
  bundle. An agent acting for a member, including an owner, cannot read
  source. A revision has no recorded label, so a session with a read bound
  cannot read it. A request outside this rule gets the uniform refusal of
  LABEL-33, whether or not the space holds the plan. A bundle gives its plan
  no integrity. A gesture on the template names the plan by hash (CLIENT-70).
- **LABEL-126.** When a server compiles a bundle again under the
  conditions of LIFE-90, whoever asked for it, statements about the
  replaced plan also cover the new plan, and so on through later
  recompilations of that bundle (§8.15.12.1). This holds for a writer list
  that names a handler of the replaced plan, which then also names the
  same handler of the new one, for writer lists of other patterns, for
  endorsements, and for what a publisher signs about a plan. A withdrawal or a hold of the old plan does not cover a plan
  that the publisher itself released. Revoking a statement ends it for
  every plan it covered. A statement about the new plan does not cover the
  replaced one. Where the new plan's own declarations require one of its
  own handlers, a value that the same handler of a replaced plan wrote is
  accepted. A requirement stated elsewhere that names the new plan does
  not accept it, because the value's integrity still names the old plan.
  New source starts a new chain. Where it compiles to the plan the space
  runs, that plan keeps the statements it had, and a later recompilation
  of the new bundle passes on only statements about that plan. No setting
  governs this. An endorsement by a plan's hash alone also covers what
  later compilers make of every bundle that gives this plan today. An
  endorsement can therefore name the bundle's hash too. It then covers
  only plans that are known to come from that bundle, so it does not hold
  for a release whose bundle no trusted server has compiled. A surface
  that makes endorsements offers this where the endorser had the source.
  This requirement is not built.
- **LABEL-89.** A verdict given at compile time is the kernel's answer over
  declared labels (CORE-99). A site whose decision depends on a row's
  label, a grant, the acting principal, the label of an argument, a time
  such as an expiry, or the recipient of a sink, or whose derivation is
  `Dynamic`, is checked at commit, whatever the compiler reported.
- **LABEL-98.** A wish adds nothing to a label and takes nothing from
  one. A value read through a wish carries the label of the export, and
  as a reference it carries the label of where it was found (DATA-12),
  which is the field of the root instance behind the export. The
  supplier of a wished reference (LABEL-46, LABEL-48) is the root
  instance that exports it. A requirement the wisher states on the
  input, such as that a profile represent the acting principal, is
  checked against what the value carries (LABEL-92), and a wish supplies
  none of it. A read of a home is made as the person whose home it is,
  so nothing of one person's home is read for another. A reference read
  through a wish and then stored is read by each later reader as that
  reader, who is given what that reader may read, which may be nothing
  (DATA-95). A write of such a reference into shared state is checked
  as any flow is. No wish releases its label, and no gesture does:
  LABEL-94 covers a pattern reference and nothing else. Where the write
  commits although the export declares a confidentiality, the act that
  writes it is itself a release under the declared policies, as sending
  a message releases its author's profile to the conversation, and that
  release is checked as the release of any labeled value is.
- **LABEL-100.** The observation in `described` has the label of the
  instance's existence. Apply READ-6 before assigning the session label
  identifier or sending its dictionary entry. This proposal covers the
  root and each child.
- **LABEL-104.** The result of `principalOf` (LANG-123) is computed by the
  kernel from the label the value has at the read. It carries the
  confidentiality of the value it was asked about, as the outcome of an
  integrity test does (LABEL-92), and, where the value was reached
  through a reference, the reference's link-carried label (DATA-12). It
  carries no integrity: a principal read from a label is data, and a
  write that depends on it is checked as any write is. An atom whose
  record the reader may not learn (XSPACE-41) attests nothing to that
  reader, so a label the reader cannot observe and a label that holds no
  such atom give one result. This requirement is proposed, and is a row
  of [Rulings needed](#rulings-needed).
- **LABEL-105.** Bytes that a person uploads have no label of their own.
  Until a row holds their reference, the receipt admits only the
  principal that uploaded them (EFFECT-58). The reference in the event's
  argument carries the authorship of whoever uploaded them, which for a
  session that acts for a principal is the delegate's (LABEL-112), and an
  `ExternalIngest` atom that the server mints at the upload, bound to the
  hash, with the upload as its channel and the space as its audience, as the
  atom registry of the CFC specification defines that atom. For a picture that
  the server downloaded from an address that a person or their agent gave
  (EFFECT-76), the channel is `picture-address`. It says that the picture is
  from the web, and nothing in the label says from where. Stored, the reference
  has the label of the field that holds it, joined with what flowed into the
  write, and the bytes are released only as that value is
  (EFFECT-59). The media type and the size carry the reference's label. The
  same bytes held by two fields are released under each field's label apart,
  and whether one exists is not observable through the other (EFFECT-57).
  The file's name is an argument the client supplied and is labeled as any
  argument is. This requirement is proposed, and is a row of [Rulings
  needed](#rulings-needed).
- **LABEL-106.** A presence field is governed as any field is. Its declared
  confidentiality, or its space's where it declares none (D38), decides who is
  sent a room's entries and who learns whether a room has any. Publishing an
  entry is a write to the field. It is admitted to a principal whose role
  admits a write ([SPACE-10](21-spaces-and-membership.md#members-and-roles)),
  and it is decided by integrity against every requirement that applies to the
  field, as any write is (LABEL-46, LABEL-47). With no declaration, a `writer`
  publishes and a `reader` does not, and a pattern that wants the entries of
  some members only states that requirement on the field. An entry has the
  integrity of its acting principal, which the server states from the session,
  and of the values that flowed into it. It has no handler's integrity,
  because the write is made in a client. An entry is released whole: its
  value, its principal, and the fact that the session is connected go to every
  session that may read the field. The value a session publishes carries the
  label that the kernel in the browser derived for it, as for any value
  computed from session-scope rows (CLIENT-55). The publication states that
  label, and the server relays the value only where the label flows to the
  field's. A value read from `present` carries the field's label.
- **LABEL-107.** A guest frame's label
  ([CLIENT-75](09-client-and-rendering.md#guest-frames)) is empty when the
  frame is made, because a frame has no storage and no network and so holds
  nothing from before. The label of each thing delivered to the frame joins
  it: an input, a row, a field, an entry of a room, a field of a profile
  record, and the member list, which is labeled with its space
  ([SPACE-21](21-spaces-and-membership.md#the-space-instance)). The files of
  the guest carry no label (LABEL-96). The handle of the viewer's own
  principal, given as `self`, joins nothing: a session's principal is what
  every event of that session states (LABEL-24), and a guest can do nothing
  but send events and publish presence as that session. An event from the
  frame carries the frame's label as the label of each argument, and a
  presence value from it carries the frame's label as its label
  (LABEL-106). The commit and the relay check those flows as they check
  any.
- **LABEL-109.** A title and the address of an inside link are values shown to
  the viewer, and each is checked as any hole is, the address under the label
  its reference carries (DATA-12). An inside link whose target is on another
  deployment sends that deployment the address, as the person
  ([ADDR-5](18-addresses.md#the-authority)). Following an outside link is the
  person's act. It sends the URL to its destination, and it releases that the
  link was there, so the labels of its row and of its view do not count. The
  label kernel decides from the labels of the URL and of what chose it
  (LABEL-116) whether a viewer is sent the URL:

  | The URL | Who is sent it |
  | --- | --- |
  | A person entered it, and no code computed it (LABEL-46, LABEL-120) | Each viewer whom every limit on it names as a reader |
  | A constant of the plan | Everyone, if its labels admit everyone |
  | A `mailto` or `tel` location | Each viewer who may read it, because the program on the person's device shows the draft or the number before anything is sent |

  Any other URL is withheld. A URL that code composed is withheld also where its
  labels admit everyone, because a value of a private space carries no label
  that says so. A constant has the labels of what decided that it is drawn
  (LABEL-116), such as those of the row that code draws it for. It is withheld
  where they do not admit everyone, because a pattern could otherwise tell a
  site a private value by which of its own URLs it shows. Spaces around a stored
  URL are not part of it, and the viewer is sent the URL without them. Whoever
  reads for another person by a grant is the viewer here: the grant lets them
  read what that person may read, and not send it to a site. No surface of the
  host reviews a URL, and nothing is sent before the person acts
  ([CLIENT-110](09-client-and-rendering.md#links-and-the-title)).

  A text counts as entered when it arrives: the event comes from a binding of a
  page that the server gave to the person's own session, and every binding of
  that handler fills the field with the text of a text control. A call by the
  handler's export identifier, an event of a session that shows no page of the
  instance, an agent's event, the message of a guest frame and a value that the
  session kept mark nothing. The server cannot tell a page from a program that
  signs in with the person's key and asks for that page. A check, a loop, a helper or a
  choice passes the text on with this evidence, and adds the limits of what
  decided it (LABEL-116). A text that an operation computes does not have it,
  except where LABEL-120 keeps it. A space stores the evidence with each
  combination of readers and authors that a field has. A branch adds no such
  combination. If the space lacks it, the branch stores the text without the
  evidence. When a branch is merged, a handler that is also exported marks
  nothing, because the log does not say whether a page called it.

  Open problem: a control can show a text that the pattern gave it. If the
  person sends that text on, it counts as entered, although code may have
  composed it. [Change 5 of plan
  3](../../plans/runtime-layers/03-arguments-and-press.md) ends this.
- **LABEL-120.** `trim`, `trimStart` and `trimEnd` keep the evidence of who
  wrote their text and of who entered it: `AuthoredBy`, `AuthoredFor` and the
  mark of LABEL-109 (§8.7.2). All other evidence of the text drops, as for any
  computed value, also a receipt with a digest, because the digest no longer
  fits. The result has the limits of the text and of what chose it. The operation
  decides this, and not whether the text changed. Another operation joins the
  three only if no other value decides its result and a person reads the same
  characters in the same order. `slice`, `replace`, `+` and a template can drop
  or add a word, and `toLowerCase` changes what a person reads.
- **LABEL-35.** The paired-worlds test in
  [Verification](14-verification.md) holds every program to this: two states
  that differ only in data a viewer may not read give that viewer identical
  observations. For each collection the viewer reads, the states agree
  on whether anything is withheld. A strict refusal or a collection's
  declared `skip` can reveal that fact (REPLICA-10). Which rows, how many
  and what they contain remain hidden.

### Projections

- **LABEL-36.** A projection carries the labels of the fields it returns.
  The labels of whatever decided which rows appear and in what order
  (predicates, join keys, order keys, and the references followed) go to the
  existence component of each output row that depends on it (LABEL-118).
- **LABEL-118.** A step of a query that works on one row at a time (a scan,
  a filter, a `map`, or a lookup for each row) puts what it reads for a row
  into the label of that row. It does not put it into the label of another
  row. With one private task among many public ones,
  `s.tasks.map((t) => ({ title: t.title }))` gives one private row, and the
  other rows stay public. A step that looks at several rows at once (a sort
  by a field, a window, a group, `distinct`, `flatMap`, `reduce`, a join, or
  `find`) puts what it read into the label of every row it returns. A
  function that reads its row's index, the array itself, or an aggregate
  over the array gets the label of the whole array. A step has the labels of
  the steps that it takes its rows from, and of no other step. A list that
  only the function of the step reads has a label of its own. If a filter
  reads it, or a function decides with it how many rows there are or their
  order, the resulting list has the label, and so has every row. A private total on a page
  or in a row therefore leaves the other values there public. The label of the
  result as a whole, which covers its length and its order, is the join over
  all rows, including those that a filter left out. This follows CFC §8.5.4.3,
  which gives an element the label of its own reads and gives the container
  the observations of membership, order, and length. Integrity follows the
  same division: a field a row copies keeps its author, and a row never
  gains evidence that only another row carries.
- **LABEL-119.** The label of a row covers every read that decided that the
  row is present. That a filter left another row out is part of the label of
  the whole result only, and nothing under a row's own label says so. A
  fault or a reached limit in one row refuses the whole list, and only the
  label of the whole result covers that. In a view, a fault in the function
  of a `map` leaves only that row's value unavailable (VIEW-79), under the
  label of that row. A strict read (LABEL-39) still refuses the whole list
  when a row of it is withheld. A list that a pattern passes to a child
  pattern keeps the label of the whole list on each element. A request that a
  row makes ([LANG-150](02-pattern-language.md#effects-as-derived-values)) has
  the label of that row. On a page, a refused list makes no requests, and only
  the label of the whole result covers that. An event that `once` sends from
  inside a `map` has the label of its own row where the rows are evaluated one
  at a time ([VIEW-110](07-queries-views-and-rules.md#rules)), and the label of
  the whole list elsewhere. So has a request that is made for such an event, and
  a row that fails does not hold back the requests of the others. Whether an
  event is sent depends on the whole key, so the event and the answer of a call
  of `once` or `agent` also have the label of each value in the key.
- **LABEL-37.** A viewer who may read an order's flavor and not its delivery
  note can read a list of flavors, unless the note decided which orders are
  listed or how they are sorted.
- **LABEL-38.** A row whose existence is confidential is not disclosed by a
  lookup that names its identifier.

### Row-set reads

- **LABEL-39.** A row-set read fails by default when a contributor is
  withheld, as §8.17 requires.
- **LABEL-40.** Dropping withheld rows is `skip`: declared, permitted by
  policy, and audited. Strict is the mode of every read that says nothing.
  `skip` is never a reader's choice. Only the schema of the relation that
  owns the rows can permit it. A pattern, a query, a binding, an input, a
  request, and a plan can each ask for strict where the schema permits
  `skip`, and none can ask for `skip` where it does not.
- **LABEL-91.** A schema permits `skip` for listings, for aggregates, or
  for both, and names the two apart. In a listing (a filter, a projection,
  a window, a join, a distinct, or a search) each returned row stands for
  itself, and a reader who gets fewer rows is not told anything false. In
  an aggregate (a count, a sum, a minimum, a maximum, or a group) one
  value stands for every row, and a value computed without the withheld
  rows reads as a total it is not. Permission for listings is therefore
  not permission for aggregates, and the type of a `skip` aggregate says
  that it may be partial, so code that needs a total does not accept it.
- **LABEL-41.** The result of a `skip` carries the join of the rows that did
  contribute. The audit record of a `skip`, and any count of withheld rows,
  go to the audit log and are not returned to the viewer.
- **LABEL-42.** An aggregate keeps its contributors' labels with their
  multiplicities, so removing the last contributor that carried a clause
  removes the clause.
- **LABEL-43.** A refusal of a row-set read reaches whoever asked as a
  refusal, across a binding, a space, or a server. It is never turned into
  an empty result.
- **LABEL-44.** A statement whose existence is confidential is stored in its
  issuer's partition, so one member cannot make a shared read fail for
  everyone by adding a private row.
- **LABEL-83.** Every operator that can drop a row or refuse because of a
  withheld row has its mode in the plan: filters, projections, windows,
  joins, distinct, and aggregates. The compiler checks the mode against the
  skip policy of the relation whose rows may be withheld, which in a join
  is the joined relation's. The response to a request that a row makes has the
  label of that row (LABEL-119), so the policy of the row's own relation decides
  there too.
- **LABEL-84.** An audit record is written durably with the read it
  describes and is readable only by the audience the policy names.
- **LABEL-85.** A withheld contributor refuses a strict read also when the
  viewer may not know that it exists (LABEL-39). The refusal tells the
  viewer that something is withheld and no more, which §8.17.2 accepts. A
  collection that declares `skip` can still be listed. A filter that a
  request supplies cannot change whether a row the viewer may not know of
  causes a refusal.

### Writes through a reference

Holding a reference gives no permission to write, and passing one passes
none (D6).

- **LABEL-45.** A plan declares, for each reference it takes as input, and
  for each writable field of an interface it reads members through
  (LANG-85), the fields it writes. The plan verifier checks that the
  declaration covers every write in the plan's functions. A pattern may
  pass another a reference that it only reads itself, and the recipient
  may declare that it writes through it.
- **LABEL-46.** Each write is decided at commit by integrity. The write's
  integrity is that of the acting principal, the handler's plan, the values
  that flowed into what is written, and the supplier of the reference it is
  written through.
- **LABEL-47.** A write has to satisfy every requirement that applies to it.
  Deleting a row counts as writing its membership and every field of the
  row. The commit checks each field's writer requirements even when the
  handler never reads the field. If one fails, the whole event is refused.
  A requirement can be stated in three places:

  | Where | Stated by | What it requires |
  | --- | --- | --- |
  | The field | The schema of the pattern that owns it | What any write to the field must carry |
  | The reference | Whoever passes it | What a write through this reference must carry, in addition. A reference passed for reading only states a requirement its recipient cannot meet. |
  | The input | The recipient's plan | What the supplier of a reference must carry before the recipient writes through it |

  A handler can write to a collection that its instance got as an input. The
  plan of the instance that owns the rows states the requirements of the field,
  resolved with that instance's inputs and with the person who created it. The
  handler that writes is one of the recipient's plan, so a write policy that
  names a handler of the owner does not admit it (LABEL-103). A protected field
  that the handler leaves out of a new row gets the default of the owner's plan
  (LANG-120), so the recipient does not choose that value.

  An instance that reads such a collection shows a row by the rules of its own
  plan. Where the owner names the readers by a role, that plan has to name the
  same people or some of them. Otherwise it would show the rows to people whom
  the owner excludes, so the collection is not available there.
- **LABEL-48.** Counting the supplier's integrity applies whether or not the
  recipient states a requirement on its input. It keeps code that is trusted
  to write from lending that trust to an untrusted supplier's choice of
  target.
- **LABEL-103.** A field's write policy (LANG-120) is a requirement of the
  field (LABEL-47). It names a handler by the plan that holds the handler
  and by the handler's permanent identifier, which are the pair of
  §8.15.1, and it does not change from one write to the next (§8.15.3).
  For an existing field or collection membership, an admitted update
  (LIFE-59) can replace the explicit set of handlers and their paired UI
  contracts (§8.15.12). The verifier compares the locked symbols and
  checks mandatory gestures both across the field and on retained
  symbols. A field keeps an independent UI condition even if it has
  just one handler. A scalar pair identifies that handler in the
  condition. A condition without this binding remains independent when
  the same field is compiled against its existing lock. Owner
  requirements, authorship, represented principals, certification
  conditions, reference contracts and LABEL-86 still apply. The new set
  governs later writes to all rows. Each gesture still needs fresh
  evidence. A write under a trusted-action policy (LANG-121) is
  subject to §8.15.9. Deleting a row with a `TrustedActionWrite` field
  requires the declared press just as setting that field does. The
  handler that writes must be authorized. The
  binding's action, surface and ordered integrity requirements must match
  that writer's contract. The event carries evidence that the server verified
  (CLIENT-66) for a reviewed binding of that handler, in a template of
  the handler's installed plan (CLIENT-70). The
  instance and the owning row in the evidence's record are the ones the
  event runs on (CLIENT-80).
  The commit consumes the evidence (CLIENT-69, LABEL-77), so one gesture
  admits the writes of one event. An event that the handler sends
  (CORE-102) is given the evidence for the handler and the destination
  it names and for nothing else (LABEL-76), so it admits no write of
  another handler. Under `WritePolicyAnyOf` one policy admits a write
  whole: the gesture one policy names never admits the handler of
  another.
- **LABEL-49.** A requirement that depends only on the plan and on the class
  of principal is evaluated when the input is bound. A view can then disable
  an action that would always be refused. A requirement that depends on a
  row's own label is evaluated at commit.
- **LABEL-50.** A refusal of a write tells the author which of the three
  places stated the requirement it did not meet, unless naming it would
  reveal a label the author may not read, in which case the refusal is the
  uniform one.

### Grants and revocation

- **LABEL-51.** Grants, revocations, the access-control list, consumed
  claims, and attempt and egress records form a monotone plane. No mechanism
  reverts it. A copy outside the space's file keeps it through a restore
  from a backup
  ([SERVER-48](11-server-host.md#configuration-deployment-and-backup)).
- **LABEL-52.** A grant is evaluated at each use against current state. A
  revocation takes effect on the next check in the same space, and on a
  mirror as [Across spaces and servers](12-across-spaces-and-servers.md)
  bounds it.
- **LABEL-53.** A declared label may only tighten, and "tighter" is judged
  on confidentiality and on integrity. The one exception is a runtime
  update, which may loosen the label that a build of the compiler gives
  unchanged source
  ([LIFE-90](13-lifecycle-and-migration.md#saving-a-pattern)). It is
  ruled and not built. Raising a required integrity floor is
  never a change to metadata alone: existing rows are verified by a
  migration or checked at each read.
- **LABEL-86.** Every operation that changes declared policy or restores
  state passes the check of LABEL-53 against the current state of the main
  line and is admitted for an authenticated principal. This covers a
  merge, an undo, a recovery, a migration, and a plan upgrade. A runtime
  update may loosen a declared label and acts for no principal, as far as
  LIFE-90 says. A recovered value keeps its recorded evidence (CFC §8.12.10). The check on
  stored labels still applies when an update replaces writers under
  LABEL-103.

### Timing

Pattern code observes converged values and nothing else. It has no clock,
its cost is fuel, and fuel is a function of its inputs. A handler reads the
time of its event coarsened to one second, fixed when the event is admitted.
Scheduling does not depend on labels, and each scope partition has its own
sequence numbers.

- **LABEL-87.** A handler's time is the time its event was admitted,
  coarsened to one second. A view reads time only as a declared bucket of
  at least one minute (LANG-47). No pattern code reads a finer clock, and no
  handler argument carries one.
- **LABEL-54.** A viewer cleared to see a row delta receives it on the next
  frame tick (16 ms), with one exception for UI updates from a gesture
  (D13). A release sent at the first tick after its wave completes reveals
  at most log2(1 + _W_/_t_) bits, where _W_ is the wave's budget in real time
  and _t_ is the tick.

  The server can release a gesture's committed changes to all eligible UI
  sessions as soon as they are ready. It checks the origin once before
  distributing the updates. The batch must have one committed event from
  an active signed submission to a mounted instance and plan on the main
  line. This includes a signed refresh that carries a local gesture's session
  values to a server-evaluated view. Each viewer receives only its own
  checked projection. Only the submitting session receives the outcome.
  Durability, delivery checks and queue order still apply.

  Service subscribers, delegated sessions, exports, branch operations,
  live edit seals and paired submissions keep the tick. A separate batch
  without its own qualifying UI submission also keeps the tick, even when
  the server processes it alongside a gesture.

  The runtime trusts the UI shells with the timing of these updates. A
  signature identifies the submitting session but cannot certify human
  input. The timing bound above does not apply to immediate UI delivery.
  Pattern code has no access to the delivery clock.
- **LABEL-55.** The runtime adds no fixed delay to a request to a sink.
  What timing may reveal remains open in CFC §14.3.
- **LABEL-56.** A rule fired by a commit is an internal event and is not
  shaped, so a rule in one space follows a commit in another without waiting
  for a tick.
- **LABEL-57.** An event made by a person's own gesture is delivered as it
  arrives, however many arrive at one pattern together (D13). A person's
  gestures have limited precision, so they make a poor reference clock, and
  the risk that remains is accepted.
- **LABEL-58.** Input that a machine paces stays capped: key autorepeat, a
  stream of pointer positions, events from a guest frame, and
  publications of presence
  ([SERVER-59](11-server-host.md#presence)).
- **LABEL-59.** The server bounds how many events one principal sends to one
  pattern per second, at a rate a person can reach, and holds what exceeds
  the bound. A server cannot tell a gesture from an event a modified client
  sends on a schedule, and this bound is what limits such a client.
- **LABEL-60.** Several principals acting together can interleave their
  events into a faster stream than one of them could send. This is part of
  the accepted risk.

D13 limits input shaping to the input in LABEL-58 that wakes pattern code.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A function returns early inside a branch on a value its caller may not read, and the returned value is public | LABEL-29, LABEL-30 | T-LABEL-1 | C-064, B-028, B-041 |
| A value assigned in only one arm of such a branch keeps its old label when the other arm runs, so the label itself depends on the secret | LABEL-29, LABEL-30, LABEL-31 | T-LABEL-1 | C-065, C-068 |
| A write, a deletion, or an outbox entry made after the branch ends is stored as public | LABEL-30, LABEL-71 | T-LABEL-1 | C-067, C-075 |
| A failed assertion, a missing row, a division by zero, or exhausted fuel reaches the caller as a distinct fault code with no label | LABEL-32, LABEL-33 | T-LABEL-1 | C-066, C-069, A-053 |
| Fuel used, timings, and counts of rows read are returned to callers and viewers, and differ with data they may not read | LABEL-32, LABEL-34 | T-LABEL-1 | C-070 |
| A test for a missing row returns a public answer, while the same test for a present row is labeled | LABEL-38, LABEL-80 | T-LABEL-1, T-LABEL-12 | C-071, C-096 |
| The verifier checks no label, a host declares it the trusted component for flow precision, and the compiler chooses the ceilings of writes | LABEL-19, LABEL-20, LABEL-69, LABEL-75 | T-LABEL-8, T-LABEL-27 | C-072, C-074, C-061, B-054 |
| No test compares what a less-cleared observer sees in two states that differ only in hidden data, so two implementations that share a leak agree | LABEL-35 | T-LABEL-1 | C-073, C-055 |
| A missing lattice entry is decided by the numeric order of two identifiers | LABEL-6, LABEL-19 | T-LABEL-8 | B-040, C-060 |
| The integrity a run computed is discarded, and every written field is stamped with the caller's integrity | LABEL-46, LABEL-71 | T-LABEL-7, T-LABEL-14 | C-076 |
| One read path skips the clearance check, and another computes a read's label from fewer components, so a tightened declared label does not reach stored rows | LABEL-72 | T-LABEL-24 | C-077, C-078 |
| One write path skips authorization and the commit check | LABEL-73 | T-LABEL-24 | C-097 |
| The acting principal, its clearance, and its integrity are parameters of the request | LABEL-24, LABEL-75 | T-LABEL-10, T-LABEL-27 | C-079, C-167, B-093 |
| The server builds the gesture evidence that it then verifies, with defaults that pass | LABEL-25 | T-LABEL-27 | B-110, C-164, C-165 |
| Code that decides flows sits outside the governed set of the correspondence gate, cites a section that does not exist, and is described as conforming to kernel functions that do not exist | LABEL-16, LABEL-17, LABEL-67, LABEL-68 | T-LABEL-26 | C-080, C-081, C-082, B-150 |
| A join of labels has no canonical form, so equal classes get different identifiers, or a form that distributes every exchange rule grows with each rule combined | LABEL-62 | T-LABEL-8 | C-083 |
| A memo of a boundary decision omits the viewer, the trust configuration, or a position that advances on revocation, so a revoked grant stays admitted | LABEL-5, LABEL-63 | T-LABEL-9 | C-084, B-073, B-065, A-007 |
| Label identifiers in stored rows are indexes of one process's table. After a reopen their meaning is a placeholder, and an authorized reader is refused. | LABEL-2, LABEL-3 | T-LABEL-3 | C-085, B-071 |
| A row's label is the join of all its fields' labels, so a public field of a mixed row is refused | LABEL-3, LABEL-36, LABEL-37 | T-LABEL-12 | B-052 |
| Membership, absence, order, and count are not labeled apart from values | LABEL-36, LABEL-70 | T-LABEL-12 | B-053 |
| An authored clause that names two principals requires both, and an expiry cannot be declared | LABEL-9, LABEL-10 | T-LABEL-4 | B-055, B-162 |
| Authorship, the represented principal, and the authorized writer become one flag, and policy wrappers are treated as transparent | LABEL-11, LABEL-13 | T-LABEL-5 | B-056, B-031 |
| An integrity requirement is a bare string, so its parameters never reach enforcement | LABEL-9, LABEL-12 | T-LABEL-5 | B-057 |
| A policy value given through a constant the compiler cannot resolve is dropped with no diagnostic | LABEL-13, LABEL-14 | T-LABEL-6 | B-029 |
| An atom's class departs from the specification's registry: a hereditary summary is treated as bound to its value, or an atom bound to admitted bytes is treated as provenance | LABEL-15 | T-LABEL-7 | B-058, B-059 |
| The existing suites pass while authored policy loses distinctions on the way to enforcement | LABEL-9 to LABEL-13, LABEL-18 | T-LABEL-18 | B-070 |
| A boundary check cannot be given a purpose or the identifier of a consumed intent | LABEL-26 | T-LABEL-11 | B-060 |
| A discharge matches by reference and ignores the digest, or is applied to a value it does not name | LABEL-27, LABEL-76 | T-LABEL-11 | B-061, B-062 |
| A floor check accepts evidence bound to a value when it has no context to validate the binding | LABEL-28, LABEL-74 | T-LABEL-22 | B-063 |
| A label remains readable past its deadline until a timer fires | LABEL-4, LABEL-64 | T-LABEL-17 | B-064, A-138 |
| An interned record can be changed by a caller, or is interned again with a conflicting class | LABEL-61 | T-LABEL-8 | B-066, B-067 |
| A caller-supplied list bypasses the check that a declared label only tightens | LABEL-53, LABEL-75 | T-LABEL-19, T-LABEL-27 | B-068 |
| A grant lookup with no resource matches every grant, a check with no time skips expiry, a missing member set accepts every issuer, and a missing baseline defaults to public | LABEL-74 | T-LABEL-22 | B-069, C-095, C-100, B-140 |
| A grant that can be used once is consumed before the decision succeeds, or is never consumed | LABEL-77 | T-LABEL-23 | B-072, C-100 |
| A lower-class caller can detect a consumed claim at a higher class, or consume it first | LABEL-78 | T-LABEL-23 | C-101 |
| A public counter or sequence advances on confidential writes | LABEL-81 | T-LABEL-25 | B-074, C-098 |
| Authority is not checked again when a remembered reference is used | LABEL-52, and DATA-11 and DATA-12 in [Data model](05-data-model.md) | T-DATA-4, T-DATA-5 | B-075 |
| A read that skips withheld rows returns the number of withheld rows, in an audit record or in counters | LABEL-41 | T-LABEL-13 | C-086 |
| A request loosens a row mode that an operator declared | LABEL-40 | T-LABEL-13 | C-087 |
| Only some operators carry a row mode, and a compile-time check reads the skip policy of the wrong relation of a join | LABEL-83 | T-LABEL-13 | C-088, A-003 |
| What a strict read reveals about a hidden contributor is not stated, and its result for a hidden row outside a window changes with the size of the data | LABEL-39, LABEL-44, LABEL-85, and a ruling on windows | T-LABEL-13 | C-089, C-090 |
| The audit log of skips is held in memory and is readable by any holder of the engine object | LABEL-84 | T-LABEL-13 | C-092 |
| A filter supplied with a request runs before the label check and narrows which hidden row caused a refusal | LABEL-85 | T-LABEL-13 | C-093 |
| A read names another user's private partition | LABEL-75 | T-LABEL-27 | C-094 |
| A merge, an undo, a recovery, or a change of schema widens or reverts declared policy, with no authorization | LABEL-51, LABEL-53, LABEL-86 | T-LABEL-19 | C-099, A-047, A-054 |
| What is called a signature is a keyed hash that the verifier can produce, or a string nobody checks | LABEL-79 | T-LABEL-27 | C-102 |
| Grants, revocations, consumed claims, and retired fields are held in process memory | LABEL-66 | T-LABEL-20 | C-103 |
| What each viewer may send is interned with data classes, so classes multiply with the set of viewers | LABEL-8 | T-LABEL-21 | A-019, A-145 |
| The ceiling that decides where a row is stored is copied onto the row as its declared label | LABEL-65 | T-LABEL-12 | A-008 |
| Identifiers from one space's dictionary are compared with, or looked up in, another's | LABEL-7 | T-LABEL-8 | C-154, B-104, A-017 |
| A label that packs expiry and per-row provenance into one identifier makes the dictionary grow with the rows | LABEL-1, LABEL-4 | T-LABEL-15 | A-041 |
| An outbox entry is sent without checking what its sender may send to the recipient | LABEL-8, and the outbox rules of [Effects and agents](10-effects-and-agents.md) | T-LABEL-21 | C-104 |
| Nothing shapes or batches delivery, handlers read a millisecond clock, and a document claims timing bounds that no code implements | LABEL-54 to LABEL-60, LABEL-68, LABEL-87 | T-LABEL-16 | C-105, A-427 to A-430 |
| A refusal says only that a write was refused, so its author cannot find the read that caused it, or it names the cause to a caller who may not read it | LABEL-88, LABEL-33 | T-LABEL-28 | B-172 |
| An integrity floor is checked once for a write site, and a row whose values came from an unverified source passes with the rest | LABEL-22 | T-LABEL-9 | D-019 |
| A bookmark, a draft, or a per-row flag on a confidential row is refused, or is kept readable after its owner loses access to the row | DATA-67 | T-DATA-21 | D-018 |
| A space's member list is expanded into per-principal atoms in row labels, so label size grows with members and a membership change re-interns labels across the relation | LABEL-110 | T-LABEL-43 | |
| Text that an agent wrote is stored as the person's own writing | LABEL-112 | T-LABEL-45 | |
| A public count changes only if a called verb does not fail, and a private value decides whether it fails | LABEL-132 | T-LABEL-47 | |
| An unsealed micro-frame's keyed hash is accepted for a reviewed write, a grant, an outbox request, or a cross-space export before an ML-DSA-65 batch signature seals it | LABEL-79, LABEL-111 | T-LABEL-43 | |

## Tests

- **T-LABEL-1. Paired worlds.** Generated handlers and views run on pairs of
  states that differ only in data a viewer may not read. The viewer's
  results, refusals, fault codes, fuel, counts, and audit records are
  identical, in the reference interpreter and in the executor. The first
  cases are a handler that returns early on a comparison with a field the
  caller may not read, one that assigns in only one arm of such a branch,
  one that asserts on it, and one whose fuel depends on it. Further cases:
  a loop whose exit depends on the field, a write made after the branch
  ends, a test for the presence of a row the caller may not know of, and a
  fault raised after reading the field.
- **T-LABEL-2. Kernel vectors.** The kernel passes the shared vectors, and
  the Cell implementation passes the same vectors.
- **T-LABEL-3. Reopen.** A reader authorized for a label that is a join of
  two classes reads a row, the database is closed and reopened, and the same
  reader reads the same row. The dictionary holds no placeholder entry.
- **T-LABEL-4. Alternatives and expiry.** With "either of two tasters, until
  Friday": each taster reads alone before the expiry, neither reads after
  it, and both results hold after a reopen.
- **T-LABEL-5. Three writers.** A profile written by one principal that
  represents another: authorship, the represented principal, and the
  authorized writer are checked separately, and changing one changes only
  the decisions that depend on it.
- **T-LABEL-6. Unresolved policy.** A pattern whose integrity floor or
  trusted-surface declaration is given through a constant the compiler
  cannot resolve fails to compile. A pattern that uses a policy type under a
  different local name compiles to the same policy.
- **T-LABEL-7. Atom classes.** For each class in the atom registry, an atom
  of that class on an input is present or absent on a derived output as the
  registry says.
  A text that a person wrote is passed on by position, through `map`,
  `filter`, `find`, and `reduce`, through `concat`, `with`, `toSpliced`, and
  `toSorted`, through `?:`, `&&`, `??`, and `switch`,
  through a loop, and through a helper. It keeps its author each time, and
  so does a text that a condition on another person's row selects
  (LABEL-116). A text that an instance reads from another one keeps it too.
  The same text with a character added has no author, and neither has a
  constant that a condition selects.
- **T-LABEL-8. Lattice.** A plan that relies on a pair the kernel cannot
  derive is refused at installation. Renumbering identifiers changes no
  decision.
- **T-LABEL-9. Revocation.** A grant is used, revoked, and used again. The
  second use is refused in a handler, a view, a rule, and a memoized check.
- **T-LABEL-10. Principal.** A request whose body names another principal is
  executed as the session's principal or refused. It is never executed as
  the named one.
- **T-LABEL-11. Discharge.** An approval of a document is accepted for the
  approved content and refused after the content changes.
- **T-LABEL-12. Projection.** A viewer who may read one field of a row and
  not another reads a list of the first. The same list filtered or ordered
  by the second is refused or withheld. A lookup by identifier of a row
  whose existence the viewer may not know returns what a lookup of a missing
  identifier returns.
- **T-LABEL-13. Row-set reads.** A strict read with a withheld contributor
  is refused, with the same refusal whether or not the viewer may know that
  the contributor exists. A `skip` read where the schema permits it returns the
  contributors and writes an audit record the viewer cannot read. A request
  that asks for `skip` where the schema forbids it is refused, and the
  refusal reaches a consumer in another space as a refusal. A plan whose
  call site, input, or binding asks for `skip` over such a relation is
  rejected by the verifier. Over a relation that permits `skip` for
  listings only, a `skip` count is refused and a strict count is not.
- **T-LABEL-14. Writes.** A reference passed for reading, written by a
  recipient that declares the write: admitted when the write's integrity
  meets the field's requirement; refused when the supplier is untrusted;
  refused at binding when the recipient's input states a requirement the
  supplier does not meet; refused when the passer stated a requirement on
  the reference.
- **T-LABEL-15. Commit cost.** A commit with 800 reads and 200 writes over
  ten distinct labels performs a number of kernel lookups that depends on
  the ten and not on the thousand.
- **T-LABEL-16. Gestures and machines.** One hundred gesture events from ten
  principals reach one pattern without a delay. One principal sending on a
  fixed schedule faster than a person can is held to the bound. Autorepeat
  and pointer streams are capped. A handler's time has a resolution of one
  second. Two UI sessions of different people can receive the gesture's
  updates before the next tick. A caller invoking an export and a service
  subscriber wait for the tick to receive row deltas.
- **T-LABEL-17. Expiry.** A label is live at its expiry and refused at the
  first check after it, with no timer running. A row that expires leaves
  the views over it as T-VIEW-20 says.
- **T-LABEL-18. One set of authored examples.** While the Cell runtime is in
  use, the same authored policies run through handlers and derived views on
  both runtimes. The expected decisions come from the specification: who
  reads before and after an expiry, a reopen, a revocation, and an edit to
  an approved document.
- **T-LABEL-19. Attempts to widen.** A merge, an undo, a recovery, a
  migration and a plan upgrade with new source each attempt to loosen a
  declared label, lower an integrity floor or change a skip policy. Each
  attempt is refused. Adding a writer without an admitted pattern update
  is also refused. An admitted update that adds a writer under LABEL-103
  keeps the stored values and labels. The same update fails if it also
  weakens an independent requirement or drops a required gesture. An undo
  by a principal with no authority is refused.
- **T-LABEL-20. Policy state after a reopen.** A grant, a revocation, a
  consumed claim, a retired field, and a declared policy each give the same
  decision after the database is closed and reopened.
- **T-LABEL-21. Many viewers.** With fifty viewers who send to one sink, the
  number of confidentiality classes in the dictionary does not grow with the
  viewers, and the lookups of a commit check stay the same. An outbox entry
  that its person may not read is not sent.
- **T-LABEL-22. Missing inputs.** A grant lookup with no resource, a check
  with no time, a comparison of declared labels with no baseline, a reader
  rule with no member set, and a floor check with no evidence context are
  each refused.
- **T-LABEL-23. Used once.** A grant that can be used once survives a
  refused attempt, admits one use, and refuses a second, after a reopen as
  well. A caller at a lower class sees the same result whether or not a
  claim at a higher class was consumed.
- **T-LABEL-24. Every path.** One row is read by reference, by a scan, in a
  window, in a search, through a binding, on a branch, by a rule, and from
  another space, and each gives the same decision for the same viewer. After
  its declared label is tightened, each gives the tightened decision, and
  the row's stored labels are the same as before. One write is attempted as a handler's
  write, a statement, a rule's write, and a migration, and each passes the
  same admission.
- **T-LABEL-25. Sequences.** In paired worlds that differ only in
  confidential writes, a less-cleared viewer receives the same messages
  with the same bytes, apart from random identifiers and the time. This
  includes the kind of answer after connecting again.
- **T-LABEL-26. The gate.** A kernel function with no correspondence claim,
  a call to the kernel from a crate outside the governed set, and a citation
  of a section the snapshot lacks each fail
  `deno task check-cfc-correspondence`.
- **T-LABEL-27. Request inputs.** A request that carries a clearance, an
  integrity, a partition of another user, a row mode, an exemption, or
  gesture evidence built by the client is refused, or the field is ignored
  and the decision is the session's. Evidence under a keyed hash that the
  verifier itself could have produced is not accepted as a signature.
- **T-LABEL-29. An integrity a reader requires.** Over rows whose field
  carries the integrity a reader requires and rows whose field does not, a
  strict read is refused and a `skip` read returns the first set where the
  schema permits `skip`. A handler can use an input that carries the
  required integrity. Using one that lacks it refuses the event and leaves
  nothing written. An unused input does not refuse the event. A derived
  value over an input that lacks the integrity is unavailable and refused,
  and so are its consumers. The outcome carries the tested field's
  confidentiality in each row's existence, and the paired-worlds test
  holds over it.
- **T-LABEL-30. Release by a gesture.** A pattern reference found in a
  confidential conversation is installed in a chat by a person's gesture:
  the stored reference and an instance made from it carry the chat's
  label. The same write with no gesture evidence, with evidence that names
  another reference, and with evidence that names another chat each leave
  the conversation's label on the reference. A value bound into the
  reference keeps its label in every case.
- **T-LABEL-28. The site of a refusal.** In two states that differ only in
  a confidential row, a handler's write is refused in one and not reached
  in the other. A viewer who may not read the row receives the same uniform
  refusal or the same absence in both, with no site. A viewer who may read
  it receives the site, and the debug section maps it to the lookup and the
  write. The record contains no value of any row.
- **T-LABEL-31. Reading source.** A reader with a visible instance fetches
  its source, lock, guest files and debug section before, during and after a
  subscription. An owner also reads an unused pattern. A stranger, a removed
  member, a reader's agent and a session with a read bound get the uniform
  refusal. The refusal for a plan the space holds and the refusal for a hash
  the space does not hold are equal in bytes, in counts and in fuel.
- **T-LABEL-32. A gesture after a change of source.** The signed gesture
  names the installed plan by hash (CLIENT-70). After an edit changes that
  hash and the server restarts, a press for the earlier plan fails. A fresh
  press on the same control in the new plan works.
- **T-LABEL-34. An event no session sent.** A rule's firing and an
  upgrade under a follow each run as the principal their record names.
  With the record's principal changed in a copy of the store, the event's
  acting principal changes with it, and no field of any message a client
  can send changes it. After the rule's principal loses access, the
  firing is not admitted. After the follow's issuer loses the `owner`
  role, the upgrade is admitted with that issuer as its acting principal,
  and after the follow is withdrawn it is not. An event of either kind
  that is given evidence of a gesture is refused.
- **T-LABEL-38. A write under a reviewed action.** A room declares its
  notes `TrustedActionWrite<Note[], typeof addNote, "AddNote", "TastingRoom">`.
  A control declares `AddNote` on `TastingRoom`, binds `addNote` and
  discloses the title. Changing only the declared action, surface or
  integrity fails verification. A gesture on the matching control
  commits one note. The same event is refused at commit and writes
  nothing when it carries no evidence, evidence for a binding of another
  handler, evidence whose record names another instance, or evidence
  already used. It is also refused from a session with an `acts-for`
  link, from a rule, from a tool that calls `addNote` as an exported
  verb, and when a handler of the same module sends it. A second handler
  that pushes onto `notes` does not compile, and a plan edited to make
  that write is rejected by the verifier and refused at commit. With
  `WritePolicyAnyOf` over `addNote` and `removeNote`, evidence for one
  does not admit the other's write. An upgrade that drops the policy is refused
  under LABEL-86.
- **T-LABEL-39. A principal read from a label.** In two worlds that
  differ only in whom a confidential profile represents, a viewer who may
  not read the profile observes nothing different from a view and from a
  handler that call `principalOf` on it. A handler that writes the result
  into a field every reader of the space may read is refused, at compile
  time where the profile's declared label decides it and at commit where
  a row's label does. A label record redacted for the reader gives
  `undefined`, in equal bytes with a profile that represents no one.
- **T-LABEL-40. The label of an uploaded file.** A file stored in a
  field that two tasters may read is fetched by each and refused to a
  third member, in equal bytes with a fetch for a missing row. The
  stored reference carries the `ExternalIngest` atom with the hash, and
  a reference that a handler copies to a second field keeps it. In two
  worlds that differ only in whether another principal stored the same
  bytes in a field the viewer may not read, the viewer's upload, event,
  and fetch observe nothing different. A migration tightens the field's
  label, and a fetch by a principal the new label excludes is refused.
- **T-LABEL-41. Presence and labels.** A presence field is readable by two
  tasters. A third member who holds a subscription to the same view is sent no
  entry and no message when a taster joins or leaves the room, in equal bytes
  with a room that stays empty. A handler that copies a field confidential to
  its viewer into a presence field that the space may read is refused in the
  browser. A modified client that publishes that value with its label is
  refused by the server, and nothing is relayed. A session whose read of the
  field is revoked is told so in the frame of that batch, its entry is removed
  for the others, and its later publications are dropped. A `reader` is sent
  the entries of a field with no declared policy, and its own publication is
  not relayed. A field that requires an entry to be a taster's relays no entry
  of another writer. A principal whose role is `sender` publishes nothing and
  is sent nothing.
- **T-LABEL-42. Links and labels.** Two members read a list of bookmarks, and
  one of them may not read one row. That member's bytes hold neither the URL nor
  a refusal that differs from an absent row's, in two worlds that differ only in
  that row. The other member, whom the row's limit names, is sent the URL. A URL
  that a person typed and a handler stored unchanged or trimmed is sent, also
  after a check, in a loop, through a helper or as one arm of a choice, and from
  a field that is optional, that names its author or that only some people read,
  as is a constant of the plan, and a `tel` and a `mailto` location. A constant
  that a view draws for each row of a list that only the viewer may read is not
  sent. A typed URL that is stored with spaces around it is sent without them.
  An agent whose reads are limited gets the rest of a view whose typed URL is
  outside of its limit. A URL that a caller supplied by the handler's export is
  not sent, and one from a control bound to the same handler is. A choice by a
  value that only somebody else may read withholds the typed URL that it chose.
  A URL that a handler composed or cut out of a typed text, or that came from a
  connector's response or a model's result, is not sent, also in a space that
  everyone may read. A trimmed text keeps the names of its writers, the limits
  of the text and those of what chose it, and loses a receipt with a digest. A
  person whom one limit on a typed URL does not name is not sent it. An inside
  link whose reference was taken from a list the viewer may not read is refused
  though its target is public. A view can choose between URLs that a person
  typed. No request leaves the client for any of these before an activation.
- **T-LABEL-33. Wishes.** A home offers, under the name a plan wishes
  for, a profile that represents another principal. The wisher's input,
  which requires a profile that represents the acting principal, is
  withheld, and a handler that reads it does not run. A handler whose
  event names another principal reads the home of the session's
  principal and no other. Paired worlds that differ only in a second
  person's home give the first person identical observations. A write
  into a shared row of a reference read from a home export that declares
  a confidentiality is refused, and the same write from an export that
  declares none commits. The write from the confidential export also
  commits where the handler's act is a release of that value under the
  declared policies, and a gesture on a reviewed surface that names the
  reference, with no such release, leaves it refused.
- **T-LABEL-35. Describing an instance.** Resolve the label identifier
  returned for a root and a confidential child to each one's existence
  label. A viewer who may read only the root gets `NotFound` for the
  child, with no entry for it.
- **T-LABEL-36. Prompt bindings.** Accept each role at its own slot. Refuse
  a different role, missing capture, substituted metadata or label, weaker
  destination and unmet integrity floor. Canonicalize duplicate influences
  and drop even identical influences on a join.
- **T-LABEL-37. Ingest origins.** Check channel, URL, pinned fetch and tool
  receipts against the admitted bytes and audience. Refuse malformed
  origins and unauthenticated claims. A URL receipt cannot satisfy a pin.
- **T-LABEL-43. Point space membership and speculative micro-frame bounds.**
  A space with 10,000 members stores rows labeled with the space. The
  serialized size of the stored label class is equal at 2 members and at
  10,000 members, and revoking one reader invalidates that reader's access
  in a local view and across a two-hop cross-space derived view without
  adding or rewriting any row label identifier. With no row write, an
  initial role miss fails closed, upgrades reactively on grant, withholds
  on grant expiry, and restores on regrant, and a disjunctive label with
  two space alternatives (`Space(C_1) ∨ Space(C_2)`) remains readable when
  one space revokes and the other remains valid. An unsealed micro-frame
  sent to a `TrustedActionWrite` handler, a pattern-reference release under
  LABEL-94, a `~space` membership verb, a handler that enqueues an outbox
  entry, or a handler whose flow fails a confidentiality or integrity check
  is refused before entering the live root.
- **T-LABEL-44. One row and another.** A list has public tasks and one
  private task. Mapped or filtered, it gives a private row for the private
  task and public rows for the others. For each spelling that lets one row
  learn about another (the index and array arguments of a callback, a
  variable outside it, a sort, a window, `distinct`, `find`, a nested query,
  a reference to another row, and a filter on the private field), states that
  differ only in the private task give a reader of the public rows the same
  rows. The evaluator and the reference interpreter give the same labels. A
  copied field keeps its own author and gains no other row's. A fault in one
  row's function refuses the list, except in a view, where it leaves the
  other rows and their labels as they were. A fault in a view's filter
  refuses the list under a label that covers the rows before it. An event
  that `once` sends for a row has the label of the whole list.
- **T-LABEL-45. What a delegate writes.** A person's session and a session
  that acts for them each write the same words to a field that declares
  `authored-by` and a field that declares `authored-for`, and each uploads a
  file. The delegate's writes to the two declaring fields and the file hold
  `AuthoredFor`, which meets a requirement for `authored-for` and none for
  `authored-by`. Each can replace what the other wrote.

- **T-LABEL-46. Who has a value in a private place.** A list and a field
  declare the acting principal as their reader, and the values that people
  store have no label of their own. One person, their agent and a second
  person each add a row and write the field. Each person and their agent
  read their own rows, and the field while they wrote it last. A person whom
  the declaration also names by a role reads all of it. The same holds after
  a restart, for a value given at the installation, and for one that a
  handler gives to a new instance. A shared field that the same event writes
  stays readable to everyone. A private fact cannot decide that another
  person's value is replaced. The evaluator and the reference interpreter
  store the same labels.
- **T-LABEL-47. What a failed call shows.** A page changes a public count and
  calls a verb that fails if a private number is large. The event is refused for
  a small and for a large number, whether the call comes before or after the
  write, and if the called verb fails through a call of its own. The same holds
  if another called verb makes the change, for a request to a service that
  others can read, for a new instance, and for a called verb in another space.
  If the event also calls a board in another space, directly or through a called
  verb, the board refuses a public write for a small number and gets no call for
  a large one. If not everybody can read the page's space, the board also refuses
  the write if the verb beside the call reads stored data of that space, and
  accepts it if that verb reads nothing. The event commits for a small number if
  only the readers of the number may read the count or if the service keeps the
  request to itself. If everybody may read the number, the call changes no
  answer.
  A rule whose event only calls the verb shows its answer or its error to the
  readers of the number, and nobody else can tell one from the other. The
  receipt of a press names the readers of the number, whether the press
  committed or failed. A change of the members of the space is refused as a
  public write is. A write to a field of the tab or of the person commits if the
  field's type limits its readers to the person, and is refused otherwise, as it
  is if one handler does all of it. A value keeps the evidence that its field
  requires if the event runs twice, and an uploaded file is stored once.

## Interfaces to other modules

- [Pattern language](02-pattern-language.md) gives authors the types that
  declare policy.
- [Compiler and plan](03-compiler-and-plan.md) emits the portable policy
  representation and the label derivations.
- [Core execution](04-core-execution.md) defines the reference rule for
  labels inside a function and hosts the kernel.
- [Store and commit](06-store-and-commit.md) stores label identifiers in row
  headers and the dictionary and policies in tables.
- [Queries, views, and rules](07-queries-views-and-rules.md) shares operator
  work per label class.
- [Client and rendering](09-client-and-rendering.md) specifies trusted
  actions and where gesture evidence comes from.
- [Effects and agents](10-effects-and-agents.md) checks what a person may
  send to a sink.
- [Releases and following](25-releases-and-following.md) signs release
  statements and submits the upgrade that LABEL-99 gives its acting principal.

## Rulings needed
Under
[the correspondence procedure](../../development/cfc-spec-correspondence.md)
most of this design is host arrangement or conforming implementation. The
items below are, or may be, semantic gaps. Each is in one of three states.

A site that implements a parked or open requirement carries a comment such
as `RULING-PENDING(LABEL-80)`. The inventory in `tasks/check-ruling-markers.ts`
names the requirements with implementations, those without one and those
the owner has decided. The check reports unknown or decided markers and
any implemented proposal that has lost its last marker.

Where the proposal is in doubt, a marked site does what the ruled requirements
already decide. It refuses nothing that they admit, and admits nothing that they
refuse. Refusing more is not the safe choice
([Runtime layers](../../development/runtime-layers.md#reasons-for-a-restriction-that-do-not-hold)).
When the owner decides a requirement, move it to the ruled inventory and
remove its markers. A ruling that changes what CFC decides goes through the
correspondence procedure, including its proof.

### Settings for proposed relaxations

| Setting | Requirement | With it off |
| --- | --- | --- |
| `release_by_gesture` | LABEL-94 | A pattern reference installed from a labeled place keeps the label of where it was found, whatever gesture installed it (DATA-76). |

### Ruled by the owner

The owner has ruled on these, and a milestone may build on each as it is
stated here. Each is still filed with the CFC specification under the
correspondence procedure, which is where its text and its proof belong.

| Item | Ruling |
| --- | --- |
| The plan verifier as the trusted component for flow precision | The verifier in the core is the trusted component of §8.9.1 where a label narrower than the conservative join is derived from labels the plan fixes (LABEL-19, LABEL-20). The compiler is not trusted (D16). |
| A write into a user-scope or session-scope field of a value read from a confidential space-scope row | A scope is storage and addressing and adds no label. The value keeps its own label in any scope (DATA-67). |
| A requirement stated on a reference, and the supplier's integrity counted in a write through it | A reference designates and carries no rights. A write through one is decided at commit by integrity against the requirements of the field, the reference, and the recipient's input, and the integrity of whoever supplied the reference always counts (D6, LABEL-45 to LABEL-50). |
| A rule's event carrying its trigger's label | It carries the label of the change that triggered it, across spaces too (LABEL-82). |
| A cross-space subscription as a flow to the source | It is checked as a flow to the source when the binding or the subscription is made. |
| Delivering a person's gestures without a per-pattern cap, and rule wakes that are not shaped | A person's gestures have no cap per pattern and a bound per principal. Input a machine paces stays capped (D13). |
| Release to cleared viewers | UI viewers can receive committed gesture updates immediately. Other deltas wait for the frame tick (LABEL-54). |
| A request issued by a derived value | Permitted where the sink's binding allows requests that demand triggers. A response is keyed by the instance, the call site, the digest, the label class of the request, and the freshness bucket, within the budget of EFFECT-29 and charged to the payer of EFFECT-53 (D14). |
| Verifying a trusted action by recomputing its disclosure set | The gesture signs `snapshot_digest` over the action's canonical labeled render slice at `rendered_positions` and `discloses_digest`, and at commit (requiring that the delivery of `render_seq` is the latest one of its subscription or was replaced at most `render_validity_ms` ago, as the owner ruled on 25 December 2026 ([specs#177](https://github.com/commonfabric/specs/pull/177)), and persisting the verified slice in `batch_log`) the core reconstructs that labeled slice from `(template_hash, action_node, instance, owning_row)` in the memory image in place of storing a full-page VDOM snapshot (§3.8.1, §6.3.1); ruled by the owner and pending filing with `commonfabric/specs` under the correspondence procedure (CLIENT-65, CLIENT-68, CLIENT-72). |
| Gesture evidence signed by the session's signing key | Accepted as evidence at the assurance of the client shell and the session's key. It is recorded as that, and the server never mints it. |
| A label check performed by the kernel in the browser | Accepted for a value derived from session-scope rows, from redacted label entries. |
| Guest frames as opaque functions | A guest frame's output carries the join of everything delivered to it. |
| Ending a branch's contribution to the branch label | There is no narrowing for now: the branch label only grows (D12, LABEL-31). |
| Membership and order labels kept apart from value labels in a projection | Kept apart. What decided membership, joins, and order goes to the existence component (LABEL-36 to LABEL-38). |
| Fields of a joined annotation keeping separate labels | They keep separate labels. |
| Statements, acceptance rules, and private statements kept in the issuer's partition | A statement whose existence is confidential is stored in its issuer's partition (LABEL-44). |
| A write that accompanies the creation of a row whose existence is confidential | Every write of the event that creates such a row carries the row's existence label. |
| The canonical form of a joined label | The specification's canonical form, with the kinds of atom the kernel's table lists, exchange units first, kept as they are and not distributed (LABEL-62). |
| `skip` on an aggregate | A schema permits `skip` for listings and for aggregates apart, and a `skip` aggregate is typed as possibly partial (LABEL-91). |
| A member's fields read one member at a time | A collection of instances is a row-set read of its occurrences and one dereference per member, so one member the viewer may not read is shown as unavailable and does not refuse the list (DATA-70). |
| Who may permit `skip` in a row-set read | Only the schema of the relation that owns the rows. A reader can be stricter and never looser (LABEL-40). |
| A gesture after an upgrade | A gesture names a plan by hash. A source edit that changes the hash needs a fresh gesture (CLIENT-70). |
| Authority and labels after a runtime update | A plan that a trusted server compiled again from the same bundle, with a later version of the compiler, keeps the write authority and the endorsements of the plan it replaces, with no act of a principal, and the record says that the server did it. The update may loosen everything the compiler derived from the source, and a looser label applies to rows already stored. A statement under LIFE-91 covers everything that a comparison of the two plans shows (LIFE-90, LIFE-91, LABEL-126). The specification states it in §8.15.12.1 and in route 4 of §8.12.7 ([specs#162](https://github.com/commonfabric/specs/pull/162)). |
| The report of a blind run | It holds published kinds with coarse counts over the whole deployment, and whoever runs the server turns it on (LIFE-93). The specification states it in §9.6.1 ([specs#163](https://github.com/commonfabric/specs/pull/163)). |
| Who may read a plan's source | A member who can see an instance, or an owner even for an unused pattern, subject to the session limits in LABEL-96 (LIFE-72). |
| What a value read through a wish carries | The label of the export and of the root's field behind it. The root instance is the supplier of the reference, and a wish adds no integrity and no confidentiality (LABEL-98). A thing a home offers, such as a profile, is data in a space of its own, and each reader of a reference to it is given what that reader may read, which may be nothing (DATA-95). |
| Writing a reference taken from a person's home into shared state | No wish and no gesture releases the reference's label. The write is checked as any flow, and commits against a declared confidentiality only where the act that writes it is itself a release under the declared policies, as sending a message releases its author's profile to the conversation (LABEL-98). |
| Data written with no label | It is governed by its space. A principal's role in the space decides who reads it and who writes it, and a policy the pattern declares applies to it as to any event's argument (D38, LABEL-106). |
| Who may save a pattern to a space or upgrade a plan it holds | The space's owner saves. An upgrade is also allowed where a successor version is available: an owner lets a pattern's publisher provide later versions, and the upgrade acts with that owner's authority and no key of theirs (LIFE-59, LIFE-60). [Releases and following](25-releases-and-following.md) specifies the mechanism. The next four rows are ruled, and its other rules are open rows below. |
| The acting principal of an upgrade under a follow | The owner who recorded the follow, with the publisher and the release in the event's record (LABEL-99, [FOLLOW-27](25-releases-and-following.md#which-principal-an-upgrade-under-a-follow-acts-as)). §4.9.1 requires one authenticated acting principal, and the principal here is authenticated by a record of an earlier gesture and not by a session, which is what is filed. |
| A follow whose issuer is no longer an owner | It goes on, and its issuer stays the acting principal of the upgrades it admits. Any owner withdraws or replaces it (FOLLOW-12). |
| What a release under a follow may add | It is installed whole: every sink, verb that admits senders, reference written through, and rule it declares is in force at the cutover, as after an owner's own upgrade. The follow is the owner's consent, and the difference is recorded and shown (FOLLOW-32, FOLLOW-33). A lineage that arrives by a pattern reference follows the publisher its home names where an owner recorded a standing follow (FOLLOW-55). |
| A statement that passes grants to a pattern that replaces another | A deprecation may hold a replacement map (FOLLOW-56). The map of the publisher a space follows takes effect as a release does. It passes verbs in a delegation's scope to the paired identifiers. No instance or row moves (FOLLOW-57, FOLLOW-58). |
| Who records a follow | Any session of an owner, with no evidence of a gesture: an agent's session whose scope holds the verb, and the command line, included (FOLLOW-10). Tying an agent's follow to what the person asked for, by the intent refinement of §6.4, is the direction and is not specified. |
| The installer of a rule that a release adds | The follow stands in the place of whoever installed it at the check of VIEW-67, and the owner who withdraws the follow becomes its installer (FOLLOW-34). |
| A profile that reads with its person's access | A person's key may delegate the person's reads to a profile of the person. A read on the profile's session is admitted where the person may make it within the delegation's scope, what is read keeps the person's label, and nothing is written as the person ([IDENT-24](22-identity-and-delegation.md#representing-a-principal)). It holds with no setting. A scope finer than IDENT-6 states is left open. |
| Who can learn the viewer's role | A pattern reads `myRole()` as its viewer. For `reader` and higher, the result carries the same space label as the member list. A `sender` result or a refusal is confidential to the viewer. A reference contributes its own label and selects the space whose role is read (LANG-125). |
| Who reads the member list | A principal whose role is `reader` or higher reads the list of a space's members, and a pattern reads it as its reader, labeled with the space (SPACE-16, SPACE-21, LANG-125, LANG-129). The record of membership changes stays with owners. The list is to move under a label of its own, which module 21 lists as an open question. |
| The label of a presence entry | An entry, with its principal and the fact that its session is connected, is released to every session that may read the presence field. A published value is relayed under the label that the client's kernel derived, where the server finds that the label flows to the field's (LABEL-106). |
| What a guest frame's label starts from, and who is looking | A frame's label is empty when the frame is made and grows with each thing delivered. The handle of the viewer's own principal adds nothing to it. The frame's label is the label of each argument a guest sends and of each presence value it publishes (LABEL-107). |
| Following a link | Following a link is the person's act. The label kernel decides from the URL's labels and from who entered it whether the person is sent it. No surface of the host reviews it, and nothing is opened with no gesture (LABEL-109). |
| The acting principal of a firing that a person's write caused | An event issued once in the space scope runs as the creator of the instance. One in the user scope runs as its user, and an agent's run as the person whose event began the chain that made it due. Each is checked for access when it runs, and carries no evidence of a gesture and no new authorship (VIEW-90, LABEL-108). [specs#165](https://github.com/commonfabric/specs/pull/165) states the rule. |
| Point space membership in labels, and zero-round-trip signed interactions with speculative burst overlays | Space membership generates the `HasRole` point fact per cached `(principal, space)` pair from published space roles before fixed-point evaluation (LABEL-110, §4.9.3, §18.4.5). Discrete events, installing saves, and reviewed gestures sign the session anchor with no pre-flight server nonce, reconstructing the labeled action render slice and recomputing current-value disclosure digests at commit (CLIENT-65, CLIENT-72, pending `commonfabric/specs` filing for compact template-slice reconstruction), and burst micro-frames reflect only non-reviewed, side-effect-free checked overlays that revert if unsealed by their deadline (LABEL-111, CLIENT-113 to CLIENT-116). |
| Deleting a space | An owner supplies evidence of a gesture even for an empty space ([SPACE-18](21-spaces-and-membership.md#the-space-instance)). §3.6.2 lets an owner delete a space and names no gesture for it. |
| What a delegate writes for a principal | It carries `AuthoredFor { principal, delegate }` and never `AuthoredBy` the principal. Either atom meets a requirement for `authored-for` the principal, and only `AuthoredBy` meets one for `authored-by`. An event that no session sent carries neither, and attests no representation (LABEL-108, LABEL-112, §4.9.6, [specs#160](https://github.com/commonfabric/specs/pull/160)). |
| Which keys name principals and spaces | D30 settles IDENT-1 and IDENT-23. The runtime accepts only ML-DSA-65 identifiers and signatures. |
| The acting principal of a device or profile | A device represents the issuer. A profile acts as itself. Its writes name the profile (IDENT-9, IDENT-11, IDENT-12). |
| The acting principal of an agent’s session | The issuer is the acting principal. The event records the delegate, and the write carries no authorship of the issuer (D33, IDENT-13, IDENT-16, LABEL-112). |
| A deleted space | Resolution returns the same result as for a missing space, including to a former member (ADDR-15, SPACE-23, LABEL-33). |
| The caveats of a picture that the server downloads for a person | The owner ruled on 2026-12-25 that such a picture is marked as from the web, without its address, and that every member sees it. [specs#170](https://github.com/commonfabric/specs/pull/170) states the ruling: both prompt caveats for an origin that is not named, an `ExternalIngest` atom of the channel `picture-address`, and a rule by which a display shows these bytes. LABEL-105 mints the atom. The compiled profile supports source-entry references. A downloaded picture still needs the opaque web-page source and a display check bound to the exact bytes at an image-only sink. Until those are implemented together the picture carries the channel alone. The source-entry text policy cannot stand in for the image check. The picture that an agent asks for has the same label (EFFECT-76). |
| A copy at rest on the viewer's device | The owner ruled on 2026-12-31 that a client may keep what it was sent until the label expires, the client learns that access ended, the person signs out, or the delegation of the device ends ([REPLICA-38 to REPLICA-42](30-client-replica.md#what-may-be-kept)). The server confirms nothing again, and no policy states whether a client may keep a row. [specs#143](https://github.com/commonfabric/specs/pull/143) states the ruling in §8.17.7. |
| A view evaluated by its reader's client | The owner ruled on 2026-12-25 that the server can change to evaluating the view itself when a withheld row arrives, and on 2026-12-31 that a value the server looked up can be an input of the client's evaluation ([REPLICA-10 and REPLICA-60](30-client-replica.md#holds)). [specs#143](https://github.com/commonfabric/specs/pull/143) states both in §8.17.8. |

### Parked

These are not ruled. Each is first needed by the milestone named, which
builds it as proposed.

| Item | Why it needs a ruling | First needed by |
| --- | --- | --- |
| A mirror of another space's rows, held under a lease | A revocation reaches a mirror at acknowledgment or at lease expiry. What a read for display may rely on in that interval, including a leased membership check for a remote space ([XSPACE-65](12-across-spaces-and-servers.md#chains-diamonds-parked-rules-and-membership-across-servers)), and what a commit must verify again, has to be stated. | M10 |
| A fenced commit admitted as of a confirmed position | Whether a commit whose remote basis was confirmed before a revocation, and made durable after it, is admitted. [Across spaces and servers](12-across-spaces-and-servers.md#rulings-needed) states the case. | M10 |
| A viewer's proof presented by a consumer server | Whether a statement signed by the viewer is sufficient evidence for a source on another server to evaluate a read as that viewer | M10 |
| Declared-policy changes that are local to a branch | A rehearsal needs to test a tightened policy without changing the main line, while revocations and consumed claims stay global | M11 |
| Rows already derived from a source that is later revoked | The engine relies on the stored label and retracts nothing. Whether that is sufficient has to be stated. | The work on changes of access |
| Consumed claims kept per confidentiality class | LABEL-78 changes what a consume at one class can observe of another | The work on changes of access |
| Which rules can use evidence first supplied at commit | CFC §5.3 specifies exchange at observation, write and release. Only a value-intrinsic rule carries a reduction forward to a derived value. Which rules can use a discharge bound to a value (LABEL-27, LABEL-76) when the evidence arrives at commit? For a reviewed copy, the policy also needs to cover the destination and audience (§3.8.4). | The work on changes of access |

### Open

These are not ruled. The work packages that need them build them as
proposed.

| Item | Why it needs a ruling |
| --- | --- |
| Labels on rows and columns in place of paths in a document | The envelope of §4.6.4 is defined over paths |
| The label of a test for a row's presence | LABEL-80 gives an absent result the existence label the relation declares. The specification's rule on existence labels has to confirm that this is the label, and say what a relation declares. |
| A declaration of readers that names the acting principal | LABEL-130 stores it bound to the principal of the event, and LABEL-131 says when the label of a replaced value counts. The specification has to state both ([specs#173](https://github.com/commonfabric/specs/pull/173), open). Whether the ruling that every write carries the existence label of a row that the same event creates covers this clause has to be confirmed. As built it does not: an event that adds a private row can also write a shared field. |
| The handlers that commit together | LABEL-132 treats an event with the calls that commit with it as one attempt. The specification has to say that too ([specs#181](https://github.com/commonfabric/specs/pull/181), open). |
| A strict read and a withheld row outside its window | Whether a strict read is refused for a withheld row that no window of the result would show is not stated, and the answer decides what a refusal reveals |
| What each row mode reveals | §8.17 has to state, for each mode, what a less-cleared viewer learns and who may declare the mode on which data |
| An atom the engine classifies differently from the registry | Today's runtime treats an ingest atom as provenance where the specification binds it to the admitted bytes. This engine follows the registry under LABEL-15, and the difference between the two runtimes is a finding under LABEL-18. |
| Binding a prompt slot | LABEL-101 proposes the evidence that binds a role to one capture and the lifetime of its influence. The specification has to settle which fields and checks are required. |
| Admission by origin | LABEL-102 extends the ingest row above. The confidentiality added by each origin and the distinct claims of URL and tool receipts need a ruling. |
| Session-scope values recorded as event inputs in the batch log | A value that lives only in a session is written to a durable log when a handler reads it |
| The acting principal of a sent event | CORE-102 runs an event one handler sends to another instance's verb as the principal of the event that caused it, with the sender's plan counted in its integrity. The specification has to say whose authority a sent event carries. |
| The labels of a text field's version, its anchors, and presence in it | LABEL-95 gives an anchor's offset the join of its writer's label and the text field's label, gives the version the field's label, and releases carets only to sessions that may read the field. The specification has to state what a position in a labeled text reveals. |
| An integrity a reader requires | LABEL-92 and LABEL-93 treat a value that does not carry an integrity its reader requires as withheld from that reader, so strict and `skip` apply as they do for confidentiality, a handler that reads it is refused, and a derived value is unavailable. The owner's direction is that this is the same case as confidentiality. The specification has to state it, and what the outcome's label is. One consequence to decide: a reader that requires integrity over a collection is refused by any member that permits no `skip`, though the reader chose the requirement. Whether the reader's own requirement is enough to drop such a row is part of this ruling. |
| A pattern chosen by a labeled value, and its release by a gesture | DATA-76 gives an instance made from a pattern reference an existence label that includes the reference's label, because the reference decided which plan runs. LABEL-94 releases the part that comes from where the reference was found when a person's gesture installs it somewhere. The owner's direction is that the gesture is what declassifies. The specification has to say which evidence releases what, and whether anything else of DATA-76 can be relaxed. |
| A reference to a row whose existence is confidential, stored in a later event than the one that created it | The ruling on creation covers the creating event. What existence label an occurrence in a public collection carries when it refers to such a row is not stated. DATA-12 covers a reference read from a confidential collection, not one stored into a public one. |
| The parts of an outcome delivered under separate labels | [CALL-15](20-invocation-and-outcomes.md#what-the-sender-is-shown) gives the disposition, the result, and each minted identifier a label of its own. That the disposition's label is the branch label, and not its join with the result's, is an inference from LABEL-30. |
| What the sender of an undisclosed outcome learns | CALL-16 tells the sender that its event settled. Every admitted event settles, so the fact depends on no data, but when it settles is a timing the sender observes. |
| An outcome delivered after the sender's access changed | CALL-21 checks delivery at each sending against the sender's access at that time. The specification does not say whether a result's label is fixed at commit or evaluated again at delivery. |
| Who may read an instance's interface | [READ-6](19-interface-and-reads.md#describing) gives the names and types an instance exports to whoever may receive its plan and may read its existence. LABEL-100 proposes the existence label for this observation (T-LABEL-35). The specification leaves the label of interface metadata open. |
| The server's listings as row-set reads | [READ-15 and READ-16](19-interface-and-reads.md#what-reading-reveals) apply §8.17 to every view that lists things, and return no count, cursor, or order that depends on unreadable rows. That the rule covers the server's own listings, and what the mark "more rows follow" may reveal, has to be confirmed. |
| A role whose list not everyone may read | Only the helpers may read the list `helpers` for a surprise party. A page has notes with `UserRole<"helpers">`. The server refuses to create the instance with this private list (`invalid`). The server cannot resolve a role from a private binding. A label that enumerates the helpers can disclose their names to anyone who can observe its metadata. §4.6.4.1 requires protection of those observations. Can a label refer to the list while each person learns only whether they belong? The kernel has a fact for membership in a space (LABEL-110, §4.9.3), but none for membership in a list. No clause requires refusing the whole instance. This remains open as SIDE-271. |
| A name readable by every reader of a space | [ADDR-17](18-addresses.md#resolution) makes a bound name, and the identifier it is bound to, readable by every reader. A name says that an entity exists, so binding one releases that fact. |
| A principal's role where `everyone` has an entry | SPACE-11 takes the greater of the principal's own entry and the `everyone` entry, whereas §4.9.3 resolves `acl[principal] ?? acl["*"]` (taking an explicit entry first and falling back to `"*"` only when absent). How the two combine when an explicit entry is lower than `everyone` has to be ruled. |
| Several owners, the last owner, and no owner by configuration | SPACE-12 to SPACE-14 make owners equal, refuse a change that leaves none, and give no role to a service principal or to the key that names a space. §4.9.3 gives the owner capability to service principals without defining them. |
| Evidence for a verb with no template | [SPACE-25](21-spaces-and-membership.md#the-space-instance) defines evidence for the reviewed verbs of the space instance as a zero-round-trip signature over the session anchor, the space, the verb, its arguments, the client event identifier, the event sequence, the time, and the surface, and counts a terminal prompt and a host's native control (pending Q22) as surfaces. §6 defines a reviewed surface as a rendered tree with a disclosure set, and has no surface for an act that no pattern draws. Whether either control gives the assurance a policy asks for is open. The record distinguishes `terminal`, `shell`, and `native`, so a policy can refuse any surface it does not accept. |
| Adding a member as a release | [SPACE-18](21-spaces-and-membership.md#the-space-instance) admits a `grant` only with a gesture that showed what the member will read, and treats a grant to `everyone` the same way. §3.6.5 says a new member reads existing data, and §5.3.1 says a wider audience is a new release judgment. |
| Removing a member | SPACE-15 applies a removal at the next check and rewrites no label. Not stated in the specification. |
| The arguments of a reviewed action | LANG-122 lets an argument read the rows of the lists the action sits in, disclosed values, and what the person entered, and nothing else. §3.8.4 requires integrity of the parameters of an intent and does not say which rendered values a parameter may be computed from. |
| A principal read from a label | LANG-123 and LABEL-104 let a pattern read the subject of an `authored-by`, an `authored-for` or a `represents-principal` atom as a value, which carries the confidentiality of the labeled value and no integrity. §4.6.4.1 permits a bounded inspection of confidentiality labels and says nothing of reading an integrity atom's subject. |
| The label and the integrity of bytes a person uploads | LABEL-105 gives the bytes no label apart from the field that holds their reference, and mints `ExternalIngest` at the upload, bound to the bytes' digest. The registry binds that atom to bytes a trusted host boundary admitted and does not name a member's upload as such a boundary, and nothing states that one stored copy may serve two fields with different labels. |
| The members of a home space | SPACE-13 fixes a home space's owner and admits no `reader` or `writer`. §3.6.4 says a personal space has fixed membership and also that it can be converted. |
| The access of an agent’s session | IDENT-14 narrows the issuer’s access by every link in the chain. Which scope applies and what an agent may do without a gesture (IDENT-15) remain open. |
| Comparing hidden atoms across sessions | [CLIENT-20 and CLIENT-89](09-client-and-rendering.md#the-protocol) scope a commitment to one issuer on one deployment. The question is which comparisons of hidden label metadata §4.6.4 permits. |
| A bound on reads that a session states for itself | IDENT-17 has the server apply it. Not stated. |
| An agent writes after stating a read bound | [IDENT-26](22-identity-and-delegation.md#acting-for-a-principal) proposes the stated bound as a confidentiality floor on every event argument. The specification leaves this floor open. |
| A device linked by the holder of a root key | [IDENT-27 to IDENT-29](22-identity-and-delegation.md#linking-a-device-through-the-root-keys-holder) let a service that holds a person's root key sign a device's `represents` delegation as the person, on a one-time code, and renew it on the device key's signed request with nobody present, bounded only by a link that lapses when the device is not used, until the person removes the device. §4.9.5 attributes a delegation to the principal whose signature establishes it and does not consider a key that another party holds. §8.12.7 (route 2c) and §8.12.10 accept, for an owner release or a restore, a command a trusted host runs as the principal on the principal's own instruction; a renewal that nobody asked for is not such an instruction. |
| When a revoked delegation stops | IDENT-20 and IDENT-21 stop it at the next use on the server that holds the revocation and within the lease on another. This joins the parked row on a mirror held under a lease. |
| An invitation addressed to a principal | [SHARE-3](23-sharing-and-invitations.md#an-invitation) and [SHARE-9](23-sharing-and-invitations.md#redemption) make it a grant of membership to a named principal, consumed once in the redeeming transaction, with the redemption taken as the invitee's consent. §4.3.5 defines single-use grants and no grant of membership. |
| What a preview of an invitation shows | SHARE-11 shows the issuer's note and optional name claims, the role, the expiry, the issuer, and the root lineage to a principal with no role. Not stated. |
| An owner reads the times of a space's positions | The `history` view of LIFE-68 shows when a space changed, which says when others acted. §14.3.7 leaves counters and cursors open. |
| What a follow conveys | FOLLOW-28 has it convey the admission of one upgrade event and no integrity: the event writes only through migration functions and defaults (LIFE-6, LIFE-7). §8.15.4 gives initialization a narrow authority of the runtime's own record, and says nothing of a standing permission to install code. |
| Who reads a publication | FOLLOW-7 gives the statements and the material of a release to the audience its publisher declared, which may be every principal. LABEL-96 governs reads of the original in its space. |
| What a follower's read tells the source | FOLLOW-43 sends the source the reading server and, for a restricted audience, the follow's issuer, and names no following space. The ruling that a subscription across spaces is a flow to the source covers it, and what the `follow` gesture has to show for that flow is not stated. |

## Open questions

- **What the limit of 32 levels tells.** A function that nests a value close to
  the limit (CORE-72) goes on if the value fits and fails if it does not. What
  is nested in the value decides that, and a run that goes on does not carry its
  label. A run that fails lacks the label of an element that is gone and that
  the function never read. So a pattern written for this purpose can tell one
  bit about a private value. A limit on the depth of the types would tell
  nothing. The verifier admits types of up to 48 levels today, and whether a
  value can be deeper than its type is not examined.

- **Counters of policies and grants.** The policy table that a client gets
  with a view names how many policies and how many grants, revocations and
  used claims the space has recorded (LABEL-5). Where a handler records one of
  them depending on a value that the client may not read, the number tells the
  client so, against LABEL-81. An open client refuses a smaller number, so the
  server cannot simply send 0.
- **Numbers of label classes and of rows in a list.** The space numbers its
  label classes in the order in which it first stores them, and the rows of an
  owner in a list in the order in which they are added. A client gets both
  numbers. A gap can show that there is a class or a row which the client may
  not see. CLIENT-20 wants class numbers that are local to the session.
- **The source of a plan with no instance.** LABEL-96 lets a session read
  a plan's source when it may receive the plan. A plan that was saved and
  has no instance is sent to no session.
  [LIFE-72](13-lifecycle-and-migration.md#administration) proposes that
  an owner may fetch it, and the row above asks for the ruling. Whether
  the principal that saved the plan may also fetch it, where that
  principal is no longer an owner, is not proposed.
- **Which kinds of atom are kept as they are.** LABEL-62 names exchange
  units. Whether other kinds belong in the kernel's table, and how often
  two labels of one class then get two identifiers in the pattern corpus,
  is not measured.
- **The rate of the bound per principal and the size of the cap on
  machine-paced input** are not decided.
- **How a refusal names the requirement it failed** without revealing a
  label, under LABEL-50, needs a design that an author can use. LABEL-88
  gives the site and its influences to a caller who may read what the
  refusal depends on. What an author who may not read it can be told is
  open.
- **How much a branch label that never shrinks costs authors.** With no
  narrowing (LABEL-31), every write after a branch on a confidential value
  carries that value's label. The language lane's record of the static
  flow check over the existing patterns shows how many sites this refuses,
  and that count decides whether a narrowing rule is asked for.
- **Viewers that share nothing.** When every row's label derives from its
  own data, each viewer's first screen and each `skip` aggregate is computed
  per viewer. How common that is in the pattern corpus is not known.
- **What a frame tick costs.** Releasing to cleared viewers each frame gives
  a weaker timing bound than shaping per second. UI viewers can observe
  a finer interval for committed gesture updates (LABEL-54).
- **Integrity records that name one event.** Some integrity atoms name one
  message or one ingested value, so rows written by different events hold
  different integrity records. LABEL-1 interns these apart from
  confidentiality classes, and STORE-66 reclaims them. Two places do work
  per distinct record. A requirement (LABEL-22, LABEL-92) is decided and
  memoized per pair of record and requirement, so a requirement that every
  message from one sender meets is decided once per message. A grouped
  derived relation keeps one partial per integrity record of its
  contributors
  ([Derived relations](07-queries-views-and-rules.md#derived-relations)), so
  a count of the tasters' ratings of each flavor holds one partial per
  rating when each rating has its own record, and each viewer's aggregate
  combines all of them. A requirement could instead be decided against the
  class of records that the per-event atoms refine, such as every message
  from one sender, with the per-event atoms kept only so that values of
  different events are not combined, and a partial could then be kept per
  class. Whether the CFC specification allows that, and where it states the
  role of per-event atoms, is not established, and this specification
  states neither.

## CFC sections by requirement

Use the [CFC text](https://github.com/commonfabric/specs/tree/4479954b7cab3b3f35dbee62a3c05136e1b172d1/cfc)
at the [correspondence snapshot](../../../tasks/spec-snapshot.json). Each row
names the part of a requirement that the section covers. For example, §8.17.1
says which contributors count toward a result's label. LABEL-42 chooses how the
engine tracks them. [Rulings needed](#rulings-needed) records the decisions
that go beyond those sections.

| Requirement | Part of the decision | CFC |
| --- | --- | --- |
| LABEL-3, LABEL-72 | Components of a stored label and their use at a read | §8.12.8, §4.9.2 |
| LABEL-4, LABEL-64 | Expiration at use | §4.2.3, §8.12.6 |
| LABEL-7 | Labels carried between spaces | §3.7.1, §18.5.1 |
| LABEL-8 | Recipient of a send and the check at delivery | §3.1.4, §8.10.7 |
| LABEL-9, LABEL-12, LABEL-62 | Structure, comparison and representation of atoms | §4.1.2, §4.1.3, §4.2 |
| LABEL-10 | Alternatives within one clause | §3.1.1, §3.1.4 |
| LABEL-11, LABEL-112 | Authorship, representation and authority to write | §4.9.6, §15.4, §8.15.5 |
| LABEL-15 | Which integrity claims survive a computation | §4.5.5, §8.6.2, §15 |
| LABEL-19, LABEL-20, LABEL-69, LABEL-70, LABEL-89 | Evidence for a more precise derivation and the conservative default | §8.9.1, §8.9.2, §8.9.3 |
| LABEL-22, LABEL-71 | Integrity of the value a write produces and the floor it must meet | §8.6.2, §8.10.2, §8.12.4.1 |
| LABEL-23, LABEL-73 | Validation before commit on every write path | §8.10.2, §8.15.6 |
| LABEL-24, LABEL-75 | Authenticated principal and inputs to a boundary check | §4.9.1, §4.9.5, §8.10.1 |
| LABEL-25, LABEL-79, LABEL-111 | Source of evidence for a gesture and authentication of the signer | §3.8.1, §6.3.3, §4.9.5 |
| LABEL-26, LABEL-28 | Context and target of a write | §8.10.1, §8.10.2, §8.10.4 |
| LABEL-27, LABEL-76 | Binding a discharge to the approved value | §3.8.3, §7.3 |
| LABEL-29, LABEL-30, LABEL-31 | Dependencies of a result, including control flow | §3.4, §8.9.2, §8.9.3 |
| LABEL-32, LABEL-33, LABEL-50, LABEL-88 | What a caller can learn from a result, error or refusal | §4.6.4.1, §5.4, §8.9.2 |
| LABEL-34, LABEL-55, LABEL-81 | Limits of protection against observations of work, timing and counters | §14.3.6, §14.3.7, §14.3.8 |
| LABEL-36, LABEL-37, LABEL-118, LABEL-119 | Projected values, selection, order and row existence | §8.3.1, §8.5.7, §8.17.6 |
| LABEL-38, LABEL-98 | Observing a reference and reading its target | §8.2.3, §8.2.4, §8.2.7 |
| LABEL-39, LABEL-40, LABEL-43, LABEL-83, LABEL-85 | Strict reads, permission to omit a row and what refusal reveals | §8.17.2, §8.17.6 |
| LABEL-41, LABEL-42, LABEL-84, LABEL-91 | Contributions to a result, auditing omissions and the distinction between listings and derived outputs | §8.17.1, §8.17.2, §8.17.5 |
| LABEL-45, LABEL-46, LABEL-47, LABEL-49 | Write capability, integrity and checks on inputs | §8.15.1, §8.15.5, §8.15.6, §8.10.3 |
| LABEL-51, LABEL-66 | Durable policy state and what a restore can change | §4.3.5, §6.5.2, §8.12.10 |
| LABEL-52 | Consulting the current grant | §4.3.5, §4.4.5 |
| LABEL-53, LABEL-86 | Tightening declared policy, restoring data and recompiling a bundle | §8.12.1, §8.12.5, §8.12.10, §8.15.12.1 |
| LABEL-77 | Single use and consumption at commit | §6.2.2, §6.5.2 |
| LABEL-82 | Dependencies of a computation triggered by a change | §8.9.2, §18.6.1 |
| LABEL-90 | Paths with their own declarations and joins of component labels | §4.6.3, §8.6.1 |
| LABEL-92, LABEL-93 | Checking input integrity before evaluating a function | §8.10.3, §8.10.4, §8.15.9 |
| LABEL-94, LABEL-129 | What a gesture binds to the rendered control | §3.8.1, §6.3.1, §6.3.3 |
| LABEL-95, LABEL-106 | Flow from field values and admission of edits | §8.9.2, §8.15.6 |
| LABEL-99, LABEL-108 | Acting principal and the separate evidence of a gesture | §4.9.1, §6.3 |
| LABEL-101 | Binding prompt slots to sources and values | §18.3.1 |
| LABEL-102, LABEL-105 | Evidence of external origin and its scope | §5.6.1, §5.6.3, §18.3.4 |
| LABEL-103, LABEL-126 | Handler identity, stable authority and updates | §8.15.1, §8.15.3, §8.15.12, §8.15.12.1 |
| LABEL-107 | Joining the inputs to an opaque computation | §8.9.3 |
| LABEL-109 | Display of an address and release to a sink | §8.10.6, §8.10.7 |
| LABEL-110 | Deriving membership facts | §4.9.3, §18.4.5 |
| LABEL-116, LABEL-117, LABEL-120 | Passing a value on, building a collection and trimming text | §8.4.3, §8.5.6.2, §8.7.2 |
| LABEL-129 | Evidence of a press on stored text and its use in one turn | §18.3.1.1 |
| LABEL-130, LABEL-131 | Meaning of the current principal and the components of a stored value | §4.9.2, §8.12.8 |
| LABEL-132 | The handlers that commit or fail together | §8.12.5 |

The remaining requirements describe how the engine implements or tests the
decisions above.

| Runtime concern | Requirements |
| --- | --- |
| Storage, interning and caches | LABEL-1, LABEL-2, LABEL-5, LABEL-6, LABEL-61, LABEL-63 |
| Compiler diagnostics and symbol resolution | LABEL-13, LABEL-14 |
| Kernel boundaries, correspondence and tests | LABEL-16, LABEL-17, LABEL-18, LABEL-21, LABEL-35, LABEL-67, LABEL-68 |
| Clocks, delivery and rate limits | LABEL-54, LABEL-56, LABEL-57, LABEL-58, LABEL-59, LABEL-60, LABEL-87 |

### No section yet

These parts need text of their own. A pull request in
`commonfabric/specs` identifies proposed text. “None” means no proposal is
identified here. See [Rulings needed](#rulings-needed) for the runtime proposals.

| Requirement | Question | Pull request |
| --- | --- | --- |
| LABEL-8 | Which services can receive a request under the caller's clearance? | [#166](https://github.com/commonfabric/specs/pull/166) |
| LABEL-27, LABEL-76 | Which discharges may first arrive at commit? | None |
| LABEL-40, LABEL-91 | Can a schema permit a partial aggregate? §8.17.2 excludes derived outputs from `skip`. | None |
| LABEL-44, LABEL-65 | Which partition receives a row whose existence is confidential? | None |
| LABEL-46, LABEL-47, LABEL-48 | How does the supplier's integrity count in a write through a reference? | None |
| LABEL-52 | How long may a mirror rely on an earlier grant? | None |
| LABEL-74 | Which missing inputs are faults and which are refusals? | None |
| LABEL-78 | Can consumption of a claim be separate for each confidentiality class? | None |
| LABEL-80 | What labels an absent result when a row is missing? | None |
| LABEL-92, LABEL-93 | What may a reader learn when a required integrity claim is missing? | None |
| LABEL-94 | What does a press release when it installs a pattern reference? | None |
| LABEL-95, LABEL-106 | Which label applies to a text anchor and to presence in a room? | None |
| LABEL-96, LABEL-100 | Who may read source or learn an instance's interface? | None |
| LABEL-99, LABEL-108 | Who acts when no session sent the event? | [#165](https://github.com/commonfabric/specs/pull/165) |
| LABEL-104 | May a pattern read the principal named by an integrity atom? | None |
| LABEL-101, LABEL-102 | How does the runtime bind each prompt slot and verify each kind of ingest receipt? | None |
| LABEL-105 | What evidence does a person's upload carry? | None |
| LABEL-105 | What evidence and audience does a picture fetched by address have? | [#170](https://github.com/commonfabric/specs/pull/170) |
| LABEL-107 | Which observations from a guest inherit the label of the frame? | None |
| LABEL-109 | What does following a link release? | [#172](https://github.com/commonfabric/specs/pull/172) |
| LABEL-130, LABEL-131 | When are readers bound at a write and when does a replaced value count? | [#173](https://github.com/commonfabric/specs/pull/173) |
| LABEL-132 | Do the handlers that commit together count as one attempt? | [#181](https://github.com/commonfabric/specs/pull/181) |
