# FabriChat on Compiled Row Runtime v2

The native browser build mounts three different providers through a single
attachment interface. Two Chrome viewers can post, edit, delete and moderate a
message. The remaining boundary for open interactions is verb binding. The plan
contains a dynamic send, but resolving the provider verb fails.

## Polymorphism scorecard

The starting report in `98fdf5a97e` measured Labs `dd6303f933`. The Wave 26
measurements use Labs `bb60b79231` and the sources here. The starting report
scored eight surfaces. Stored references get their own ninth row here because
mounting a value alone does not demonstrate storage.

| Surface                        | Before   | Wave 26            | Evidence                                                                                                                                                                             |
| ------------------------------ | -------- | ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Closed heterogeneous pieces    | Works    | Works              | Five catalog kinds render. The portable three-case tagged union verifies on both compilers.                                                                                          |
| Open attachment adapter        | Blocked  | Partial            | Native `Gallery` binds Note, Poll and LinkCard structurally to one `Adapter`. TS rejects the child input layout.                                                                     |
| Stored `InstanceRef<I>`        | Unscored | Works              | A stored card carries an optional instance handle. The timeline, thread and a new post resolve it to the corresponding provider.                                                     |
| Opaque mount, LANG-84          | Blocked  | Works for badges   | Both compilers emit a real `MemberView`. Chrome renders provider-owned badge templates. Views with dynamic holes remain a separate gap.                                              |
| Open heterogeneous collections | Partial  | Works with fixture | A single `Members<Attachment>` list renders all three providers and their projected titles in each session.                                                                          |
| Dynamic verb dispatch, LANG-85 | Blocked  | Partial            | Both compilers emit `SendMember` in the dispatch probe. The native chat emits one for `item.toggle()`. All three concrete verb bindings fail.                                        |
| Room manager and placement     | Partial  | Partial            | Both compilers verify the open catalog. Chrome switches among closed group, direct and shared placements. Open room joining remains untested.                                        |
| UI slots and wrapper patterns  | Partial  | Partial            | Linked message, preview and placement children render. A pattern-valued Editor slot fails on both compilers.                                                                         |
| CFC across kinds               | Partial  | Partial            | The private-count flow is refused. Rust verifies the certified-title probe. TS rejects it. Public fixtures do not establish cross-provider confidentiality or integrity enforcement. |

## Compiler matrix

`V` means emission followed by successful verification and installation. `E`
means emission followed by the indicated verifier failure. TS results cover both
runs, without and with the Wasm flow decider, unless separated by a slash in
that order. The two negative flow results with D18 are expected. These eleven
probes, `open.tsx` and `catalog.tsx` are unchanged from the starting tree.

| Probe        | Rust before                               | Rust Wave 26                 | TS before                | TS Wave 26               |
| ------------ | ----------------------------------------- | ---------------------------- | ------------------------ | ------------------------ |
| availability | PLAN-14                                   | PLAN-14 Available(String)    | PLAN-61                  | PLAN-61 stored union     |
| capture      | PLAN-7 InvalidReferenceOrigin             | V                            | E InvalidReferenceOrigin | E InvalidReferenceOrigin |
| count        | PLAN-7 OperandType                        | V                            | E UndeclaredRead         | V                        |
| dispatch     | PLAN-14                                   | V, one SendMember            | PLAN-31                  | V, one SendMember        |
| flow         | D18 refusal                               | D18 refusal                  | V / PLAN-80              | V / PLAN-80              |
| integrity    | PLAN-14                                   | V                            | PLAN-31 title            | PLAN-31 title            |
| list         | V, two text holes and no mount            | V, one MemberView            | LANG-84                  | V, one MemberView        |
| members      | PLAN-14                                   | V                            | V                        | V                        |
| mount        | PLAN-14                                   | V, one MemberView            | LANG-84                  | V, one MemberView        |
| slot         | PLAN-14                                   | PLAN-4 static child required | LANG-55                  | LANG-55 unbound Editor   |
| style        | V                                         | V                            | PLAN-65                  | V                        |
| open         | InstanceRef not assignable to InstanceRef | V, four plans                | PLAN-31 call             | PLAN-31 title            |
| catalog      | PLAN-14                                   | V, one view and one send     | PLAN-31 array            | V, one view and one send |

Rust verifies 8 of 11 isolated probes. TS verifies 6 with D18 and 7 without it.
For `flow.tsx`, only the unchecked TS pass accepts a private card count flowing
to a public field. The current TS capture failure occurs during verification in
both modes.

### Linked workloads

| Entry                                        | Native Rust                                           | TS in both modes                                                |
| -------------------------------------------- | ----------------------------------------------------- | --------------------------------------------------------------- |
| Unmodified survey                            | Unresolved intersection at 65:5                       | V, three plans                                                  |
| Starting rich chat, on the starting compiler | PLAN-35 at 66:14                                      | V, four plans                                                   |
| Starting rich chat, rerun on Wave 26         | V, four plans                                         | V, four plans                                                   |
| Upgraded rich chat                           | V, nine plans with 90 flow sites, seven browser plans | PLAN-31 in `pieces.tsx` on the first structural Adapter binding |
| Portable chat                                | V, three plans                                        | V, three plans                                                  |

The browser and native matrix have the same chat root
`ba7af4529b9bad1a66d0a32a8f46f16f4cb32a5e6deda42801115fca8338b087`. The native
compiler checks the independent Gallery and Adapter exports. The browser keeps
the root, three presentation children and three provider plans. The picker links
providers directly. The shared list and the two message surfaces use the three
dynamic member views in the root.

