# FabriChat on Compiled Row Runtime v2

## Wave 30 polymorphism scorecard

| Surface                        | Native verdict    | Evidence                                                                                                                                                   |
| ------------------------------ | ----------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Closed heterogeneous pieces    | Pass              | Five kinds render, including files and invitations. The portable three-case union verifies on both compilers.                                              |
| Open attachment adapter        | Pass              | Note, Poll and LinkCard satisfy the same structural contract in both adapters.                                                                             |
| Stored `InstanceRef<I>`        | Pass              | The timeline, thread and quoted post resolve stored attachment handles.                                                                                    |
| Opaque mount, LANG-84          | Partial           | Dynamic text and title holes render. Embedded badges keep their default pin state.                                                                         |
| Open heterogeneous collections | Pass with fixture | A seeded `Members<Attachment>` supplies three providers. The stock shell preserves all three bindings across identifier refreshes with the picker mounted. |
| Dynamic verb dispatch, LANG-85 | Pass              | Chat calls `item.toggle()`. Both subscribers see each provider change live. The peer reloads and unpins.                                                   |
| Room manager and placement     | Partial           | The open catalog verifies. Chrome exercises fixed group, direct and shared rooms and offer intent.                                                         |
| UI slots and wrapper patterns  | Partial           | Linked children render. A pattern-valued Editor slot fails.                                                                                                |
| CFC across kinds               | Partial           | D18 rejects a private count. Certified titles and writer policies verify. The public catalog does not establish general cross-provider confidentiality.    |

## Compiler and verifier results

V means every emitted executable verifies. The native runner uses
`commonfabric-compiler --compile`, checks the manifest hashes with
`verify_plan_with_imports`, installs all plans and then resolves concrete
providers independently of manifest order. Eight of eleven native probes verify,
one is an expected flow refusal and two require unsupported language features.
Refused sources emit no plan to verify.

| Source            | Native Rust                                                                  | TypeScript with D18                        |
| ----------------- | ---------------------------------------------------------------------------- | ------------------------------------------ |
| availability      | 1:1 PLAN-14 unsupported value type Available(String)                         | PLAN-61 stored union                       |
| capture           | V                                                                            | InvalidReferenceOrigin during verification |
| count             | V                                                                            | V                                          |
| dispatch          | V, one SendMember                                                            | V, one SendMember                          |
| flow              | 33:3 D18 refuses writing `cards` for did:key:alice into public `publicCount` | PLAN-80, V without D18                     |
| integrity         | V                                                                            | PLAN-31 title                              |
| list              | V, one MemberView                                                            | V, one MemberView                          |
| members           | V                                                                            | V                                          |
| mount             | V, one MemberView                                                            | V, one MemberView                          |
| slot              | 20:18 PLAN-4 use a statically resolved child pattern once per site           | LANG-55 unbound Editor                     |
| style             | V                                                                            | V                                          |
| open.tsx          | V, five plans                                                                | PLAN-31 title                              |
| catalog.tsx       | V, one plan with one MemberView and one SendMember                           | V                                          |
| pieces.tsx        | V, five plans                                                                | PLAN-31 instance.create_ref                |
| main.tsx          | V, nine plans, 89 flow sites, three MemberViews and one SendMember           | PLAN-31 instance.create_ref                |
| portable.tsx      | V, three plans                                                               | V, three plans                             |
| Unmodified survey | 65:5 unresolved intersection requires records or rows                        | V, three plans                             |

Each pair below is the resolved `member_view` view ID and `member_verb` handler
ID. All nine pairs resolve, including the adapter in `pieces.tsx` that only
renders its item. The concrete chat calls the verb.

| Provider | open.tsx                | pieces.tsx              | main.tsx                |
| -------- | ----------------------- | ----------------------- | ----------------------- |
| Note     | 1712522102 / 1477138154 | 3536467736 / 3613489308 | 3772420790 / 2015497392 |
| Poll     | 1712522102 / 1477138154 | 3536467736 / 3613489308 | 3772420790 / 2015497392 |
| LinkCard | 1712522102 / 1477138154 | 3536467736 / 3613489308 | 3772420790 / 2015497392 |

## Wave 30 browser fidelity

Chrome 159.0.8154.58 passes eight scenarios with two development signers, zero
console, page or socket errors and no unexpected disconnects. The native root is
`fc25024698ad87aed2e338f8432f597d561b37e3968b32426e10eead8f7f610d`. The browser
installs seven plans, comprising chat, three presentation children and three
independent provider roots.

