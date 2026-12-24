# Bring the runtime in line with its layers

[Runtime layers](../development/runtime-layers.md) says which part of the runtime
decides what. This plan lists where the code and the specifications differ from
it, in the order in which to repair them. Numbers in parentheses refer to the
statements under "What always holds" in that document.

Each item says what a person notices, because that is how to tell whether it is
done. Remove an item when it lands. An item of step 2 that changes what a label
decides needs its ruling in the CFC specification first. The last section lists
the rulings.

## Step 1: say what happened

**1.1 Reserve the reason `policy` for the kernel (11).** The server uses
`ReasonClass::Policy` on about 160 lines, for ended sessions, missing roles,
missing settings, unsupported combinations and internal errors. The shell turns
each of them into "This action is not allowed by the space's policy."
(`refusalMessage` in `runtime/lib-shell/src/row/mount.ts`). Only the kernel's
result may construct the reason, and it carries which value and which readers.
Add classes for an ended session and for "not supported yet", and pass the inner
reason through when one handler calls another. Do not write messages for a line
that a later step removes. *A person notices:* "You were signed out" or "Enter a
title" where they now read about a policy.

**1.2 A value withholds only itself (3).** One value that a view may not read, or
one refusal that arrives while a page opens, replaces the page by "Pattern
subscription refused" (`runtime/client/src/driver/engine.ts`). *A person notices:*
the page stays, and one place on it says that something is not shown to them.

## Step 2: complete the labels

**2.1 A space's label is a label (4).** Data of a space is stored without a
label, and the empty label also means public. Several places outside the kernel
tell the two apart, and a value that leaves its space receives a list of the
members at that moment. Give the kernel an atom for "members of this space", keep
the short form at rest, and look membership up when somebody reads. The items
below write labels for values that have none, so this comes first. *A person
notices:* somebody who joins the family can open what the family copied
elsewhere, and somebody who leaves cannot.

**2.2 Event arguments carry labels (2).** `EventMessage` in
`runtime/core/protocol/src/protocol.rs` has no label. The server treats every
argument as written by the person and public. A private value can therefore reach
a public field through a click argument. To compensate, component properties
accept only public data, private text can be edited only in some fields, and guest
frames receive only public data. Take the label of an argument from the view that
the server delivered, and what a frame returns from everything that the frame was
given. Remove the three rules in the same change. *A person notices:* their own
private text appears in every component.

