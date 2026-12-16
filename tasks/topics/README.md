# Topics client

Run `deno task -q topics --help` in a Labs checkout. See the
[Topics skill](../../skills/topics/SKILL.md) for examples and the
[CLI manual](../../docs/development/cf.md) for signing, deployments and event
recovery.

## Choosing the board

Set `TOPICS_BOARD` to the **instance** returned by `cf instantiate` for
[the interactive board](../../patterns/apps/topics/ui.tsx). Obtain the address
for a migrated board from its operator. The independent logic entry and the
offline transition rehearsal have different exports. Confirm that
`bin/cf describe "$TOPICS_BOARD"` lists `revision`, `threads`, `replies`,
`links` and `mentions`. Each board has its own numbering.

Configure `CF_KEY_FILE` and the expected `CF_DEPLOYMENT`. The client uses
`CF_SERVER` when supplied. Otherwise it uses the board authority with `wss://`,
or `ws://` on loopback. A shell session can use a different signer. For the
task, `--identity FILE` overrides the configured key file.

## Reading a discussion

Each shared edit increments the board revision, including edits through the
browser. Each discussion query accepts a numeric offset into its live rows. It
selects up to 512 rows before constructing their result records, keeping the
intermediate projection within the runtime budget. The client advances by the
returned row count until the first empty page and compares revisions before
publishing a new copy. A concurrent edit can interrupt a sync. Run sync again if
this happens. Follow subscribes to the revision using `cf follow` and compares
live row addresses with the saved discussions. Each follow reports net changes
between observations. A comment posted and retracted between observations leaves
no live row.

The local copy is under `commonfabric/topics` in `$XDG_CACHE_HOME` or
`~/.cache`, scoped to the server, deployment pin, instance and signer.
`--offline` still uses `cf identity` locally. The copy, seen files and journal
can contain discussion text. Invocation records keep a digest and any removed
row address. Protect them like the
[cf journal](../../docs/development/cf.md#recover-a-lost-reply).

Search uses live comments and links. Similarity uses the cosine of word weights
over the title twice and the body once. The weight is
`(1 + log(count)) * log((topics + 1) / (topicsWithWord + 1))`. A word in every
Topic has zero weight. JSON thread numbers count live comments from one,
including earlier comments omitted by a display filter.

## Using the terminal

Run `browse` to search, open a Topic by number, or type `refresh` to read the
board again. Use `new` or `reply 42` for short interactive writes. The prompt
asks for confirmation before dispatch. Use the command line and stdin for
multiline Markdown. Titles and bodies are indexed for browser searches. Split
exceptionally long words that exceed the index term limit of 32,750 bytes.

## Verifying writes

A fresh command chooses a 32-byte event ID and records the request's digest and
any row address chosen for removal locally. The CLI submits the event with
`--event-id`. The directory resolves same-space row addresses against the
installed types. The client checks the committed receipt, then checks the
corresponding row, including the minted address for creations.

`--invocation ID` requires the same input, signer, board and local invocation
record. It asks `cf outcome ID` for the receipt without sending another
mutation. An unavailable outcome can require inspecting the journal and the
board. A committed event can have been superseded before read-back. Never infer
that a write failed to commit from a missing reply or read-back alone.
