# What a person passes on keeps its label, and a press releases what it showed

A person's own private text appears in every component. A click, a draft or an
embedded frame does not make it public. When the person presses "Post" on a
control that shows the draft, the draft reaches the readers of the list, once,
with no second question. This carries out statements 2, 5, 6 and 7 and check 4
of the guide, for events.

**Decided by the owner:**

- A declared control in a pattern's own template releases with one press, also
  in a pattern that nobody reviewed (specs#158).
- Any person whom a clause names can lift it, and any member of X the clause
  "members of space X".
- Typed text has no limit of its own. Pasted text counts as typed, because
  nobody can tell the difference. Text that code moves keeps its label.
- A guest frame gets private data in every browser.

**Assumes:**

- A press also releases that the control was shown, when the limits of that
  condition are limits of a disclosed value. If a press should release any
  condition that the presser holds, drop the restriction. If none, a button that
  exists only while there is a draft cannot post.
- The audience is part of the signed record. No control has to show it, and `cf`
  tells the author when no part of the control names it. Otherwise that notice
  becomes an error.

## Today

Paths are in `runtime/core/` unless they start with `client/` or `ui/`, which
are in `runtime/`.

`arguments` in `exec/src/client/prediction.rs` builds the arguments of an event
in the browser's core, where columns, constants and handles have their real
label. `event_message` in `abi/src/browser/mod.rs` writes only the values:
`EventMessage` (`protocol/src/protocol.rs`) and the signed `Event`
(`protocol/src/interaction.rs`) have no place for a label. The server decodes
arguments (`Core::pending_arguments`) and tab fields (`Core::session_inputs`)
with one label for everything: `supplied_label`, "written by the sender, no
limit", or none.

| Consequence | Where |
| --- | --- |
| A private value in a click argument, or in a tab field that declares no readers, is public on the server | `Execution::prepare` in `server/src/directory/application/event.rs`, and the other callers that change 5 lists |
| Somebody else's text, passed through a click, is stored as written by the person who clicked | the same |
| Showing a control only if a private value is true reveals the value through the event | the same. `Evaluator::trigger` exists for rules and calls, and is not set for a press |
| A value that the server wrote into a tab field is returned to the browser only if the field declares the same limits | `session_values` in `exec/src/client/session.rs` |

**The reviewed path already has real labels.** `verify_gesture`
(`server/src/directory/gesture.rs`) compares the signed digests with the
server's own, and refuses a session that acts for somebody. `review_action`
(`server/src/directory/application/windows.rs`) evaluates the view again, and
the server's `captures` replace the sent arguments. A press on "Post" with a
private draft is therefore refused today: the evidence is valid, and nothing
releases. Nothing checks that the person could see the control.

**Four rules compensate:**

| Rule | Applied by |
| --- | --- |
| 1. Component properties take public data only, with a list of exceptions | `DRAWN` and `viewer_property` (`verify/src/plan/viewer.rs`), `Target::display` (`exec/src/render/targets.rs`), `sink_at` (`exec/src/cfc/sinks.rs`), `restricted` and `display_only` (`exec/src/client/views.rs`), `takes_public_data` (`compiler/src/lower/data.rs`) |
| 2. Private text can be edited only if the handler writes that one field | `TextEditor` (`verify/src/plan/editors.rs`), `bound_text` (`exec/src/render/targets.rs`), `blank_control` (`compiler/src/lower/mod.rs`) |
| 3. A guest frame gets public data only | `Target::default()` for its holes (`exec/src/render/targets.rs`), `Guest::can_write` in `prediction.rs`, the type `Public` in `client/src/guest/compiled.ts` |
| 4. A call into another space adds the label of the space if the page _could_ have sent stored data | `exec/src/across/page.rs`. Its 2,405 lines repeat the evaluator's rules on the plan alone, and cannot know which row was pressed |

## Target

**The session states limits. The server decides who wrote a value and whether a
person pressed.** Beside each argument field and each tab field, an event
carries:

```text
struct Provenance {
    typed: bool,            // this person entered every part of it
    limits: Vec<Clause>,    // as delivered to this session, atoms redacted
    from: Option<FieldId>,  // an unchanged column of the row of the control
}
```

- `typed`: the limits, written by the sender, and the mark `cf:direct-event` of
  plan 4. A session that acts for somebody never sends `typed`. Its harness
  states the limits of the whole conversation for every value, also for one that
  it releases (plan 8, change 9), and the server adds `AuthoredFor`. The server
  ignores `typed` from such a session, because a model chose the value.
- `from`: the browser names a column that has another author. The server checks
  from the plan that the event binding lists it (`EventArgument::Column`) or
  that it fills the text field, reads it with `review_action`, and takes its
  whole label if the value is equal. If not, the value has no author.
- Anything else: the limits, and no author.

A person whose browser states fewer limits, or marks a copied text as typed,
gains only what they could do by typing the value again: only a value that the
person may read reaches their browser. A stated clause that the server never
delivered is kept as a limit, and is no reason to refuse.

If the server derived every label itself, no `limits` would be needed, but it
would compose the whole view for each event (`execution().composed` in
`review_action`). Change 1 measures both with 2,000 rows. If the send benchmark
shows no difference, a mounted page does not state limits.

| Way in | Provenance |
| --- | --- |
| Text field, two-way binding (`prepare_setter`), collaborative text (`EDIT`) | The limits of every value that the field was given since it was created. Unedited text is passed on with the label that it was given, author included, through `from`. Edited text is `typed` if each given value was empty or this person's own, that is, with the mark. Otherwise it has no author |
| Paste, a chosen file | `typed` |
| Filled in by the browser | `typed`. The browser fills no field that the person cannot see: `cf-input` (`ui/src/v2/components/cf-input/row.ts`) sets `autocomplete="off"` unless the pattern sets it on a visible field |
| Payload of a component | The limits of every property of that element and of every element inside it, and for a drop of the dragged element. No author |
| Handle | `from`: `arguments` already finds its row or field |
| Guest frame, also the row that it chose (`GuestRow`) | The limits of everything delivered to the frame since it was made. No author, no press |
| `presence` | No change. An entry already states the label that the browser's core derived (LABEL-106) |

**That an event happened** has the limits of the row's existence and of the
conditions around the control. The session states them in the same form, and the
server sets `Evaluator::trigger`.

**One release in the kernel**, in the new file `kernel/src/release.rs`:

```text
fn release(label: &Label, person: &Presser, audience: &[Clause])
    -> Label
```

Each clause for which `may_lift(person, clause)` is true becomes "that clause,
or the audience". It is true if an alternative names the presser, or a space of
which they are a member. All other clauses stay, for example an expiry or
somebody else's limit. The value is then stored, a reader who may not read it
sees the reason in its place (plan 1), and the receipt tells the person who
pressed that not everybody can read it.

**The declaration** wraps the receiving field:

```text
comments: ReleasedByAction<Comment[], typeof post, "Post", "Room">;
```

`post` calls `comments.push({ text })`, and the button has
`data-ui-action="Post"` and `discloses={[draft]}`. The type implies
`TrustedActionWrite` with the same parameters, which already accepts lists. An
optional fifth parameter is the evidence of `TrustedActionWriteWithIntegrity`.
`InterfaceDef::releases` is a set of (handler, action, field), and every
disclosed argument of that action is released. The audience is what the field
declares, or the members of its space.

**What no longer exists:** the four rules, and `release_by_gesture`.

## Changes

The release comes before events keep labels (5), and patterns are converted to
it in between. Otherwise composers store posts that nobody else can read.

| Change | Needs | Lines | Removed | Tests | A person notices |
| --- | --- | --- | --- | --- | --- |
| 1. Carry provenance | nothing | +900, −50 | nothing | Round trips in `server/tests/protocol.rs`. A debug assertion that a reviewed event's provenance equals `captures`, if both have the same delivery number | nothing |
| 2. The kernel's release | specs#157, specs#158, change 1 of plan 2 | +250 | nothing | The cases of both, beside `release.rs` | nothing |
| 3. A press counts only if the person could see it | nothing | +550, −20 | nothing | In the browser (`client/integration/trusted.browser.test.ts`): an overlay, one with `pointer-events: none`, one over a part of `cf-access` only, zero opacity, a clipped parent, a control half out of view; a value or row order that changes 100 ms and 600 ms before the press; a list with ten updates a second; "👍" pressed twice in 200 ms; "Next" replaced by "Share" between two presses; typing followed by Enter; each also with the keyboard, and a click without a pointer; the description in the accessibility tree | A covered button says why it does nothing |
| 4. Declare and use the release | 2 and 3. The tests in another space follow change 2 of plan 2, the embedded ones change 1 of plan 12 | +1,300, −250 | The setting `release_by_gesture`: `server/src/directory/create.rs`, `server/src/launch.rs`, `workloads/chat-extensions/tests.rs`, `client/test/chat-extensions/` | `server/tests/gesture_delivery.rs`, `compiler/tests/lowering.rs`: each row under [Risks](#risks), with `push`, with evidence, and with the control and its list in the same space, in another space and on another server. In the last two, the page embeds the control of the other pattern | "Post" publishes a private draft with one press |
| 5. Use provenance, and remove rules 1 and 2 | 1, 4, change 2 of plan 14, and in this order changes 1 and 2 of plan 4 and change 5 of plan 2. Change 3 of plan 4 follows | +670, −900 | What applies rules 1 and 2 (see [Today](#today)), and `drawn_properties`. `TextEditor` stays only to restore the cursor and the edit | With two people, in `server/tests/engine_verb_routing.rs`, `exec/tests/execution/row_events.rs` and `session_draft.rs`: private text in `cf-select`, `cf-textarea` and a chart; the same text passed by a click into an open field, which the other person cannot read; Ben's text in a field, whose argument names Ben if Ana sends it unedited, and nobody if Ana edits it; a button that exists only if a private value is true; an agent that sends `typed` | Private text is no longer blank in a menu, a form or a chart |
| 6. Remove the page analysis | 5 | +60, −4,000 | `across/page.rs` with `Inputs`, `exec/tests/call_pages.rs`, `Given` and `Reads` in `event/calls.rs`. Change 4 of plan 2 has removed `returned` and `holds` there | The existing calls into another space give the same readers | nothing |
| 7. Guest frames | 5 | +400, −450 | `Guest::can_write` and the `RULING-PENDING(LABEL-92)` of `GuestRow` in `prediction.rs`, `client/src/trusted/guest.ts`, `guest_can_write`, `Public` | `guest.test.ts`. `t-client-16.browser.test.ts` with a private input that comes back in an event, and in Chrome with a host name that is not looked up | Games and charts show their own data |
| 8. A release through a call | Later. 4, 6, change 4a of plan 5 | +300, −20 | The refusal of a reviewed call into another space (`plain` in `outgoing`) | As 4, with a verb of another instance | "Post" works from a separate composer |
| 10. A press confirms a value that the page predicted | labs#11184 | +250, −30 | nothing | In the browser, with a server whose answers wait (`client/integration/live-review.ts`): a rename and a press before its answer; the same for a row that the person just added; Enter directly after the last letter, with the typed text as disclosed value. Refused: Ben renames the list in between; the server refuses the rename; the server stores another text than the page predicted. In `server/tests/gesture_delivery.rs`: a value that the evidence calls predicted and that is not stored; an agent that sends such evidence | "Share 'Trip'" works right after the rename |

Change 5 comes late in the whole sequence. Before change 5 of plan 2, which
needs plan 1 and changes 1 and 2 of plan 4, one private argument refuses the
whole event. Change 3 of plan 4 and change 6 of plan 6 follow it. If change 7 of
plan 5 lands first, `exec_core.rs` drops out.

1. **Carry provenance.** Extend `event_message`, `EventMessage`, `Event`,
   `SubscribeMessage.session_values` (the fields of a tab after a lost
   connection), the codecs in `client/src/protocol/`,
   `client/src/trusted/interaction.ts`, the native client (`calls.rs` and
   `journal.rs` in `runtime/core/client/src/`), refresh messages and text edits.
   An event names its template, node and delivery number. The harness calls
   verbs in `execute` in `harness/fabric/src/events.rs`, through `call_pinned`,
   with JSON and no label. Add the clauses of `CallContext::conversation` as the
   `limits` of every value. `Verified` in `server/src/session/chain.rs` keeps
   the original of every atom that `redact` replaced. When plan 2 adds
   `Space(S)`, `redact` leaves it for a reader of S, because an agent carries it
   to other servers. An event that names a delivery and an atom from before a
   restart gets the reason "The page changed while you pressed". The server
   decodes and logs provenance, with a class for each value, and does not use it
   yet.
2. **The kernel's release.** `release` and `may_lift`, with the rule of
   specs#157 for several alternatives. No caller.
3. **A press counts only if the person could see it.**
   `client/src/render/review-press.ts` tests every trusted control at pointer
   down, at key down, and at a click without either, which is how a screen
   reader presses. `ReviewPresses.bind` gets the test from the renderer. A
   failed test gives no evidence, and the page says why.
   - _Inside the pressed control_ all drawn text, each disclosed value and each
     component that names an act (`cf-access` of plan 10) is in the viewport,
     not clipped, not transparent, at least 8 pixels high and not covered. If it
     is only scrolled away, the page scrolls it into view and asks for another
     press. For a form, the pressed control is its button or the field in which
     Enter was pressed. Of text taller than the viewport, the part that fits is
     enough. Undisclosed text may end in an ellipsis.
   - _A disclosed value outside of the control_ has a size, is not transparent
     and not covered. It may be scrolled out of view.
   - _Covered_ is decided with `elementsFromPoint` on a grid over each text. It
     skips elements with `pointer-events: none`, which patterns cannot set but
     library components do, so the test makes them count. All parts of a page
     are in one document, so an outer pattern's element over a part's control is
     found. The evidence names the subscription of that part (plan 12, change
     1).
   - _Unchanged for 500 ms:_ the control did not appear, no disclosed value and
     no component that names an act changed, no transition of opacity or size
     that a template set ended around them, and a pointer press meets the
     control that was at this point before, unless the person scrolled. A person
     needs about 250 ms to react to a change, and longer to read it. 500 ms is
     also the usual limit of a double press, so its second half cannot confirm
     what its first half brought up. Otherwise: "The page changed while you
     pressed. Look again and press once more." This replaces the text of
     `changedReview`. The second half of a double press is dropped without a
     message.
   - _What still works:_ other rows may change at any time. Undisclosed text in
     the control may change too, such as the count in "👍 3": it is the pattern's
     word, and a hostile pattern could have written it from the start. So a fast
     second press on "👍" counts. Text that this person typed (it has the mark)
     may change up to the press, so Enter works right after the last letter.
   - _Screen reader:_ the renderer adds the disclosed values and act components
     inside the control to its description (`aria-describedby`), because an
     `aria-label` of the pattern would hide them.
   - _Not found:_ text in the color of its background. `cf-access` has fixed
     colors.
4. **Declare and use the release.** _Compiler:_ the type,
   `InterfaceDef::releases`, and an error if a released argument is not a
   displayed value or typed input, which the verifier checks too. _Evidence:_
   the audience joins the bindings of `discloses_digest`, and `signed_slice`
   compares it. _Server:_ in `prepare`, after `captures` replace the arguments,
   apply `release` to each disclosed argument, and to `trigger` if each of its
   clauses is a clause of a disclosed value. All other reads keep their labels,
   and the ordinary write check follows. Until change 5 of plan 2, `commit` in
   both copies of the machine also joins the label of each value that a write
   replaces (`previous_field_label`). For a disclosed field that still has the
   displayed value, use the released label there. Without that, a handler that
   posts a draft and clears it would be refused if the draft was filled from
   another private field. The browser predicts with the same function. In
   `cf test`, `.presses()` releases and `.sends()` does not.
   _Converted:_ the composers under `patterns/`,
   `patterns/examples/cfc-staged-publish` and
   `docs/common/patterns/compiled.md`.
5. **Use provenance, and remove rules 1 and 2.** Merge it on the same day as the
   change of plan 2 that gives each write its own label: until then, a click
   that passes a private value of a shared row stores it with no limit, as
   today, and more rows would hold such values. Test also that a handler which
   receives `isRefused(price)` can store it only for this person (plan 1). One
   label per value in `pending_arguments` and `session_inputs`. Their callers
   are in `event.rs`, `event/calls.rs`, `exec_core.rs`, `resolve/session.rs`,
   `application/bindings.rs` (`checked_controls`) and
   `workloads/src/pattern_test/execution.rs`. `resume_fields`
   (`exec/src/client/mod.rs`) sends values with limits too, in place of
   forgetting them. Set `trigger`. Return every tab value with its limits. A
   private argument must not decide by its size whether the event runs. So the
   arguments that are typed or carry limits share equally what the other
   arguments, provenance, evidence and the signed proof leave of an event's 9
   MiB (`event-bytes`). The share depends on no size that is typed or private.
   For an argument that is not `typed` and is larger than its share, the
   browser's core sends its provenance and a mark, and the server puts
   `Value::Reason(Limit)` with the argument's label in its place. A handler that
   only stores the argument stores the reason. One that computes with it fails
   as change 5 of plan 2 says, on every branch alike. Typed text above its share
   is refused with `limit` before it is sent, because the person who typed it
   may know its size. The server applies the same shares. Change 2 of plan 14
   lands first, so avatars, link previews and pictures in Markdown need no rule.
   Keep the public-only rule for two properties, each until the change that
   replaces it: the `href` of an outside link (plan 14, change 3), and the
   position and markers of `cf-map` (plan 14, change 4).
6. **Remove the page analysis.** `outgoing` in `event/calls.rs` packs the labels
   that the values have. `receivers` stays: it finds the target of a call.
7. **Guest frames.** The host keeps one label per frame (CLIENT-75, LABEL-107),
   and the core uses it for everything from the frame. _Then_, in a separate
   commit, give frames labeled data in every browser, and send the response
   header `Connection-Allowlist: ()` with `/.guest`. The header closes the one
   way out that is left in Chrome: a guest can make the browser look up a host
   name that it chose (module 09, "Open questions"). Chrome has it since version
   152, according to its announcement. The test in Chrome shows whether it works
   for a `srcdoc` frame inside the holder. WebKit has nothing equivalent, so
   there this way stays open until change 9.
8. **Later: a release through a call.** When a pattern has a separate composer
   that needs it. If `post` passes the text to a verb of another instance, the
   parameter of the verb carries `ReleasedByAction`, and the audience is the
   members of that instance's space. The release happens before `outgoing` packs
   the argument, so no evidence travels, and the called pattern checks its own
   fields.
9. **Later: no lookup in WebKit.** Two ways are known there: an element `<link
   rel="preconnect">`, and a press on a link with `target="_blank"`. The host
   already begins the guest's script with a statement of its own, which removes
   WebRTC. The same statement could refuse to create `link`, and links and
   frames that lead outside, also through text that is parsed as HTML
   (`require-trusted-types-for 'script'`, if the WebKit in use enforces it). A
   guest draws on a canvas and needs none of them. Nobody has tested this. Try
   to get around it from a guest before it lands. If that works, the alternative
   is a guest that runs in a worker with an `OffscreenCanvas` and has no
   document.
10. **A press confirms a value that the page predicted.** Ana renames a list and
    presses "Share 'Trip'" at once. The page shows the new name before the
    server answers. The evidence of a press rests on the last delivery, which
    still has the old name. For a press with a pointer or the space bar, the
    browser then gives no evidence (`bindings` with `confirmed` in
    `client/src/trusted/interaction.ts`). For the others it signs the new name
    with the labels of that delivery, and the server refuses it (`signed_slice`
    in `server/src/directory/gesture.rs`). Probably the rename changed the label
    of the name. So the press fails for one round trip, although Ana chose the
    name.
    - _First,_ a server test that prints the signed and the stored label of such
      a press shows whether the label is the only difference.
    - _Browser:_ the evidence states the value that the page shows, and marks it
      if a pending event of this page wrote it. The press depends on that event,
      as any event does that read what it wrote (CLIENT-44). A row that the
      person just added is named by the event that creates it (CLIENT-46). A
      `provisional` change of another person (CLIENT-114) is no such value.
      As today, a change of a disclosed value cancels a press that has begun,
      also if the old value returns (CLIENT-65). The server's answer to the
      pending event does not cancel it if the value stays the same. That answer
      can change the label, and it often arrives while the button is down.
    - _Server:_ it decides the press after the events on which it depends. It
      compares a marked value with the one that is stored then, and takes the
      label and the provenance from its own rows, because the browser cannot
      know them. The template, the control and every other disclosed value are
      compared with the delivery, as today. If a value differs, the press is
      refused as today.
    - _The 500 ms stay_ for a value that an act of the person changed and that
      they did not type. Otherwise the second half of a double press on "Next"
      could confirm the amount that its first half brought up. Text that the
      person typed on this page needs no wait, also after a handler stored it.
    - _Order:_ before 4, if possible. A draft that was typed just now is such a
      value.

## Stored data and running clients

- Stored rows: nothing. Nothing records which values lost their limits.
- Event log: entries without provenance replay as they do now.
- Plans: `releases` is a new optional part. Plans without it keep their hash.
- Open pages: a page loaded before 1 has to reload.

## Cost

- Per event: two bytes for a value without limits, about 40 for each clause, and
  one evaluation of the view for an unchanged value of another author. Per
  session: one map entry for each redacted atom.
- A call into another space no longer walks the plan, up to 1,000,000 steps.
- Measure bytes and CPU per event with the send and create benchmarks, and the
  browser's core with `check-wasm-size.sh`.

## Risks

| Attack or failure | What happens |
| --- | --- |
| A control says "Next" and releases a note | The person sees the note in the control, and the press releases it. The words on a control are the pattern's (open problem in specs#158, §14.3.13) |
| A hostile guest looks up `<private number>.example.com` | Chrome refuses it after change 7. In Safari it works, and tells small amounts to whoever serves the name, until change 9 |
| The control releases something else than it shows | Not possible: the argument is the displayed column, read by the server. An argument from an enclosing row that is not displayed keeps its label |
| A "Like" button exists only if a private value is true, and does not show the value | `trigger` keeps its limits, and so does what the press writes |
| A hidden value chooses which text or which of two controls is shown | A press can reveal it if a disclosed value has the same limits: one bit for a choice of control, more if the text holds invisible characters. Open in the specification |
| The same evidence is sent twice | The claim is consumed with the first commit. A retry of the same event returns its outcome |
| The draft or the audience changes before the press | The digest differs. "The page changed while you pressed. Look again and press once more." |
| A rule or a guest sends the event | No press. The arguments keep their labels, and the released field does not take them. The same holds for an agent, unless its event has a statement (plan 8, change 9) |
| The page predicts another value than the server stores | The server compares both. If they differ, the press is refused (change 10) |
| The plan changes between display and press | `PlanChanged`. The audience comes from the plan that drew the control |
| The control exists only while there is a draft | The condition has the limits of the draft, which is disclosed, so the press releases it too |
| The draft was filled from another private field, and the handler posts it and clears it | Both writes are stored, because the release also covers the label of the replaced draft (change 4). The other private field keeps its value and its limits |
| The handler also writes a second private value that the control did not show | The press does not release the second value. The event is refused, and nothing is stored. From change 5 of plan 2 on, a field that declares no readers stores the second value with its own limits |
| The handler also writes a note that was released to a few people into a field that more people read | The event is refused, and nothing is stored. From change 5 of plan 2 on, a field that declares no readers stores the note, and only those few and the person who pressed can read it there |
| The control shows a value that another instance exports | The press releases it as it releases a field, with the label that its own instance gave it. A clause that the person may not lift stays |
| Existing patterns relied on lost labels | Run `bin/cf test patterns/` before and after 5, and compare the labels of written rows |

## Specification

- CLIENT-53, 54, 67, 75, LABEL-105 and 107, VERIFY-6: arguments and tab fields
  have the label of what they were made from. CLIENT-76: a guest's values have
  no author. LANG-122: a released argument has to be displayed. Remove the
  public-only rules around CLIENT-62, and `release_by_gesture` from modules 08
  and 16.
- CFC: specs#157 and specs#158 need their rulings. specs#158 states the rule of
  `release` and `may_lift`, the audience of a field without readers, when a
  press releases that the control was shown, and that the evidence names the
  audience.
- CLIENT-51, 65 and 72, for change 10: a disclosed value may come from a pending
  event of the same page. CFC §6.3.1 needs the same (G in
  [plan 15](15-specification-and-cleanup.md)).