**2.3 A press releases what it shows (5).** A press on a trusted control arrives
with verified evidence, and today it only authorizes a writer. Add the declared
one-time release that
[specs#158](https://github.com/commonfabric/specs/pull/158) describes. It needs
2.2. *A person notices:* "Post" publishes a private draft with one press.

**2.4 A field that declares no readers stores any value (3).** The write is
refused today, and with it the whole event, because all writes of one event share
one joined label. Give each write its own label: the label of the value, joined
with the label of what decided whether and where it is written, taken from the
plan and equal on every branch. Keep the refusal for a field that declares its
readers. This needs 1.2 and 2.1. *A person notices:* they can add an item with a
private price to a list that they share.

**2.5 Passing on keeps the author (2, 7).** A copy made by a person's own event,
a list read from another instance, and `min`, `max` and `distinct` lose who wrote
a value. Make "passed on" and "computed" the only two operations, with one
implementation each. *A person notices:* a pinned message still says who wrote
it.

**2.6 One function for the label of a read, one for a write (1).** There are
about twelve of the first and three of the second, and they differ in details.

## Step 3: agents

Item 3.1 depends on nothing in steps 1 and 2 and can start at once.

**3.1 An agent's session is the person's session with a narrower scope (8).**
`unrestricted()` in `runtime/core/server/src/session/chain.rs` and tests of
`acts_for` refuse pages, controls, composed instances, wishes and pattern source
to an agent. Apply the delegation's spaces, role, verbs and read limit once, where
the session's access is computed, and make the read limit part of the reader's
clearance. Then remove the other tests. Two facts about the session remain: whose
it is, and whether the person sent the event. *A person notices:* their agent can
use the page they are looking at.

**3.2 A trusted control can give a command (6, 7).** Text that a control shows
and a person confirms by pressing receives the evidence that CFC calls
`PromptSlotBound`. The runtime attaches it, and a request row cannot state it for
itself. The harness accepts that evidence and needs no list of surfaces. The
worker supplies no such evidence today, so an agent that a pattern starts cannot
act on the text as a command. *A person notices:* pressing "Ask" gets the work
done.

**3.3 Require evidence for acts that go out, not for work inside (9).** Inside
the fabric the labels and the declared writers of a field decide. An act that
changes something outside needs evidence that names it.

**3.4 The caller states a limit for the result, or none (2, 10).** Remove the
ceilings, reader names and site lists from the harness configuration. What a run
writes carries the limits of what it read, not the limit that its session stated.

**3.5 Services state what they guarantee (10).** The `sinks` entries of
`server.json` bind a service to a space, a plan hash and a list of readers.
Replace them by one entry for each service of a deployment, with address,
credential, limits and guarantees. A model service may receive a value unless the
value's label asks for a guarantee that the entry does not state. *A person
notices:* a model call works in every space, and still works after the pattern is
updated.

## Step 4: one path, wherever the data is

**4.1 One way to run an event (12).** The server has two implementations, chosen
by a list of conditions in `runtime/core/server/src/engine.rs`, and they support
different programs. One of them refuses a handler that changes a value of the tab.
Keep one, and give it everything that either supports. *A person notices:* "Done"
works in a pattern that is embedded as it does when the pattern is opened alone.

**4.2 A role belongs to a write, not to a handler (check 3).** `page_role` in
`runtime/core/server/src/directory/application/event.rs` requires a writer for
every handler that a pattern does not export. *A person notices:* somebody who may
only read a list can still unfold it.

**4.3 One step that resolves the inputs of a person (12).** Pages, parts of
pages, handlers, calls, files and rehearsal branches each find profiles, homes and
referenced instances with their own code. A space's front page is treated
differently from other instances. Make it one function, and the front page an
ordinary instance.

**4.4 Calls, reads and files between spaces and servers (4, 12).** Calls into
another space fail, handlers may not read an instance on another server, a role on
another server is always reduced to reading, and a file cannot be stored in
another space. Build what is missing. It includes several calls in one handler, a
call together with a write, calls from rules, references and files as arguments,
and verbs that have effects. When servers forward the evidence of a person's
session, it has to name the receiving server and expire. Without that, a server
could keep it and go on reading as that person.

**4.5 Embedding combines templates (12).** Replace `cf-inline-space` and its
separate mount with an ordinary reference in the template.

## Step 5: patterns draw what people see

**5.1 Approvals are a pattern (6).** The shell finds the proposals pattern by its
lineage and draws the decision as JSON. The server recognizes the pattern and the
agent queue by hash. Give the pattern its own trusted controls, let Home show the
control of the pattern that the act belongs to, and remove the special cases.

**5.2 Membership is changed by a trusted control in a pattern (6).** A second kind
of evidence, which only the shell can produce, protects inviting, removing and
creating. Accept the ordinary evidence. The act takes the person, the role and the
space from what the control displayed. Move the sidebar's lists of spaces,
invitations and personas to Home.

**5.3 Remove operator switches that change what labels mean (10).** These are
`require_plan_endorsement`, `endorsed_plans`, `reviewed_actions`,
`outcome_policies`, `skip_for_integrity`, `record_delegate_authors`,
`release_by_gesture` and `sender_role`.

**5.4 Pattern source is a value with a label (4).** Three different rules decide
who reads source today.

**5.5 `sender` becomes a declaration (check 3).** A verb that is open to everyone,
with rows that the author and the owners can read, needs no role of its own and no
owner as a special reader.

## Step 6: remove repeated work

- `Release::rows` in `runtime/core/exec/src/client/release.rs` evaluates delivered
  views again, over all rows. Make it a test.
- Keep one protocol between servers. `runtime/core/server/src/peers/` has entry
  points that nothing calls.
- Provide the four places of step 10 in the guide as one test helper.

## Specifications

Under `docs/specs/compiled-row-runtime/`, mark each numbered requirement as one of
three kinds: what a label means, infrastructure, or format. The first kind belongs
in the CFC specification.

The CFC specification needs rulings on these points:

- A declared control in a pattern's own template is a trusted surface. It can give
  a command (§18.3.1), release (§6.7.3, §6.4.2.1) and share (§13.4.3), and a
  deployment cannot require an endorsement for it.
- A field that declares no readers has the label of its space (§3.6.1), and a value
  in it keeps its own limits. The specification joins the limits of the field and
  of the value (§8.12.4) and tightens the field for good (§8.12.5).
- `PerUser` and `PerSession` add no label.
- A person's typed command can name an outward act beyond the scopes of browsing
  (§13.13.19.7).
