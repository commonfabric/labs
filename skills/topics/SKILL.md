---
name: topics
description: Search, read, file, and update Topics on the Common Fabric team's
  Topics board on Estuary with `deno task -q topics`. Use when looking for a Topic,
  reading one, filing one, posting a progress comment, replacing a body,
  attaching pull request links, adding references between Topics, or waiting
  for a Topic to change.
---

# Topics on Estuary

Topics is the team's minimal issue tracker: a board piece on Estuary holding one
Topic piece per issue, each a title, a body, a comment thread, and links.
`deno task -q topics`, the client in `patterns/apps/topics/tools/`, reads and
writes it with one command per operation. This file is the map. That directory's
`README.md` says how the client keeps its local copy and how a write is
recovered; the pattern's canonical semantics are
`patterns/apps/topics/README.md`.

## Where, and as whom

Run `deno task -q topics …` from inside a Labs checkout: `-q` keeps `deno` from
printing the task's command line before the output. `TOPICS_LABS_ROOT` selects
another checkout's Topics task; when set, read that checkout's Topics skill for
its board settings and commands. The selected task runs with the same Deno
executable and needs its own dependencies. `--help` lists every command and
option. The board, its space, and the deployment are built in; `TOPICS_API_URL`,
`TOPICS_SPACE`, and `TOPICS_BOARD` name another board.

The identity is `CF_IDENTITY`, defaulting to
`~/.config/commonfabric/identity.key`: the team's per-user key, the same one
your human user holds. When the client reports the keyfile missing or
unreadable, stop and ask the human to provision it or export the correct path.
Do not search for keys, mint an agent key, use another human's key, or use the
publicly derivable `implicit trust` identity, and never print or inspect key
material.

| To                            | Run                                                                                    |
| ----------------------------- | -------------------------------------------------------------------------------------- |
| find Topics                   | `deno task -q topics search <term>...`                                                 |
| find Topics like a text       | `deno task -q topics similar < issue.md`                                               |
| list recent activity          | `deno task -q topics search`                                                           |
| search titles only            | `deno task -q topics search --in title <term>...`                                      |
| skip settled Topics           | `deno task -q topics search --exclude '^\[RESOLVED' --exclude '^\[OBSOLETE' <term>...` |
| read Topics                   | `deno task -q topics show top/42 top/7`                                                |
| read the end of a long thread | `deno task -q topics show top/167 --last 10`                                           |
| read a Topic cited by its id  | `deno task -q topics show FBZ4tE1_Q3z1MQ`                                              |
| file a Topic                  | `deno task -q topics new --agent-name <name> '<title>' < body.md`                      |
| post an update                | `deno task -q topics comment --agent-name <name> top/42 < update.md`                   |
| replace the body              | `deno task -q topics body --agent-name <name> top/42 < body.md`                        |
| rename                        | `deno task -q topics title --agent-name <name> top/42 '<title>'`                       |
| link a pull request           | `deno task -q topics link --agent-name <name> top/42 <url> --kind pr`                  |
| take back a link              | `deno task -q topics unlink --agent-name <name> top/42 <url>`                          |
| reference another Topic       | `deno task -q topics mention top/42 top/7`                                             |
| wait for a Topic to change    | `deno task -q topics follow --agent-name <name> --seen <file> top/42 top/7`            |

A search term is a case-insensitive regular expression; a Topic matches when
every term matches its title, body, a comment, a link, or an author's name, or
one of those that `--in` names. `similar` instead ranks Topics by the words
their titles and bodies share with a whole text, rare words counting most: check
it with the body of a Topic before filing that Topic. `--json` on `search`,
`similar`, and `show` prints the same as JSON for a program to read. Each Topic
listed shows when it was last active: its age within the last day (`12m ago`,
`5h ago`), and otherwise the day in the local time zone. Text holding Markdown,
backticks, or quotes goes on stdin through a quoted here-document (`<<'EOF'`),
which the shell leaves unexpanded.

