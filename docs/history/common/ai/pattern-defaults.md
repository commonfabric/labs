---
status: historical
created: 2026-12-10
archived: 2026-12-19
reason: "Superseded by the compiled row runtime and its authoring tools."
---

# Pattern Defaults

What a pattern does unless the request for it said otherwise. An author given
no direction on a point follows the default here; direction from the person, or
from a host's own build instructions, replaces it.

Each default is stated once, on this page, beside the document that owns its
mechanics. Skills, guides, and a host's prompts point here and do not restate
it.

## The principle

A pattern's page is one of several ways in. Other patterns build on it, agents
drive it, a host shows it beside other things and tells people about it, and
several people use it at once. A pattern that works only for one person looking
at its page has closed the other ways in, and nothing later can open them from
outside.

Each default below opens one of them. They are seeds, not the whole space: for
a case this page does not name, ask which of those readers cannot reach what
the pattern does or what it holds, and open that.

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

## For agents

- **Every move a person can make is a verb.** A verb is a top-level
  `Stream<Event>` on the result, named for the move: an `action()`, or a bound
  `handler()` where the move takes an event or is shared
  ([`handler.md`](../concepts/handler.md#exporting-handlers-as-streams)). The
  page's own controls send the same verb, so the page and an agent cannot
  disagree about what a move does. A move reachable only through a click is one
  no agent can make.
- **Say what each verb and field is for, in a doc comment.** That sentence is
  what a caller reads before calling
  ([`prose-over-the-cli.md`](../verbs/prose-over-the-cli.md)).
- **Return `[FS]`** when the pattern holds something: a document, a list, a
  schedule, a board. It is that content as Markdown, computed from state. The
  filesystem view, and a host that finds a pattern by what it holds, read this
  text and not the page (`docs/specs/fuse-filesystem/8-fs-projections.md`).
  Write what a person would look for: the names, dates, and places.

## For the host

A host is whatever places the pattern in front of people, such as a loom. The
runtime reserves and types the two keys below and reads neither. They are
there for a host to read
([`pattern.md`](../concepts/pattern.md#input-and-output-types)), and which
hosts read them is each host's to document.

- **Offer the open moves under `[SUGGESTIONS]`.** A card is a move worth
  putting in front of someone now, usually with an act that sends one of the
  pattern's verbs. Each card is a cell of its own, which decides how the list
  is built: the comment on `Suggestion` in `base/api/index.ts` says how, and is
  a card's shape.
- **Report what members did under `[ACTIVITY]`**, when more than one person
  uses the pattern. The handler that performs a move others would want to hear
  about pushes a row: the pattern's words for the act and the time, never who
  acted. The runtime records who, on a row whose type names the handlers that
  write it
  ([`multi-user-patterns.md`](../patterns/multi-user-patterns.md#ownership-and-authorship));
  `Activity` in `base/api/index.ts` is a row's shape, and
  `patterns/apps/shared-note/main.tsx` types and writes such rows.
- **A pattern that stands alone is `<name>/main.tsx`, and every input has a
  default.** That is how it comes to be offered to someone choosing what to
  place: an entry with a required input and no default is kept as a part,
  whatever it is named. A file only other patterns build from is named for what
  it is. The
  `pattern-dev` skill (`skills/pattern-dev/SKILL.md`) says who reads the name
  and how to override it.

## For other people

These apply when more than one person uses the pattern, or when it shows
anything about the person using it.

- **Decide each field's scope.** What everyone shares is `PerSpace<>`, what
  follows one person is `PerUser<>`, and what one open page holds is
  `PerSession<>`, which is where transient UI state goes. The `pattern-dev`
  skill has the test for choosing and what an unwrapped field inherits, and
  [`multi-user-patterns.md`](../patterns/multi-user-patterns.md) the rest.
- **A person is their profile, never a typed name.** Resolve the viewer with
  `wish({ query: "#profile" })`, keep the profile cell, draw it with
  `cf-profile-badge`, and compare people with `equals()`
  ([`multi-user-patterns.md`](../patterns/multi-user-patterns.md#presenting-identity)).
  This covers the people using the pattern. A person the data only mentions has
  no such reference; keep the name as the source gave it.
- **Show who is here when people are on the page together.** A bound
  `cf-code-editor` shows the other carets by itself
  ([`collaborative-fields.md`](../../features/collaborative-fields.md)).
  Pointers, selections, and drags of the pattern's own go through a presence
  room, which stores nothing and is reached through `cf-iframe`
  ([`iframe-pattern-guide.md`](iframe-pattern-guide.md#optional-presence)).
  A pattern people visit one at a time needs neither.

## For the page itself

- **Draw with `cf-*` components first.** They carry the theme and the
  bindings ([`COMPONENTS.md`](../../../common/components/COMPONENTS.md)). Use
  `cf-iframe` when the page needs its own drawing, an engine, or a presence
  room; the `pattern-iframe` skill (`skills/pattern-iframe/SKILL.md`) is the
  way in. The verbs, `[FS]`, and the rows above stay on the pattern either way:
  the guest sends the verbs.

## Checking a pattern against this page

Each bold sentence above is a question a reviewer can answer from the source,
within the condition its section or sentence states, and the principle is the
question for a case no sentence covers. A default the pattern does not follow
is a finding. One the request set aside is not, and neither is one whose
condition does not hold: a pattern for one person owes nothing under "For other
people".
