# Topics client

Run `deno task -q topics --help` in a Labs checkout. See the
[Topics skill](../../skills/topics/SKILL.md) for examples and the
[CLI manual](../../docs/development/cf.md) for signing, deployments and event
recovery.

## Choosing the board

By default `deno task -q topics` targets the team Topics board on Watershed:

- **Board instance (`TOPICS_BOARD`):**
  `cf://watershed.saga-castor.ts.net/did:peer:3zQmNwKmwFBKtBSM3iCah3MUXD5rC9eqeyHYdvhGq3gZBG2t/cfrow1:0089e3b2e5206a968aa38d045f4343d6743e9c709877bad7332b9c93094f3adc`
- **Deployment pin (`CF_DEPLOYMENT`):**
  `did:peer:3zQmYMJzM1B5uaqe4yVm6pPebWpzMoopFjd82yphzgadYQLC`

To target another board, set `TOPICS_BOARD` to the **instance** returned by
`cf instantiate` for [the interactive board](../../patterns/apps/topics/ui.tsx).
The independent logic entry and the offline transition rehearsal have different
exports. Confirm that `bin/cf describe "$TOPICS_BOARD"` lists `activity`,
`matches`, `replies`, `resources`, `related`, `lookup`, `revision` and `detail`.
Each board has its own numbering.

Before cutover, retire writers using other board versions. Verify the migrated
comment counts against live comments and the activity timestamps against the
latest changes. Recent activity sorts by the stored `lastActivityAt` field and
the board maintains `commentCount` on each post and retraction. Both require all
writers to use the current module. Only the original signing principal can
retract a comment or link.

Configure `CF_KEY_FILE` and the expected `CF_DEPLOYMENT`. The client uses
`CF_SERVER` when supplied. Otherwise it uses the board authority with `wss://`,
or `ws://` on loopback. A shell session can use a different signer. For the
task, `--identity FILE` overrides the configured key file. The task never signs
with `CF_IDENTITY`, and warns when it names another file than the key it signs
with.

A reply or row that does not have the form this client reads, a board missing an
export it uses, or a server that requires a newer client, is reported as a
checkout and a board of different versions.

## Reading a discussion

The task opens one signed `cf session` per command. The terminal subscribes to
the visible list and the open discussion. A detail page holds the body and up to
128 live comments, links and outgoing references each. The task checks that all
pages have the same board revision. Thread numbers count live comments from one,
including earlier comments omitted by a display filter.

`show --seen FILE` records the selected discussions for `follow`. Follow
subscribes to the board revision and compares those discussions by permanent row
address. Changes are net changes between observations. A comment posted and
retracted between observations leaves no live row.

When the server closes the connection for a restart or an expired session, or
refuses a new one as unavailable, follow opens a new `cf session` and compares
against the same seen file, so changes made in between are reported. Once it has
recorded a baseline, it also reconnects to a server that cannot be reached. It
waits at least as long as the server asks. The first new connection is otherwise
immediate, and the wait then doubles from 1 to 60 seconds while connections keep
failing before a complete observation. Each wait is reported on stderr. Other
failures end the command with status 1.

A seen file records the scope of one board, server, deployment and signer, and a
command given a seen file with another scope refuses to use it. A seen file
whose discussions this version of the client cannot read, such as one from an
earlier version, is replaced, with a warning, by the current baseline. A file
that is not a seen file is refused and left unchanged.

## Searching

`search` lists recent activity. With words it uses the board's full-text
indexes. All words must match one filing, comment or link. The final word can be
a prefix. The task merges up to 50 matching filings with live comments and
links, in that order. Each child index can return up to 1,000 ranked hits.
Duplicate parents count once toward the 50-Topic limit. Repeated hits can still
fill the runtime's 1,000-hit window. A display name is searchable with its
contribution. `similar` uses up to 32 distinct words from the input and ranks
titles and bodies matching any of them. Titles have double weight. The JSON
`matching` count covers that bounded result after title exclusions, before
`--limit`.

## Using the terminal

Run `browse` or `browse top/42`. Type to search, press Enter to read and Tab to
switch panes. Left and right page through activity. F1 shows shortcuts. Ctrl-G
opens a number, Ctrl-N starts a Topic and F2 replies. In the reader, use `e` to
edit the body, `r` to rename, `l` to link and `m` to mention. Ctrl-S reviews a
draft and Enter submits. Escape keeps it and Ctrl-D discards it. Ctrl-C quits
after any outstanding write settles. If a submission loses its receipt, Ctrl-S
and Enter check the same invocation. Discarding an unresolved draft also
discards its recovery ID from the editor. Only one browser can edit drafts for
the same board and signer at a time. If the session disconnects, reopen the
task.

The terminal keeps read timestamps and drafts under `commonfabric/topics` in
`$XDG_CACHE_HOME` or `~/.cache`, scoped to the server, deployment pin, instance
and signer. Reading and searching require a connection. Drafts, seen files and
the cf journal may contain discussion text. Keep them private.

## Verifying writes

A fresh command chooses a 32-byte event ID and records the request's digest and
any row address chosen for removal locally. The CLI submits the event with
`--event-id`. The directory resolves same-space row addresses against the
installed types. The client checks the committed receipt, then checks the
corresponding row, including the minted address for creations.

A command that fails after dispatch exits with status 1. When the board refused
or rejected the event, the error says that it did not commit. Otherwise, such as
when the connection failed or the receipt is not a committed event, it names the
`--invocation ID` that checks the outcome. When the read-back after a committed
event fails, the error says so, and the Topic is to be read rather than written
again. `cf` bounds each request with a timeout, so a lost reply ends the command
rather than leaving it waiting.

`--invocation ID` requires the same input, signer, board and local invocation
record. It asks `cf outcome ID` for the receipt without sending another
mutation. An unavailable outcome can require inspecting the journal and the
board. A committed event can have been superseded before read-back. Never infer
that a write failed to commit from a missing reply or read-back alone.
