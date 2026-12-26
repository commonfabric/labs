# Cuttings

A begonia was bought in Peckham in 1987. Its owner gave cuttings to friends, and
they gave cuttings to others. Every plant has a page of its own in the space of
its owner. Together the pages show one family, drawn as one large plant, and
advice passes down the line.

Each owner decides what relatives see: everything, only the town, or a bare
shoot with the month of its cutting.

## Whose data is where

| What                                 | Where                                     | Who can read it |
| ------------------------------------ | ----------------------------------------- | --------------- |
| Name, town, pot, flowers, advice     | The owner's space, as far as they show it | Everybody       |
| What the owner wrote but hides       | `PerUser` fields                          | The owner       |
| For whom a cutting was taken         | `Note` rows, `PerUser`                    | The owner       |
| What a visitor wrote when they asked | `Letter` rows                             | The owner       |
| Which key asked, or made a page      | `Ask` and `Claim` rows                    | Everybody       |

`settle` copies from the private fields into the ones that others can read. When
an owner shows less, it empties the others, so nothing stays behind that a
command could still read.

No view, export or reference may give a `Letter` row to anybody but the owner.
Its fields carry no label of their own.

Everybody can read the list of members of a space, and with it the owner's
principal. "A bare shoot" hides the name on the page, not the key of the owner.

## How pages read each other

A plant exports `branch`: its own record and the records of everything that was
cut from it. It reads the `branch` of each of its cuttings. In the other
direction it reads one of `except1` to `except8` from its mother: the whole
family without the reader's own branch. The runtime refuses a value that comes
back to the instance it started from, and this way none does.

The records are lines of text with fixed columns (`record.ts`), because a view
cannot walk through a list in another space. `sound` drops every line that a
cutting's page has no right to send. For the rest a page trusts the pages
between: the owner of a plant could change what their page says about others.

A page has room for eight cuttings, and a line for twelve cuttings after the
first plant. The drawing has room for 32 plants. It always shows the line from
the first plant to the page's own.

## How a cutting gets a page

1. The owner takes a cutting and sends the link of the page with `#cutting=3`.
2. The receiver presses "Did you get a cutting of it?" and the button that makes
   a space. The new page starts with the records of its ancestors.
3. The owner is asked whether that page is the right one, and recognizes it.
4. The new page is linked with its mother by `adopt`. The control that makes a
   page cannot pass a reference, so somebody has to call `adopt` with a command:

```sh
cf call <new page>/adopt '{"target": "<page of the mother>"}'
```

Until then the new page shows its line of ancestors only.

Visitors need the role `writer`, because a page refuses every press by a reader.
Everything that only the owner may do is marked `RequiresOwner`.

## Files

`main.tsx` holds the page, `family.tsx` the drawing, `owner.tsx` what only the
owner sees, `facts.tsx` the texts about the line, and `handlers.ts` all actions.
`plate.ts` says where everything stands in the drawing. `plants.tsx` and
`pots.tsx` hold the pictures.

`record.test.mts` tests the texts. `main.test.tsx` tests who may do and see what
on one page and on two linked ones.
