# The Oat Milk Court

An office tries small offenses. Somebody files a case and says what the loser
does. The server draws three jurors by lot. Each puts a verdict and one sentence
into an envelope, and somebody who is not on the jury opens all three at once.
The sentence of the first drawn juror who voted with the majority becomes a rule
in the law book, and later cases can cite it.

The first ten cases in the law book come from "the Fourth Floor", an invented
office. They are starting rows in `archive.ts` and are marked as such on the
page. Everybody else is a signed-in person, shown with the name of their
profile. A person without a profile types a name. Whoever brings a name that is
taken gets a number: "Joan the Second".

## The course of a case

| Step               | Who may do it                   | What it writes                        |
| ------------------ | ------------------------------- | ------------------------------------- |
| `file`             | Anybody                         | The case and its secret lots          |
| `breakSeal`        | Anybody but the accuser         | Three seats, copied from the lots     |
| `plead`            | The accused                     | What they say about it                |
| `vote`, `takeBack` | The three jurors                | A ballot, and that the seat has voted |
| `openEnvelopes`    | Anybody not on the jury         | The verdict, the rule, three opinions |
| `settle`, twice    | The loser, then somebody else\* | That the stake is done, and seen      |

Everybody in this table has to have sworn in.

\* If the case names no accused, a guilty verdict has no loser. Then anybody can
say that the stake is done, and somebody else has to have seen it.

The accuser, the accused and the keeper of the court are never drawn. So a case
needs three more people.

## What keeps a vote secret

No view, export or reference names a `Lot` or `Ballot` row, and a new view must
not do so either, not even to count them. A `Seat` says only whether the juror
has voted.

This holds against everybody who uses the pattern, the owner of the space
included. It does not hold against a changed pattern. An owner can install one
that shows the ballots, and so can whoever runs the server. The page says this
under "How sealed is an envelope?". For the same reason the page swears an owner
in as a keeper, who never judges. A handler cannot see who is an owner, so
somebody who becomes a second owner could still swear in as an ordinary juror
with a command.

`cf undo` takes back an event that its sender sent, and a pattern cannot forbid
it. Three rules follow from that:

- A juror cannot open the envelopes. Otherwise the last juror could vote, read
  the other votes, undo and vote differently.
- Opening copies the votes into `Opinion` rows. A juror who undoes a vote
  afterwards changes nothing that is shown or counted.
- The accuser cannot break the seal. Otherwise they could look at the jury, undo
  the filing and have another one drawn.

Whoever opened the envelopes can still undo the opening. The case then goes back
to the jury in front of everybody.

## Files

`main.tsx` holds the page and all its buttons, `front.tsx` the parts without
buttons, `art.tsx` the pictures, `look.ts` the styles and the short texts.
`lots.ts` draws three people, and `lots.test.mts` checks that every jury is
equally likely.
