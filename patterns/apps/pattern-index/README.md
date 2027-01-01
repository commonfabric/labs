# Pattern index

A place to find published patterns. Each row points at a publication by its
coordinates (the source space, the lineage and the publisher) and carries the
publication's signed release statements. A reader verifies those statements
itself, so it does not have to trust the index or its owners about who published
what. The index stores no pattern source.

## Run one

An owner creates a space, saves `main.ts`, creates one instance and lets
everyone read:

```sh
space=$(cf create | jq -er .address)
lineage=$(cf save "$space" patterns/apps/pattern-index/main.ts --first --lock index.lock | jq -er .lineage)
index=$(cf instantiate "$space" "$lineage" | jq -er .instance)
cf grant "$space" everyone reader
```

With `everyone` as a reader, the member list holds the owners alone, and anyone
who reaches the server can search, share and signal: `share` and `signal` admit
every role from `sender` up. Somebody with no role at all gets `not-found`. The
index and the spaces it points at are on one server.

## Share a publication

Publish from the space that holds the pattern, offering its source, and send the
statements to `share`:

```sh
cf publish "$source" "$lineage" --audience everyone --offer-source
cf releases "$source" "$lineage"   # field 1 of each row is a statement
cf call "$index/share" '{"space":"did:peer:…","lineage":"…","publisher":"did:peer:…",
  "release":"<newest statement>","history":["<first statement>"],
  "name":"Tally counter","description":"…","tags":["counting"]}'
```

- `release` is the newest statement and `history` the earlier ones from the
  first, all in hexadecimal. A later release has to continue the history the
  index already lists.
- Send release statements only. `cf verify releases` also accepts a hand-over, a
  retraction or a deprecation, but the reader in cfs that searches this index
  refuses a listing that holds one. For that reader, a publication cannot be
  listed past such a statement, and the release number on a card counts
  statements, so it is right only for a listing of releases.
- A listing holds at most 64 earlier statements, so the index lists a
  publication up to its release 65.
- Whoever shares a publication first is the only one who changes or removes its
  listing (`unshare`), until an owner removes it. A publisher who shares with
  the key that signs its releases shows the index no other key.
- `parents` names the releases a pattern builds on, as the sharer declares them.

## Signal use

A client tells the index that a person started a build from a listing, and later
that the person kept using what they built:

```sh
cf call "$index/signal" '{"space":"did:peer:…","lineage":"…","kind":"seeded"}'
```

- `kind` is `seeded` for a build started from the listing, `kept` once the
  pattern built from it was used on later days, and `dropped` to take a `kept`
  back. Any reader can send one for a listing that is not hidden.
- The index holds one row for each sender and listing, so a sender counts once
  for a listing however often it sends. `seeded` after `kept` leaves the `kept`,
  and after `dropped` the sender still counts as seeded. Every kind is safe to
  send again.
- **Send each signal with a key made for that one listing.** The client
  generates the key, keeps it, and uses it for nothing else. The index then sees
  a principal that links to no person and to no other signal. A signal sent with
  a person's own key names that person to the index.
- A row holds the coordinates, the sender, whether it kept, and the day the row
  last changed. Nothing in it is confidential. `cards`, `favorites` and
  `matches` give the two counts for a listing, and no view gives a row.
- A hidden listing keeps its rows and takes no new signal. A listing that is
  withdrawn or removed loses its rows, so the same publication listed again
  starts from no counts.

## Read

| View           | Gives                                                                                                                                                                                          |
| -------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `publications` | Every listing that is not hidden, oldest first: `space`, `lineage`, `publisher`, `release`, `history`, `name`, `tags`. These are exactly the fields a verifying reader accepts                 |
| `cards`        | The same listings with what a card shows: release number, description, declared parents, the `sharer`, `featured`, the day shared, and the counts `seeded` and `kept`. Featured listings first |
| `favorites`    | The cards ordered by `kept`, then by `seeded`, most first                                                                                                                                      |
| `matches`      | A text search over names, tags and descriptions, as cards. Its parameter is the text                                                                                                           |
| `status`       | For one `{space, lineage}`: its release number, and whether it is hidden (with the reason) or featured                                                                                         |

`seeded` counts the senders that signaled for a listing and `kept` those among
them that kept. A client that prefers what others kept reads `favorites`, or
sorts the rows of `matches` by `kept` itself.

