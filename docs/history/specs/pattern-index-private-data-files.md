---
status: historical
created: 2026-12-16
archived: 2026-12-19
reason: "Superseded by the compiled row runtime and its authoring tools."
---

# Private versions keep data files on the person's machine

This contract covers the [index client](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/runtime/pattern-index/README.md)
and the commonfabric/pattern-index service. The commands below refer to the
Cell CLI. The compiled row CLI has no pattern index commands. Its pattern
index example edits the index URL.

## The problem

On a machine joined to a pattern index, every deploy of a person's own
pattern (`cf piece new`, `cf piece setsrc`, `cf pattern checkpoint`, CFS's
`pattern.deploy`, agent-made versions, cf-harness authoring sessions) keeps a
private version in the index. The version carries the source and the
contents of every file the pattern reads with `dataFile()`. Data files hold
the person's own records: notes, contact lists, photos. "Private" means only
the owner can read it on the server; the person was never asked to put it
there, and is not told.

## The rule

A version's data-file bytes leave the machine only when the person shares
it. Every other upload carries each data file as its name and SHA-256, never
its contents. Code (the entry and modules it imports, and the HTML, CSS and
JS an interface is written in) is uploaded as today, so history, rollback and
the index's other features keep working.

No new flag, setting or prompt. The person does nothing different.

## Which files are withheld

A data file is withheld when `dataFileKind(name)` is `data` (JSON, CSV,
Markdown, text, anything without a known extension) or `media` (images,
fonts, audio). `interface` files (HTML, CSS, JS, MJS) are code and are sent.

Media is withheld because a picture is as likely to be the person's own (a
photo of their family, a scanned letter) as an icon, and nothing tells the
two apart. What it costs:

- rollback on a machine that never had the picture cannot restore it (it
  says so; see below);
- a pattern built on another of the person's own private versions with a
  withheld file compiles only on the machine that has its bytes;
- a version holding any withheld file is not shared automatically, since
  the index has nothing to share; `cf pattern share` shares it, and the
  deploy line says so. Patterns with an icon and no data used to share on
  their own.

Both costs fall on the rarer case and are visible; uploading someone's
photo unasked is neither.

## Wire format

A file entry in a published program is one of:

    { "name": "notes.json", "contents": "..." }      // as today
    { "name": "notes.json", "sha256": "<64 hex>" }   // withheld

`sha256` is the SHA-256, in lowercase hex, of the UTF-8 encoding of the
`contents` string the entry stands for (the text a source package stores,
which for binary media is its `data:` URL). An entry with both fields, or
neither, is refused; a withheld entry whose name is not in `dataFiles` is
refused. No version number: an old server refuses a withheld entry (its
validation requires `contents`), and an old client refuses to parse a
program holding one, both loudly. The new client never falls back to sending
bytes when a server refuses.

## Pattern ids do not change

A pattern's id is computed by the client's compile over the whole program,
data bytes included, before the request is built; the server never
recomputes it (`publish.ts` `compileProgram`, then `publishRequestFor`). The
withheld entry only changes what is sent, so the id a deploy commits and the
id the index records stay equal, and a later deploy of the same bytes
deduplicates against the version as before.

## Where it lives

In the index client, `PatternIndexClient.publishPattern`, which every
publisher goes through (`cf` deploys and checkpoints, `cf pattern share`,
cf-harness's ledger). Every version is published withheld. Only the
repository and seed publishers, whose patterns are first-party and public
by design, pass `{ dataFiles: "send" }`. A client with no store refuses to
publish a program with a file to withhold, sending nothing, rather than send
the bytes or lose them.

`cf pattern share` / `publish` publishes the version withheld like any
other, then sends the data files' contents inside the share request
(`shareVersion` or `requestListing`), after the local privacy check (which
may already have swapped in sample data).

The client keeps each withheld file's contents in a content-addressed store
beside the existing local index store
(`<store>/data-files/<sha256>`), before it sends the request.
`openPatternIndexClient` gives the client its store, so every member client
has one. On reads (`getPattern`, `getVersion` with source), the client puts
back the contents of each withheld entry whose bytes the store holds; an
entry whose bytes it does not hold stays withheld, and the type says so
(`PatternIndexProgramFile` is a union), so every reader that needs contents
has to decide.

- `cf pattern rollback` restores from the store. When a version's data
  file is not on this machine, it refuses, writes nothing, and names the
  files: "v3's notes.json was kept only on the machine that deployed it".
  Its "are these files already as that version has them" and "would this
  lose edits" checks compare by hash, which needs no bytes.
- Deploying an index pattern whose program still has a withheld entry (the
  person's own version, on another machine) fails naming the file.

## The service

- Stores withheld entries as given. Size limits count only `contents`.
- **Bytes travel only inside a share.** `shareVersion`, `requestListing` and
  `publishLineage` take `dataFiles: [{name, contents}]`, check each against
  its hash (409 `data_mismatch`), and put them into the public record only.
  The version keeps its hashes, so a share that is refused (quota, takedown,
  a network failure between the two calls) leaves no bytes on the index.
- **A publish never adds bytes to a version.** One that withholds a file an
  older client sent for the same source takes the bytes out, so a version
  uploaded before this change is cleaned on its next deploy.
- **Never share without bytes.** `requestShare` refuses (409,
  `data_withheld`) to make a public record of a program holding a withheld
  entry, so no public record, and nothing the gardener reads, ever lacks a
  file. `autoShareOf` answers `kept_private` with that reason, so a deploy's
  line never promises a share that cannot happen, and settling (the
  day-of-use auto-share) shares nothing for such a version.
- The alias check ("adds nothing over its dependency") counts a withheld
  file as something added.

The gardener reads only public records (`gardener-run.ts` reads `patterns`,
which only `materialize` writes), so it never sees a withheld entry.

## Data already uploaded

A one-off admin script in pattern-index,
`functions/src/scripts/withhold-private-data-files.ts`, in the style of the
other backfills: a dry run by default that counts the private
versions holding data or media bytes; `--apply` replaces those entries with
withheld ones. It leaves alone any version whose bytes are already in a
public record (`patterns/<patternId>` exists), since withholding there hides
nothing. After it runs, rolling back such an old version restores code but
not data files on any machine, and says so. It is run against the live index
only with Alex's go-ahead.

## What the person is told

The deploy line says it: "Kept as private version 3 (with 2 data files); …
1 of them stays on this machine: the index holds only its hash." The data
files also reach the person's fabric space, as every deploy's source does,
so settings copy should say "private versions keep your data files out of
the pattern index unless you share them", not "on your machine".

The local store keeps what it was given: a data file deleted from disk, or
a version deleted with `cf pattern delete`, leaves its contents in
`data-files/`, as private as the root key beside it. Removing them is
follow-up work.

## Alternatives

The local store is kept, rather than reading bytes back from
the fabric space the deploy wrote to. Rollback then needs no fabric
connection, and the store sits beside the index state it belongs to.

## Not in scope

- The settings copy in Weaver/CFS (follows once this lands: "private
  versions keep your data files on your machine").
- A per-file opt-out or opt-in. The rule is the same for every pattern.
