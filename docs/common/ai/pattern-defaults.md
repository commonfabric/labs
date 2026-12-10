# Pattern Defaults

What a pattern does unless the person who asked for it said otherwise. An
author who is given no direction on a point follows the default here; one who is
given direction follows that instead.

Each default is stated once, here, with the document that owns its mechanics.
Skills, guides, and a host's own prompts point at this page and do not restate
it. A host may add narrower rules of its own on top (always drawing with
`cf-iframe`, say); it does not loosen these.

## The principle

A pattern's page is one of several ways in. Other patterns build on it, agents
drive it, a host shows it beside other things and tells people about it, and
several people use it at once. A pattern that works only for one person looking
at its page has closed the other ways in, and nothing later can open them from
outside.

The defaults below each open one. They are the cases met so far, not the whole
space: for a case this page does not name, ask which of those readers cannot
reach what the pattern does or what it holds, and open that.

## For other patterns

- **Reuse before writing.** Look for what exists first: the `primitive` and
  `exemplar` tiers in `patterns/index.md`, and the host's pattern index when it
  provides one. Compose those and write only the missing piece.
  [`pattern-development-guide.md`](pattern-development-guide.md#pattern-structure)
  covers both ways to import, and
  [`composition.md`](../patterns/composition.md) how instances connect.
- **Take only what is read.** An input type lists the fields the pattern reads,
  not the producer's whole output
  ([`composition.md`](../patterns/composition.md#keep-external-data-contracts-narrow)).
- **A pattern that stands alone is `<name>/main.tsx`, and every input has a
  default.** A file only other patterns build from is named for what it is. The
  `pattern-dev` skill (`skills/pattern-dev/SKILL.md`) says who reads the name
  and how to override it.

## For agents

- **Every move a person can make is a verb.** A verb is a top-level
  `Stream<Event>` on the result, made by binding a `handler()`
  ([`handler.md`](../concepts/handler.md#exporting-handlers-as-streams)), and
  named for the move. The page's own controls send the same verb, so the page
  and an agent cannot disagree about what a move does. A move reachable only
  through a click is one no agent can make.
- **Say what each verb and field is for, in a doc comment.** That sentence is
  what a caller reads before calling
  ([`prose-over-the-cli.md`](../verbs/prose-over-the-cli.md)).
- **Return `[FS]`.** It is what the pattern holds now, as Markdown, computed
  from state. Search, the filesystem view, and any host that finds a pattern by
  its content read this text and not the page
  (`docs/specs/fuse-filesystem/8-fs-projections.md`). Write what a person would
  search for: the names, dates, and places.

## For the host

A host is whatever shows the pattern to people: a loom, the shell. The runtime
reserves and types both keys below and reads neither; each is there for the
host ([`pattern.md`](../concepts/pattern.md#input-and-output-types)).

- **Offer the open moves under `[SUGGESTIONS]`.** One card per move that is
  open to whoever is looking, each card a cell of its own, with an act that
  sends one of the pattern's verbs. The host ranks the cards and draws them
  beside the piece. `Suggestion` in `base/api/index.ts` is a card's shape.
- **Report what members did under `[ACTIVITY]`**, in a pattern more than one
  person uses. The handler that performs a move others would want to hear about
  pushes a row: the pattern's words for the act and the time, never who acted.
  Type the rows `AuthoredByCurrentUser<Activity>` so the runtime records who.
  `Activity` in `base/api/index.ts` is a row's shape.

## For other people

- **Give every field a scope.** `PerSpace<>` for what everyone shares,
  `PerUser<>` for what follows one person, `PerSession<>` for what one open page
  holds. Transient UI state is `PerSession<>`. The `pattern-dev` skill has the
  test for choosing, and
  [`multi-user-patterns.md`](../patterns/multi-user-patterns.md) the rest.
- **A person is their profile, never a typed name.** Resolve the viewer with
  `wish({ query: "#profile" })`, keep the profile cell, draw it with
  `cf-profile-badge`, and compare people with `equals()`
  ([`multi-user-patterns.md`](../patterns/multi-user-patterns.md#presenting-identity)).
  This covers the people using the pattern. A person the data only mentions has
  no such reference; keep the name as the source gave it.
- **Show who is here when people are on the page together.** Pointers,
  selections, and a drag in flight go through a presence room, which stores
  nothing ([`iframe-pattern-guide.md`](iframe-pattern-guide.md#optional-presence)).
  A pattern people visit one at a time needs none.

## For the page itself

- **Draw with `cf-*` components first.** They carry the theme, the bindings,
  and the accessibility ([`COMPONENTS.md`](../components/COMPONENTS.md)). Use
  `cf-iframe` when the page needs its own drawing, an engine, or a presence
  room; the `pattern-iframe` skill (`skills/pattern-iframe/SKILL.md`) is the
  way in. The verbs, `[FS]`, and the rows above stay on the pattern either way:
  the guest sends the verbs.

## Checking a pattern against this page

Each default is a question a reviewer can answer from the source. Is there a
move with no verb? A verb with no doc comment? A result with no `[FS]`? A field
with no scope? A name someone typed? An unstated default that the pattern does
not follow is a finding; one the person asked to skip is not.