## Fidelity matrix

Each scenario uses a fresh native server and two independently authenticated
Chrome contexts. Every scenario checks the initial window, off-window quote,
five cards, three member badges, presentation and absence of author and
moderator controls for the second viewer. The harness fails on console errors,
page errors, socket failures and uncommitted outcomes.

| Behavior             | Browser evidence                                                                                                                                                                               | Limit                                                                                                                                                |
| -------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| Window and quotes    | `read` shows 30 of 31 roots, quotes the omitted first message, then expands one viewer to 31. `post` quotes the last root.                                                                     | Paging stops at 100. This measures the DOM window, not bounded server transfer.                                                                      |
| Threads              | `read` opens the root, its Poll and reply, then closes the drawer independently. `thread` adds a reply and changes the peer count from one to two.                                             | The drawer has a separate editor and no row action bar.                                                                                              |
| Reactions            | `react` toggles thumbs up across two signers sharing a display name, 0 → 1 → 2 → 1 → 0. The selected pill changes for its owner.                                                               | Two quick emoji choices.                                                                                                                             |
| Attached post        | `post` sends a quoted Note, verifies its second provider mount and content at the peer, edits, deletes and checks the retained byline and removed preview.                                     | One existing room card per post. No upload. Draft clearing is explicit.                                                                              |
| Author and moderator | `lifecycle` posts, edits and ordinarily deletes as viewer two. Viewer one sees the author's name until owner removal. `obliterate` removes a live peer post directly.                          | Removal drops the body row and its visible attribution. A tombstone, time, thread links and moderator evidence remain. No claim of forensic erasure. |
| Rooms and offers     | `read` switches to a direct room and back. `offers` joins by reacting, offers the shared room and accepts as the recipient.                                                                    | The development catalog is readable in one space. Offers express intent and do not grant space access.                                               |
| Session separation   | `read` checks the unsent draft against the peer DOM, editor, initial frame and received frames.                                                                                                | A sample check for the generated string, not a general flow proof.                                                                                   |
| Presentation         | Chrome finds bold markup inside `cf-markdown`, an external anchor with target and opener protection, SVG paths, distinct own and peer bubble colors, a shadow and a CSS-variable button color. | Desktop flex layout, initial avatars and fixture timestamps. External navigation is not exercised.                                                   |

## Boundaries exposed by this workload

- **Provider installation.** The stock demo shell emits an empty member table.
  `members.rs` uses the stock fixture's occurrence identity calculation to
  populate an ordered public interface collection. `browser.ts` supplies that
  collection in place of the singleton input aliases. `shell.ts` adds the
  corresponding instance-to-plan bindings beside the child columns at first
  render and on identifier refresh. No plan bytes, server outcomes or DOM
  content are synthesized by this adapter.
- **Provider views.** `verify.rs` checks concrete bindings separately from
  installation. Both providers in `open.tsx` fail `member_view` with
  `InvalidBinding` despite four verified plans. The native compiler declares an
  empty UI query row in `runtime/core/compiler/src/lower/interface.rs`. The chat
  uses provider-owned static badges and renders dynamic content in `Preview`.
  Mounting the stored handle inside that child produced `invalid_arguments` at
  first render. Mounting alongside it in the parent works. The main catalog uses
  kind and value fields because keeping its original five-way payload union
  alongside the new references exhausted the default D16 work budget.
- **Verb delivery.** `togglePiece` exports a real dynamic send. The compiler's
  `provide` step copies the provider verb under the contract ID while keeping
  its local name. `named` in `runtime/core/verify/src/plan/imports.rs` requires
  a unique match. `member_verb` reports `InvalidBinding` for all three
  providers. There is no chat button claiming to deliver this operation. The row
  server's change loop in `server/src/exec_core.rs` also rejects unsupported
  effect destinations. Provider mutation has no successful browser verdict.
- **Writer policies.** The native `writer` in
  `runtime/core/compiler/src/lower/schema.rs` accepts a single declared handler
  per field. The root has four authorized-writer policies and two handler IDs.
  `submit` (3353536371) stamps the body author, name and text and checks the
  issuer before editing or deleting. `obliterate` (842718314) checks room
  ownership, or authorship in a direct room, removes the body and stamps
  `moderatedBy`. Both use `AuthoredByCurrentUser` and `WriteAuthorizedBy`. The
  separate core execution test for multiple writers on one field passes using a
  constructed plan. That stronger policy is absent from this source build.

## Reproduction

From this directory use the checkout's Deno and Rust toolchains, cached locked
crates, the wasm32-unknown-unknown target and Chrome.

```sh
bash run.sh compare
bash run.sh browser
bash run.sh browser post lifecycle
deno fmt --check .
deno lint .
```

With no arguments `bash run.sh` runs both stages. Each invocation first runs
`deno check --frozen` across the TypeScript sources. The comparison runs
`commonfabric-compiler --compile`, checks hashes in dependency order using
`verify_plan` and `verify_plan_with_imports`, and repeats the TS compilation
with and without D18. Expected negative probes print their diagnostics.

The browser stage invokes `build-browser.ts --compiler=rust` without invoking
the TS pattern compiler. The local packaging wrapper supplies the raw
browser-profile Wasm from the experiment's Cargo target directory. The Chrome
helper supplies `--use-mock-keychain --password-store=basic`. Temporary
databases, browser profiles and builds use `.work`. Each run removes its fixture
directories. Delete the generated `.work` directory after testing to reclaim the
compiler cache.