| Behavior             | Browser evidence                                                                                                                                                                               | Limit                                                                                                                                                |
| -------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| Window and quotes    | `read` shows 30 of 31 roots, quotes the omitted first message, then expands one viewer to 31. `post` quotes the last root.                                                                     | Paging stops at 100. This measures the DOM window, not bounded server transfer.                                                                      |
| Threads              | `read` opens the root, its Poll and reply, then closes the drawer independently. `thread` adds a reply and changes the peer count from one to two.                                             | The drawer has a separate editor and no row action bar.                                                                                              |
| Reactions            | `react` toggles thumbs up across two signers sharing a display name, 0 → 1 → 2 → 1 → 0. The selected pill changes for its owner.                                                               | Two quick emoji choices.                                                                                                                             |
| Attached post        | `post` sends a quoted Note, verifies its second provider mount and content at the peer, edits, deletes and checks the retained byline and removed preview.                                     | One existing room card per post. No upload. A committed send clears its draft. A refusal keeps it.                                                   |
| Author and moderator | `lifecycle` posts, edits and ordinarily deletes as viewer two. Viewer one sees the author's name until owner removal. `obliterate` removes a live peer post directly.                          | Removal drops the body row and its visible attribution. A tombstone, time, thread links and moderator evidence remain. No claim of forensic erasure. |
| Rooms and offers     | `read` switches to a direct room and back. `offers` joins by reacting, offers the shared room and accepts as the recipient.                                                                    | The development catalog is readable in one space. Offers express intent and do not grant space access.                                               |
| Session separation   | `read` checks the unsent draft against the peer DOM, editor, initial frame and received frames.                                                                                                | A sample check for the generated string, not a general flow proof.                                                                                   |
| Presentation         | Chrome finds bold markup inside `cf-markdown`, an external anchor with target and opener protection, SVG paths, distinct own and peer bubble colors, a shadow and a CSS-variable button color. | Desktop flex layout, initial avatars and fixture timestamps. External navigation is not exercised.                                                   |

### Live provider state and shell delivery

- **Installation.** `members.rs` seeds the ordered public collection with
  occurrence IDs as handles.
  [The browser driver](../../../../runtime/row-client/integration/fabrichat-browser.ts)
  replays the compiler lock with a separate lineage per provider and registers
  its native plan and inputs. The stock shell generates all identifiers. The
  test checks the three instance and hash pairs on initial delivery and every
  identifier refresh. Installing the providers as imported children in the chat
  lineage leaves no independent target for a durable send. A pin then reports
  `Member call refused` and
  `Execution refused phase=event step=evaluate plan=78370232b198 view=3351049640 error=HostError`.
- **Pin.** Run `bash run.sh browser pin`. Each signer opens chat and a
  subscription to each provider via the stock instance selector. Click “Toggle
  pin” in chat. Both provider pages show “Pinned”, the peer reload retains it
  and the peer's chat click clears it on both pages. Both timelines count
  committed changes from zero to one to two. Both chats receive six identifier
  refreshes. The server's `member_delivery` tests separately cover committing
  both plans and rolling back on missing caller integrity.
- **Embedded state.** The same test logs the embedded label after the provider
  reload. It reads “Note”, “Poll” or “Link” while the provider page shows
  “Pinned”. The dynamic title and text holes use provider defaults in
  `Library::child` in `runtime/core/exec/src/client/slots.rs`. A chat receipt
  counts successful sends and does not report the provider's current state.
- **Identifier lifetime.** Wrap the picker in `s.editing === undefined` and run
  `bash run.sh browser lifecycle`. Editing drops the three bindings from the
  next identifier table (1,323 to 879 bytes) despite the navigation mounts. The
  client reports `Core ABI call failed` and disconnects. Filtering the picker to
  an empty room also triggers this in `read`. The fixture keeps the rows mounted
  and disables unavailable choices.

### Bound actions, writers and styling

All 17 chat handlers are bound and the root exports no verbs. The verifier
harness checks authorship and one authorized-writer clause on `bodies.text` with
two alternatives. `submit` (3353536371) posts and checks the author for edits
and ordinary deletion. `obliterate` (842718314) checks group ownership or
direct-room authorship, clears the same text field, removes the body and records
the moderator. The selected reaction exercises a dynamic cursor, border, box
shadow, transition, font family and theme variable. Chrome checks computed
values after selection.

## Reproduction

The [linked home demo](../profile/README.md) exercises two independent home
profiles. The standalone checks bind the same display name for both principals.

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
`verify_plan_with_imports`, and repeats the TS compilation with and without D18.
Expected negative probes print their diagnostics.

The browser stage invokes `build-browser.ts --compiler=rust` without invoking
the TS pattern compiler. The local packaging wrapper supplies the raw
browser-profile Wasm from the experiment's Cargo target directory. The Chrome
helper supplies `--use-mock-keychain --password-store=basic`. Temporary
databases, browser profiles and builds use `.work`. Each run removes its fixture
directories. Delete the generated `.work` directory after testing to reclaim the
compiler cache.
