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
first waits as long as the server asks, and then for a random time in the upper
half of a range. The range doubles from 1 to 60 seconds while connections keep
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

Run `browse` or `browse top/42`. The browser (`browse.ts`) is laid out in the
manner of Turbo Vision: a menu bar along the top, a status line of keys along
the bottom, and between them a window listing Topics beside a window reading
one. Every part can be clicked, scrolled with the wheel, or reached from the
keyboard. F1 lists the keys, and F10 or Alt with a menu's letter opens the
menus. A click acts once the button is released over what it went down on. A
dialog's button is pressed by its highlighted letter, alone where no field has
the keys and with Alt anywhere. Where a Mac terminal leaves Option as Option,
what Option types with a letter that has an Alt binding counts as Alt, except
while typing into a field or a search.

The list follows the `activity` view, most recent first, and follows the next
page of 50 from the last Topic of the one before once it is scrolled near its
end. Typing in the list searches with `watchSearch` instead. Settled Topics,
those whose titles begin with a mark such as `[RESOLVED]`, are left out until
**open only** is turned off. A Topic whose activity changes while the browser is
live lights up in the list.

The reader follows the Topic it shows with `observe`. It shows the title, who
filed it, its body as Markdown, its links, the Topics it mentions, the five
Topics the `related` view ranks most like it, and its thread. A Topic cited as
`top/42` opens in the reader, with Alt-← and Alt-→ to go back and forth. Any
other link opens in the web browser, through `open` on macOS and `xdg-open`
elsewhere; copying a reference uses `pbcopy` or `xclip`. Clicking a name
searches for it.

What a person writes is a draft until a write of it is known to have landed. An
editor shows the Markdown as it will read beside it, and warns when the body or
title it edits changed on the board since the edit began. Saving runs `write`,
one write at a time, while the browser stays usable. The draft records the
write's invocation and exact arguments before the write is sent. A Topic,
comment or edit that certainly did not commit is a draft again, and any other
write that did not, such as a link, is said to have failed. One whose outcome is
unknown is kept for **File ▸ Unfinished writes**, which names the same
invocation again, so it never writes twice; the browser offers such writes again
when it next starts. A draft cannot be edited while its write is under way.
Quitting waits for the writes under way, and asking to quit again stops waiting:
no write that has not yet been sent is then sent, and quitting names every write
that may not have landed and every write that was not made. Only one browser can
run for the same board and signer at a time.

The browser keeps the newest activity it saw when it first ran, as the board
timed it, read timestamps, drafts, the name writes are signed with and whether
settled Topics are hidden under `commonfabric/topics` in `$XDG_CACHE_HOME` or
`~/.cache`, scoped to the server, deployment pin, instance and signer. Nothing
older than that counts as unread, and **View ▸ Mark all read** moves it to the
newest activity shown since. Reading and searching require a connection. Drafts,
seen files and the cf journal may contain discussion text. Keep them private.

Run `watch` in a terminal to see the board live (`watch.ts`): the most recently
active Topics beside a feed of what is happening to them, until `q` or
Control-C. The view follows the activity view, and follows each Topic it lists
with `observe`. The feed opens on what the listed Topics record, as dimmed
cards. Each later reading of a Topic is compared with the one before it
(`events.ts`, which `follow` shares), so every change, a mention included,
arrives as a card that types its content in and glows, and the Topic lights up
in the list. A Topic that comes into the list is compared with how the list last
showed it: its title, and the comments and links its own timestamps place after
that. Without a terminal, `watch` prints the recent activity each time it
changes, and any loss of the connection on standard error.

Both views reach the board through `connection.ts`, which opens a new
`cf session` when the server closes the connection or cannot be reached, even at
the start. It waits between attempts as `follow` does, for as long as it takes.
The views meanwhile show what they last read, under an **offline** mark, with
the problem and the wait. On the new session every view is followed again from a
whole first window, a few at a time, since the server ends a session with more
than 32 unanswered requests. Reads are made again. A write is sent only once:
one not yet sent waits for the connection, and the outcome of one cut off is
unknown. A failure that `cf` reports and a new connection cannot fix, such as a
refused key, leaves the view offline. A connection that dies silently, as when
the computer sleeps, is found out by TCP keepalive after about a minute without
an answer.

Both views run through `terminal.ts`, which takes the screen and the keys, draws
only the rows that change, and gives the terminal back however the view ends.
The terminal drawing primitives live in `tui/`: `canvas.ts` is a grid of cells
that each know what clicking them does, `widgets.ts` draws menus, framed windows
with scroll bars, dialogs and buttons, and `prose.ts` lays out Markdown that
`markdown.ts` renders, reflowed to the width at hand.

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