`deno task -q topics watch` shows the board live on the whole terminal, for a
person to watch, and `deno task -q topics browse` lets a person read and write
it there, with menus, the mouse, and a search that narrows as it is typed. Both
take over the terminal until a key quits them, so do not run either as an agent;
point a person at `browse` when they want to read the board.

## Following a Topic

`follow` waits until one of the Topics named changes, prints each change on
standard output, and exits. Nothing it waits on is a timer: the server pushes
each change to it. Run it so that you are told when it exits while you keep
working, such as a background command in a harness that reports when one ends
(Claude Code's `run_in_background` does); when it exits, read what it printed
and run the same command again to go on waiting. Where nothing can tell you of
an exit, run it when you have nothing else to do. Follow a Topic where a change
would alter what you do: after filing or commenting on one that awaits an
answer, or while one records work you depend on. Stop following it once a change
would not. Stop the task's process group when ending a background follow;
signaling only the outer `deno task` can leave its client running.

```bash
deno task -q topics comment --agent-name <name> --seen <file> top/42 < reply.md
deno task -q topics follow --agent-name <name> --seen <file> top/42  # in the background
# when it exits: read what it printed, act on it, and run the same follow again
```

- `--seen <file>` is required. The file records what you have been told of each
  Topic, so a change made while nothing was following is printed as soon as the
  next run starts. Keep it where no other agent writes, such as a scratch
  directory of your own, since a change one reader records as seen is not
  printed to another; a `.lock` file appears beside it. Use one file for as long
  as you follow, and pass the same one every time; a Topic left out of a run
  keeps its record for the next run that names it.
- A Topic the file does not hold yet counts as seen as it stands when `follow`
  first reads it. So give the commands you run on it the same `--seen <file>`:
  `new` records the Topic as filed, and `comment`, `body`, `title`, `link`, and
  `unlink` record it as they read it before writing, each unless the file holds
  it already; `show` records each Topic as it printed it, in place of what the
  file holds, since you have then read it. Every change after that is printed,
  even one made before `follow` starts. Commands may record Topics in the file
  while `follow` runs.
- Your own comments and links are left out when they are signed with the name
  `--agent-name` or `CF_AGENT_NAME` gives. The board records no author for a
  rename, a new body, a reference, a retraction, or a link taken back, so those
  are printed whoever made them.
- `--only <kinds>` (of `comment`, `edited`, `retracted`, `retitled`, `body`,
  `link`, `unlinked`, `mention`, `unmentioned`) and `--match <pattern>` narrow
  what is printed; a change they leave out is taken as seen, never printed
  later.
- Read what it printed whatever its exit status: a change is recorded as seen
  only after it is printed. A run that ends early, with an error such as the
  connection to the server ending or because something killed it, loses nothing:
  the next run prints whatever it had not. It notes on standard error once it is
  waiting.

## What holds throughout

- Commands read through a local copy of the board, brought up to date first by
  asking the server only for documents whose revision moved: a few seconds when
  nothing changed, and about fifteen the first time on a machine. `new` brings
  it up to date once the Topic is filed, and `watch` opens on the copy as it
  stands and then follows the board. `--offline` reads the copy as it stands,
  and `deno task -q topics sync` refreshes it alone and prints where it is kept
  (`--rebuild` reads the whole board again). A read runs no pattern and commits
  nothing, so a search is cheap enough to run directly rather than through a
  subagent.
- Do not survey the board with `cf cell get` on its `index`. That runs the board
  in the CLI's runtime, and on a board that keeps a list it writes one commit
  per Topic every time, which is the cost the client exists to avoid.
- A board holds its Topics in one of two ways, and the client reads and writes
  both with the same commands. A board that keeps a list holds a `names` map
  from each number to its Topic. A board that keeps a collection holds its
  Topics in a database and looks a number up with a query; it has no
  `namesTable` or `backfillNames`, its `names` map serves only `top/42`
  addresses, and a row of its `index` or `topics` is a listing row holding a
  `topic` reference, not the Topic itself (`references/naming.md`).
- A Topic's number is the board's name for it. Cite it as `top/42`. A message
  for a person (Discord, chat, email) links it as `http://top/42`, with `http`,
  not `https`, and never as the long Estuary page URL, which is for tools. The
  commands take `42`, `#42`, `top/42`, or `//<space>/top/42`. They also take the
  Topic's address, with `of:` or without it and with a leading `/` or
  `//<space>/` or without one, and the URL of its page on the board's server, as
  a person pastes it from a browser
  (`https://estuary.saga-castor.ts.net/<space>/fid1:…` for the team's board).
  They also take any part of the address, other than a number, that holds at
  least eight characters of its id and is part of no other Topic's address or
  Topic piece's address, such as a fragment of the id that a note cites; the
  Topic shown names its number. A fragment beginning with `-` goes after `--`. A
  reference naming another space or server, a part of a Topic such as its
  `title`, or a fragment that is short or that several addresses hold, is
  refused with a message saying so.
- An authored-content write carries `--agent-name` (or `CF_AGENT_NAME`): one
  stable agent name, and no second signature in titles, bodies, labels, or
  comments. Fabric retains the human principal behind the key; Topics stores the
  agent name as content attribution. `mention` and `unmention`, which record and
  remove a reference, take none.
- A Topic's verbs store the comment count and last activity the board lists in
  the same write, once every writer runs the current topic module
  (`patterns/apps/topics/README.md`). On a deployment without server execution,
  a write also runs the Topic it wrote to once it settles, which covers a Topic
  an older module wrote to. Every write is then checked by reading it back. Each
  run is a new write, and prints its invocation id before it dispatches. When a
  write fails saying it may have committed, or its answer is lost, run the same
  command with `--invocation <id>`, which settles on the first outcome rather
  than writing twice. Running it again without the id is how one update becomes
  two.
- Recommended, not required: the body states the core issue for a first-time
  reader and is replaced whole, with any critical update also noted at its top;
  the thread holds point-in-time updates; links hold the resources the body or
  thread uses, every relevant pull request among them with `--kind pr`;
  relationships between Topics are `mention` references, never pasted addresses.

## Beyond `deno task -q topics`

With `TOPICS_LABS_ROOT` set, run operations outside the Topics task from the
selected checkout and follow its Topics skill for the CLI command and board
settings. A direct `cf` or `deno task cf` invocation does not read
`TOPICS_LABS_ROOT`.

For the Estuary board used by this checkout's Topics client, run unwrapped verbs
such as editing or retracting a comment with `deno task cf piece call` from this
checkout. Export the settings below in the same shell invocation, since shell
state rarely survives between an agent's tool calls:

```bash
export CF_API_URL='https://estuary.saga-castor.ts.net'
export CF_SPACE='did:key:z6Mkky5eGsGLSjX6Pjc6hnX9yHsisYupwLX4Gh98KoaMKptK'
export TOPICS_BOARD='/of:fid1:_J-gfw4TTpzgbtQPhQLPqmKAiVqbyuQ2Gl93CwaM9gE'
export CF_IDENTITY="${CF_IDENTITY:-$HOME/.config/commonfabric/identity.key}"
```

There, the running piece is authoritative. Estuary routinely trails the
checkout, so discover a piece's contract before calling a verb on it, and read
back what a call wrote.

The board's space has no name: its DID is its address. A link whose space is
`did:key:z6MknaHtzD7bZjEfbF4nAbzQBQcERadRVt91eYRtyjaTKbYK` or
`topics-dev-476ea34f` points at one of the board's earlier spaces, which are
kept read-only as archives. Their Topics are all on the current board under the
same numbers, so find one there by its number, and write to it there.

| Read                            | When you are                                                                                                              |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| `references/verbs.md`           | discovering a piece's fields and operations, identifying the deployed contract, retraction verbs                          |
| `references/mutating.md`        | calling a verb directly: the invocation session, what a call's answer does not prove, read-back, stepping the Topic after |
| `references/reading.md`         | reading one Topic's durable input by address, and comparing two addresses                                                 |
| `references/naming.md`          | what a Topic's number is, and the `//<space>/top/42` address form                                                         |
| `references/pattern-updates.md` | changing pattern source: a production migration behind rehearsal and team authorization                                   |
