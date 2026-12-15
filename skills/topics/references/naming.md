# `top/42` — a Topic addressed by the board's name for it

Part of `skills/topics/SKILL.md`, which is the map. This is the detail on member
names and what the deployment carries.

The board gives each Topic a name of its own: a decimal number, dense from `1`,
allocated when the Topic is filed and never reused. It is not a display name — a
Topic's display name stays its title.

A Topic publishes the number it stores, as `shortName`, and every surface that
shows one reads that one property: the header and board card badges, the number
on a mention pill, and what `#42` offers in a Topic's body editor. It renders as
a badge beside the Topic's title, and the board's `index` rows carry it. A Topic
nobody has numbered publishes none, and each of those surfaces reads nothing for
it.

`addTopic` allocates the number, passes it into the Topic it creates, and
returns it as `name` beside the created `topic`. A Topic's own record of its
number is a separate read: `cf cell get --cell "$TOPIC" shortName` reads what
the Topic publishes, and the same command with `--input` reads the durable value
it publishes from.

Where the board keeps the pairing of numbers and Topics depends on which of two
kinds it is. `deno task -q topics` reads both, so `show top/42` is the lookup
that works on either. `deno task cf piece describe --cell "$TOPICS_BOARD"` says
which kind a board is: only a board that keeps a collection publishes `board`,
the collection's handle.

**A board that keeps a list** holds the namespace in its input: `names` is a map
from number to Topic, and `namesTable` holds one row per Topic the namespace has
numbered, carrying `name` and the Topic itself as `member`. Neither says whether
that Topic stores its number. Its `backfillNames` verb numbers the Topics the
namespace does not hold yet.

```bash
deno task cf cell get --cell "$TOPICS_BOARD" namesTable --step
```

**A board that keeps a collection** holds its Topics in a SQLite database, and
takes each new number from a counter, `lastNumber`, in its input. The table
`topics` has a row for each Topic, holding the number the Topic stores as the
integer column `number` and the reference of the Topic's piece as
`member_cf_link`, and a number is looked up with
`SELECT member_cf_link FROM topics WHERE number = :n`. The board publishes no
`namesTable` or `backfillNames`. It does keep a `names` map, which each create
writes its Topic into under its number and nothing on the board reads: a slug
bound to it is what resolves `top/42`. An entry is a reference the map holds
unread, so `deno task cf cell get --cell "$TOPICS_BOARD" names/42` prints `{}`;
`--select @` on that same read prints the address the entry holds. A field list
does not take a number as a field, so the entry is named in the path and not as
`--select 42@`. The board also keeps `topicCount`, which each create adds one to
in its own transaction, so it is current whether or not anything is running the
board. Its `index`, `topics`, and `mentionable` are the rows of one listing
query, in filing order: numbered Topics by number, then any Topic the collection
holds no number for, in the order it joined the collection. A row is not the
Topic: it holds the Topic's reference as `topic`, and beside it `title`,
`shortName`, `createdAt`, `commentCount`, `lastActivityAt`, `authorKind`, and
`authorName`. Select the reference with an address marker to get an address a
later command takes:

```bash
deno task cf cell get --cell "$TOPICS_BOARD" index --step \
  --select topic@,title,shortName
```

The number is what a short reference is written with. On either kind of board,
once its `names` map is bound as a slug, `<collection>/<member>` names a Topic
wherever an address is taken — `deno task cf cell get //<space>/top/42 title`,
`deno task cf piece describe --cell //<space>/top/42`,
`deno task cf piece call --cell //<space>/top/42 setTitle '{...}'` — and exactly
one segment reaches a member, so `//<space>/top/42/title` is that Topic's
`title` field. A name with no member after it is refused, naming the piece
holding the collection; and `no member 999 in top` is the refusal for a member
the board does not hold. `docs/development/cf.md` is the whole grammar, and
`docs/history/specs/collection-naming.md` records the design at cutover.

A member name is the board's, not the fabric's: it means something only through
the collection that issued it, so a citation carries the collection —
`//<space>/top/42`, never a bare `42`. A canonical `/of:` address remains the
thing to pass in a reference position; the member name is for a person to read
and type.

**What the Estuary deployment carries.** The verbs in `references/verbs.md` and
the naming above are what the pattern in this checkout declares; the deployed
board runs whatever commit `/api/meta` reports. Ask the deployment before citing
a number.

The team's board keeps a list, and carries the namespace. The `names` map is
complete and dense with no duplicates and no gaps, the `top` slug is bound, and
every Topic on the board stores the number the namespace holds for it, so
`top/<n>` resolves there and `namesTable` names every Topic.

It carries the publication. Every Topic on the board publishes the number it
stores as `shortName`, and so does every Topic the board creates, so a Topic's
header and its board card show the number as a badge, a mention pill shows it,
and `#42` offers it in a Topic's body editor. A Topic's own `shortName` field
reads what it publishes, and `namesTable` remains the reverse lookup for a
caller holding a Topic rather than a number.