A taker checks a listing before using it: the statements verify with
`cf verify releases` for that publisher, space and lineage. To copy the pattern,
follow the release in a space of your own with `--mode review` and
`--keep-source`, `apply` it, read it with `cf source`, save it as a new lineage,
then `unfollow` and `forget` the followed one.

## Curate

An owner of the index space hides a listing with a reason, features it, or
removes it, with `curate`. A hidden listing is in no list or search, and its
sharer cannot withdraw it and share it again. Anyone who knows its coordinates
reads the reason from `status`, so write a reason that can be public. Removing a
listing frees its coordinates for another sharer.

**One bad listing stops search for everyone.** A reader that verifies
`publications` refuses the whole answer when one listing does not verify, for
example because a statement is not a signed release or a device link in it has
expired. Find the listing by running `cf verify releases` over the rows of
`publications`, then hide it:

```sh
cf call "$index/curate" '{"space":"did:peer:…","lineage":"…","hidden":true,"reason":"Does not verify"}'
```

A read that an owner's change interrupts fails once and works when repeated.

## What the index does not check

- **That the sharer is the publisher.** A pattern cannot compare a sender with
  an identifier written as text, so `publisher` is the sharer's word. The
  statements prove that this publisher made the releases. They do not prove that
  the publisher wrote the name, tags or description. `cards` gives the
  authenticated `sharer` as a principal beside `publisher`, and a client that
  shows card text compares the principal's identifier with `publisher`.
- **The statements.** A handler cannot verify a signature or read another space.
  Readers verify. Any sharer can therefore add a listing that does not verify,
  which stops a verifying reader's search until an owner hides it.
- **Who fills it.** The index holds at most 1,000 listings and has no limit for
  one sharer. Each `share` reads every listing, and a later release sends the
  whole history again. Keep the server off the open internet while these hold.
- **Who listed it first.** The first sharer of a publication owns its listing
  and its card text, whoever published it. An owner removes a listing that
  somebody else should hold.
- **The card text.** Names, tags, descriptions and parents are the sharer's
  claims.
- **That a count is a number of people.** Anyone who reaches the server can make
  any number of keys, and each counts once, so the counts are right only while
  every client is honest. The index holds at most 10,000 signal rows and has no
  limit for one person. This is one more reason to keep the server off the open
  internet.
- **Who signals.** A sharer can signal for its own listing.

## What a signal reveals

A signal is public, and only the key that sends it keeps it apart from a person.

- **A small count can point at somebody.** Among a dozen people, a count of one
  on a pattern that few would want suggests who built from it.
- **When it was sent.** Anyone who reads `cards` as it changes sees the moment a
  count moves. An owner's `cf history` gives the time of every event in the
  space, without its sender. An owner can also save a version of the pattern
  that shows the rows, with each sender and day.
- **The server.** Whoever runs the server sees the connection that a signal
  arrives on, whatever key signs it, and can read the stored rows and the log of
  events with their signers.
- **Nothing is held back.** Each listing's counts go to every reader as they
  are, whatever their size. The index rounds nothing, adds no noise and waits
  for no minimum. It gives its owners the same counts as everyone else, and it
  links no signal to an owner of the pattern built.

## CFC debt

Signals are a prototype that cuts one corner of Contextual Flow Control. This
section records the cut so that it can be paid down. Alex Komoroske approved
this one cut on 2027-01-01. The approval covers no other.

**The intended policy.** Which person signaled for which listing is secret, and
so is the day. Only the two counts for a listing are released, to every reader.
A fuller policy would also hold back a count below a minimum, or add noise to
it, so that a small count cannot point at one person.

**The cut.** No label protects who signaled. A signal row is public, and the
secret holds only because the client signs each signal with a key that it made
for that one listing and uses for nothing else. The runtime enforces none of
this: a client that signs with a person's own key publishes that person's
signal, and the index cannot refuse it. `signal` counts in ordinary handler
code, and the counts on a listing row carry no record of the rows they came
from.

**What real CFC would do.** Each person signals as themselves. The row is
confidential to its sender, so one person counts once without a key made for the
purpose, and nobody else reads it, the owners of the index included. An approved
function counts the rows for a listing and releases the result, and the release
names that function. Thresholds and noise belong in that function.

**What CFC appears to lack for this.** A way for a pattern to release a count
computed over rows that are confidential to many different people, each of whom
agreed only to that count. Pull request #11761 plans that release.
