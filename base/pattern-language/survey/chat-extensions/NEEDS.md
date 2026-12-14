# Chat extensions

These are
[L.10](../../../../docs/plans/compiled-row-runtime/language-lane.md#l10-the-chat-extensions-written-in-the-language)
source fixtures for
[Module 16](../../../../docs/specs/compiled-row-runtime/16-chat-extensions-workload.md).
The 20 entry points include the separate open-task projection of W5.
`interfaces.ts` supplies types. Only Planner and Installer import a concrete
provider. Chat imports the language and the shared contracts. The server run
against hand-written plans belongs to M5.14, the comparison against compiled
sources to M7.9 and browser behavior to M8.

## Constructs used

Every entry uses a named `pattern`, a typed `PatternState` and a record result.
Views use the authoring JSX runtime and `[UI]`. Event attributes bind a handler
applied to state or call a bound verb with one argument record. An omitted field
reads as `undefined`. Rows use identity and stored order. The following
inventory gives the additional constructs per module.

| Module          | State, references and policy                                                                                                                                                                                                                               | Reads, events and presentation                                                                                                                                                                                                                                                                                                                                          |
| --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| interfaces      | Generic message minimum, optional UI, writable pin and shared text, required reaction UI, team, instance and pattern references, issuer statement, defaulted scoped flags, private user clause, participant and moderator policies, trusted adoption event | Verb contracts for posting, installation, adoption and one-shot publication. Adoption needs only the destination's install verb.                                                                                                                                                                                                                                        |
| chat            | Ordered space collections of occurrences, installations, statements and owned instances. Session offset, private needle and draft visibility, per-user private hide, per-session expand, shared feature. Typed integrity on the event and listing          | Viewer and issuer checks, throws, reference equality, includes, some, push, at, remove, dynamic call with bound handler, verb send, optional set. Slice, min/max, stable sort, filter, map, substring search, UTC day arithmetic and count. Per-row sub-pattern, availability guards, member mount or fallback, disclosure, input, buttons and trusted install control. |
| text            | Participant-confidential stored summary and activity                                                                                                                                                                                                       | Direct projection without a view.                                                                                                                                                                                                                                                                                                                                       |
| poll            | Choice rows, confidential ballots extending Statement, readers, voters, creator-certified writable pin with default                                                                                                                                        | Issuer lookup, membership, refusal, push or change a choice, monotonic event time. Per-choice filter/count, stable descending sort, optional runner-up, tie and empty cases, template string, viewer-gated buttons in option order.                                                                                                                                     |
| planner         | Two independent writable pin bindings, choices and rosters, defaulted collection of plans with live body references, post-only destination                                                                                                                 | Membership and duplicate checks, conditional issuer-only rosters, event time, direct creation of Poll, retained instance mounts and repeated post sends.                                                                                                                                                                                                                |
| task            | Participant title, completion, activity and writable pin. Nested record with optional due date and confidential assignee note                                                                                                                              | Participant checks, field assignment, max with event time, completion and rescheduling verbs, viewer-gated instructions and completion button.                                                                                                                                                                                                                          |
| task-list       | Instance references over the open-work minimum, session enum with a default                                                                                                                                                                                | Filter by completion, strict conditional stable sorts, explicit missing-last comparator in either direction, string comparison, order buttons and date-only detail.                                                                                                                                                                                                     |
| offer-help      | Reaction inputs plus live team, optional session-private draft, published author and words, optional acceptor, space wish for names                                                                                                                        | Trim and guard, publish send, team membership at display and acceptance, first acceptance only. Principal lookup, fallback names, input, Offer and Accept controls.                                                                                                                                                                                                     |
| co-sign         | Reaction inputs, optional readonly principal array, space wish for names                                                                                                                                                                                   | Empty fallback, includes, array spread, issuer append and publish on first signature. Name lookup and Sign control.                                                                                                                                                                                                                                                     |
| installer       | Team and install-only destination references                                                                                                                                                                                                               | Imported pattern value, partial input binding, installation send and button.                                                                                                                                                                                                                                                                                            |
| note            | Reader-confidential Text and comment rows, principal, TextRange, session-private selection and draft                                                                                                                                                       | Split first line, version, versioned range, snapshot comparison, comment push, issuer checks, UTC date from event time, applyChanges insertion. Editor binding, mapped highlights, selection input, comment and stamp controls.                                                                                                                                         |
| quote           | Reaction inputs, optional private session words and persistent TextRange                                                                                                                                                                                   | Guard missing or unavailable text, indexOf, length, range against the read version, publish, clear draft, slice current text between moving endpoints.                                                                                                                                                                                                                  |
| document        | Stored title, activity and editor principals                                                                                                                                                                                                               | Live projection, issuer membership check, refusal, rename and monotonic timestamp.                                                                                                                                                                                                                                                                                      |
| link            | Structural instance reference to title and activity                                                                                                                                                                                                        | Direct read of both source fields through a binding.                                                                                                                                                                                                                                                                                                                    |
| secret          | Sender and recipient, AnyOf clause on content and activity                                                                                                                                                                                                 | Computed first line and confidential activity, participant-visible occurrence.                                                                                                                                                                                                                                                                                          |
| restricted-poll | Independent choice and statement relations, named readers and voters, confidential choices, ballots and activity                                                                                                                                           | Same vote checks, update, tally, stable ranking and viewer-specific controls as Poll. Strict relation, no pin.                                                                                                                                                                                                                                                          |
| announcement    | Stored participant-readable summary with moderator integrity, protected activity                                                                                                                                                                           | Direct projection of the labeled fields.                                                                                                                                                                                                                                                                                                                                |
| image           | Participant-confidential caption, source and activity                                                                                                                                                                                                      | Caption projection, image with alternative text and visible caption.                                                                                                                                                                                                                                                                                                    |
| checklist       | Shared labeled collection of item rows, defaulted done flag, participants and activity                                                                                                                                                                     | Checked row toggle, event time, filter/count, template string and per-item buttons.                                                                                                                                                                                                                                                                                     |
| whisper         | Sender and recipient, AnyOf on input record, summary and activity, post-only destination                                                                                                                                                                   | Sender-side handler takes words, reads the bound recipient, creates the instance with issuer and time and posts it within the event.                                                                                                                                                                                                                                    |
| sticker         | Participant-confidential summary, glyph and activity                                                                                                                                                                                                       | Stored projection and accessible glyph view loaded independently.                                                                                                                                                                                                                                                                                                       |

## Verification

Deno 2.9.8 with TypeScript 6.0.3 checks the entire directory with exit 0 and
zero diagnostics. Each entry also passes alone. Run from the repository root
with a fresh output directory for each entry.

```sh
deno check base/pattern-language/survey/chat-extensions/*.ts base/pattern-language/survey/chat-extensions/*.tsx
for file in base/pattern-language/survey/chat-extensions/*.ts*; do
  deno check "$file"
  name=$(basename "$file")
  commonfabric-compiler --compile "$file" --out-dir "/tmp/w79b-probe/${name%.*}"
done
```

The native results below use the prebuilt debug compiler with SHA-256
`f6205cc8b48c7a1221282ba2971a84ebde1e549ef21a1c4c68a895a735335f20`. Document
emits a 1,372-byte `root.plan` and Link emits a 705-byte `root.plan`. Both
manifests identify the expected root. The remaining 18 patterns emit no plan.
The type module has no executable entry and its diagnostic gives no position.
Locations of `1:1` are the compiler's own. The last column maps the observation
to the specification. A first diagnostic gives no evidence about later stages.

| Entry                 | Deno exit | Native exit | Full diagnostic or manifest path                                                                                          | Related requirements        |
| --------------------- | --------- | ----------- | ------------------------------------------------------------------------------------------------------------------------- | --------------------------- |
| `announcement.tsx`    | 0         | 1           | `commonfabric-compiler: announcement.tsx:1:1 [PLAN-50] unresolved Confidential policy on entry#Announcement.activity`     | LANG-23, LANG-27, LABEL-89  |
| `chat.tsx`            | 0         | 1           | `commonfabric-compiler: chat.tsx:315:25 [Type error] invalid attribute data-ui-pattern`                                   | LANG-52, LANG-109, LABEL-94 |
| `checklist.tsx`       | 0         | 1           | `commonfabric-compiler: checklist.tsx:1:1 [PLAN-50] unresolved Confidential policy on entry#Checklist.items`              | LANG-23, LANG-27            |
| `co-sign.tsx`         | 0         | 1           | `commonfabric-compiler: co-sign.tsx:1:1 [PLAN-14] unsupported value type Writable(Bool)`                                  | LANG-16, LANG-85, LANG-111  |
| `document.tsx`        | 0         | 0           | `/private/tmp/w79b-probe/document/manifest.json`                                                                          | LANG-36, LANG-64            |
| `image.tsx`           | 0         | 1           | `commonfabric-compiler: image.tsx:1:1 [PLAN-50] unresolved Confidential policy on entry#Image.activity`                   | LANG-23, LANG-27            |
| `installer.tsx`       | 0         | 1           | `commonfabric-compiler: installer.tsx:29:44 [Type error] PatternRef is not assignable to PatternRef`                      | LANG-86, LANG-87, T-LANG-19 |
| `interfaces.ts`       | 0         | 1           | `commonfabric-compiler: entry has no executable pattern`                                                                  | LANG-108                    |
| `link.tsx`            | 0         | 0           | `/private/tmp/w79b-probe/link/manifest.json`                                                                              | LANG-62, LANG-64            |
| `note.tsx`            | 0         | 1           | `commonfabric-compiler: note.tsx:110:15 [Type error] invalid attribute oncf-selection-change`                             | LANG-94, LANG-95, CLIENT-84 |
| `offer-help.tsx`      | 0         | 1           | `commonfabric-compiler: offer-help.tsx:1:1 [PLAN-14] unsupported value type Writable(Bool)`                               | LANG-16, LANG-85, LANG-111  |
| `planner.tsx`         | 0         | 1           | `commonfabric-compiler: planner.tsx:1:1 [PLAN-50] unresolved Confidential policy on poll.tsx#Poll.ballots`                | LANG-27, LANG-88            |
| `poll.tsx`            | 0         | 1           | `commonfabric-compiler: poll.tsx:1:1 [PLAN-50] unresolved Confidential policy on entry#Poll.ballots`                      | LANG-23, LANG-27, LABEL-46  |
| `quote.tsx`           | 0         | 1           | `commonfabric-compiler: quote.tsx:1:1 [PLAN-14] unsupported value type Writable(Bool)`                                    | LANG-16, LANG-85, LANG-111  |
| `restricted-poll.tsx` | 0         | 1           | `commonfabric-compiler: restricted-poll.tsx:1:1 [PLAN-50] unresolved Confidential policy on entry#RestrictedPoll.ballots` | LANG-23, LANG-27, LABEL-40  |
| `secret.tsx`          | 0         | 1           | `commonfabric-compiler: secret.tsx:17:3 [Unresolved type] write a supported AnyOf type with its arguments`                | LANG-24, LANG-27            |
| `sticker.tsx`         | 0         | 1           | `commonfabric-compiler: sticker.tsx:1:1 [PLAN-50] unresolved Confidential policy on entry#Sticker.activity`               | LANG-23, LANG-27            |
| `task-list.tsx`       | 0         | 1           | `commonfabric-compiler: task-list.tsx:1:1 [PLAN-61] expected a list pipeline`                                             | LANG-48, LANG-50, VIEW-82   |
| `task.tsx`            | 0         | 1           | `commonfabric-compiler: task.tsx:1:1 [PLAN-50] unresolved Confidential policy on entry#Task.activity`                     | LANG-23, LANG-27, LABEL-90  |
| `text.tsx`            | 0         | 1           | `commonfabric-compiler: text.tsx:1:1 [PLAN-50] unresolved Confidential policy on entry#Text.activity`                     | LANG-23, LANG-27            |
| `whisper.tsx`         | 0         | 1           | `commonfabric-compiler: whisper.tsx:21:3 [Unresolved type] write a supported AnyOf type with its arguments`               | LANG-24, LANG-27, LABEL-38  |

## Findings against the pattern language

The following separate
[Module 02](../../../../docs/specs/compiled-row-runtime/02-pattern-language.md)
authoring questions from the first native rejection. The sources exercise the
intended contracts. Successful type checking establishes neither admission nor
noninterference.

### Open interfaces and ownership

- LANG-11 describes implicit instance references and says there is no separate
  type. The package exports `InstanceRef` and accepts an instance as a JSX
  child. LANG-52, LANG-58 and T-LANG-21 exclude a written `[UI]`. Module 16
  needs a required reaction view, an optional body view and a distinction
  between absent and refused. The survey uses `JSX.Element` for both slots and
  guards the body, view and summary before mounting. Specify how to test view
  availability without reading a written view field (LANG-84, LANG-92, VIEW-79).
  CoSign, Quote and OfferHelp all encounter the optional writable pin through
  the common input even though none writes it. PLAN-14 must support that shape.
- LANG-86 to LANG-88 and LANG-111 to LANG-112 need a compatible remaining input
  type after binding. Deno accepts the configured offer and both unconfigured
  reactions as `PatternRef<ReactionInput, Reaction>`. The native diagnostic on
  the bind gives no mismatching field. Even in Deno, required state fields with
  defaults or wishes can prevent the structural assignment despite being
  omittable on a direct call. The reaction inputs therefore use optional state
  and optional name wishes. A recursive adopt destination also encounters the
  author's recursive stored-type check. `InstallTarget` narrows it to the one
  operation needed.
- LANG-16 promises instance-owned unbound writable fields. Deno requires the
  argument even with a default inside `Writable`. Planner supplies a dedicated
  field per poll. The poll exports the protected reference. Exercise unbound
  creation and commit-time evidence separately (LABEL-45, LABEL-46). LANG-59 and
  LANG-94 also need a read-only text interface that allows anchoring but
  excludes `applyChanges`.
- LANG-37 returns a length from push. Chat appends a statement, reads the last
  row in the same event and binds publication to that row. It fills the optional
  instance field before commit. The statement keeps the occurrence distinct from
  the shared body. The session and issuer checks restrict publication and
  cancellation. There is no direct destroy verb in the package. Cancellation
  removes the statement and the instance's last owned occurrence. Verify
  collection and binding cleanup, including the bound reference back to the
  removed statement (DATA-29, DATA-80).
- LANG-64 and DATA-46 to DATA-49 leave redirection outside these patterns. W3
  needs a harness operation to override one stored Text summary with a Document
  title and measure the first rebuild. Link uses a live input binding. Neither
  path should add a case to Chat.

### Who may see or act

- LANG-23 to LANG-28 require structured, resolvable policy. The `/cfc/survey/`
  atoms name the intended roles. They are **unresolved policy requirements**.
  They cannot bind a participant roster, a named reader list, an assignee or the
  two parties to a particular instance with the exported declarations alone.
  Secret and Whisper use one alternatives clause. Whisper also places it on the
  whole input and creates and posts in one handler. A field label alone cannot
  encode existence. Specify the relation and same-event occurrence label
  (LABEL-36, LABEL-38) and preserve distinct due and note labels (LABEL-90). The
  sender must bind `sendWhisper` as a verb.
- The `PolicyCertified` requirements need trusted evidence tied to the actual
  chat moderator and poll creator. A policy name alone cannot supply it. LANG-91
  needs a projection of one row interface that requires evidence for one read
  without redeclaring the stored relation. Chat specializes the summary type for
  Feature and requires it on the announcement projection. Verify refusal before
  Feature runs and before taking the last announcement (LABEL-92, LABEL-93).
  TypeScript accepts ordinary strings at these sites. No handler trusts a client
  assertion.
- LANG-29 gives neither a declaration syntax in Module 02 nor a package export
  for the two owner permissions and the reader's request. Every W body except
  RestrictedPoll needs listing-only permission. RestrictedPoll permits neither
  listing nor aggregate omission. Chat requests listing skip in the design for
  search and announcements. Both expressions use the available strict default. A
  filter on availability would bypass the provider's decision. Active, weekly
  count and both task sorts are strict. W5 needs independent refusal for each
  read, auditing of permitted omissions and the integrity setting (LABEL-40,
  LABEL-91, VIEW-82). An invisible Whisper must be absent even from counts.
- LANG-13, LANG-30 and LANG-80 require separate scope, visibility and write
  checks. Filtering drafts in the view cannot itself hide the existence of a
  statement or grant its release. Confirm the scoped user clause binds the
  flag's user, the draft is private to its opening session, and labels on
  unpublished words, selection and publication decisions permit the intended
  writes only on a valid gesture. This affects Chat, OfferHelp, Note and Quote.
  The roster checks assume trusted setup.
- LANG-56, LANG-85 and LANG-109 need a reviewed adoption surface. Chat binds the
  same destination and reaction as the displayed install choice and supplies the
  trusted UI contract. The compiler rejects its metadata. The runtime must
  verify the person, exact configured reference and destination, propagate the
  acting principal on all sends and retain bound values' labels. An unconfirmed
  call cannot release anything. With `release_by_gesture` off, origin
  confidentiality remains even after confirmation (CORE-102, DATA-76, LABEL-94).

### Text and windows

- LANG-94 and LANG-95 need a typed editor selection event with offsets, version
  and unconfirmed-edit information (CLIENT-84). The editor's
  [selection report](../../../../runtime/ui/src/v2/components/cf-code-editor/docs/highlights.md)
  supplies a document snapshot. Note uses the version when present and discards
  a mismatching unversioned selection. This fallback cannot reconstruct an
  intervening edit. The temporary session range also needs an ephemeral presence
  lifetime. Confirm caret routing, highlights and range placement, cleanup on
  close and the confidentiality of version, offsets and presence (DATA-85,
  LABEL-95, CLIENT-81 to CLIENT-85). Quote takes its range against the text
  version it reads. It never writes the message. Stamp uses a UTC ISO date from
  the event timestamp. The standard library table needs to specify that
  conversion.
- LANG-48 and LANG-50 need the conditional strict task order to lower without
  evaluating the note sort when the reader chose due dates. Missing dates follow
  all present dates in either direction. The message list pages by 50 in stored
  order from the latest window. LANG-52 needs a scroll-window binding for
  continuous scrolling. The active projection uses only summary and activity.
  Verify work at both W0 sizes, stable ties and isolated row operations
  (LANG-93, CORE-103, CORE-104). Source-level slicing cannot establish any of
  these counts.

## Choices the scenario leaves open

- A planner has one ordinary and one creator-only poll. Ballot updates replace a
  previous choice. Repeating it is a no-op. Results name the leader and second
  tally, with separate empty and tied cases.
- The space's `people` wish supplies display names. An absent name displays
  “Participant”. All decisions use opaque principals. CoSign's first signature
  publishes. A later signature by the same person is a no-op.
- The weekly count uses today and the preceding six UTC dates. W bodies use
  seconds, advanced by at least one per handler change. Direct pin writes and
  sparse overrides have no activity hook. Note uses its edit count as required,
  which has no calendar interpretation. W0 excludes it. Search uses literal,
  case-sensitive containment. The separate TaskList receives live task
  references from the workload setup.
