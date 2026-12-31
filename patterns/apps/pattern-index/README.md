# Pattern index

A place to find published patterns. Each row points at a publication by its
coordinates (the source space, the lineage and the publisher) and carries the
publication's signed release statements. A reader verifies those statements
itself, so it does not have to trust the index or its admins about who published
what. The index stores no pattern source.

## Run one

An admin creates a space, saves `main.ts`, creates one instance and lets
everyone read:

```sh
space=$(cf create | jq -er .address)
lineage=$(cf save "$space" patterns/apps/pattern-index/main.ts --first --lock index.lock | jq -er .lineage)
index=$(cf instantiate "$space" "$lineage" | jq -er .instance)
cf grant "$space" everyone reader
```

With `everyone` as a reader, the member list holds the admins alone, and anyone
who reaches the server can search and share. The index and the spaces it points
at are on one server.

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
- Whoever shares a publication first is the only one who changes or removes its
  listing (`unshare`). A publisher shares with the key that signs its releases,
  so the index learns no other key.
- `parents` names the releases a pattern builds on, as the sharer declares them.

## Read

| View           | Gives                                                                                                                                                                          |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `publications` | Every listing that is not hidden, oldest first: `space`, `lineage`, `publisher`, `release`, `history`, `name`, `tags`. These are exactly the fields a verifying reader accepts |
| `cards`        | The same listings with what a card shows: release number, description, declared parents, the `sharer`, `featured`, and the day shared. Featured listings first                 |
| `matches`      | A text search over names, tags and descriptions, as cards. Its parameter is the text                                                                                           |
| `status`       | For one `{space, lineage}`: its release number, and whether it is hidden (with the reason) or featured                                                                         |

A taker checks a listing before using it: the statements verify with
`cf verify releases` for that publisher, space and lineage. To copy the pattern,
follow the release in a space of your own with `--mode review` and
`--keep-source`, `apply` it, read it with `cf source`, save it as a new lineage,
then `unfollow` and `forget` the followed one.

## Curate

An owner of the index space hides a listing with a reason, or features it, with
`curate`. A hidden listing is in no list or search. Its sharer reads the reason
from `status`.

## What the index does not check

- **That the sharer is the publisher.** A pattern cannot compare a sender with
  an identifier written as text, so `publisher` is the sharer's word. The
  statements prove that this publisher made the releases. They do not prove that
  the publisher wrote the name, tags or description. `cards` gives the
  authenticated `sharer` beside `publisher`, and a client that shows card text
  compares the two.
- **The statements.** A handler cannot verify a signature or read another space.
  Readers verify.
- **Who fills it.** The index holds at most 5,000 listings and has no limit for
  one sharer. Keep the server off the open internet until there is one.
- **The card text.** Names, tags, descriptions and parents are the sharer's
  claims.
