# Bar 42

A choir sings from one score. A singer marks the bars they cannot sing yet, and
only the conductor reads the marks. The conductor sees where many singers have
trouble, picks the bars for the next rehearsal, and answers one singer alone.
During the rehearsal a tap of the conductor shows a bar on every open page.

The piece, "Last Tram", has 56 bars for five voices. Its words and its music
were written for this pattern.

The owner of the space conducts. Everybody else sings and needs the role of a
writer. People are signed in and appear with the name of their profile. Somebody
without a profile signs with a name of their own. Twelve invented singers come
with a new score, so that the conductor sees how marks look. The page calls them
invented, no singer sees their marks, and the conductor can send them away.

## Who reads a mark

| What                         | The singer | The conductor | Other singers |
| ---------------------------- | ---------- | ------------- | ------------- |
| The words at a bar           | own marks  | all           | no            |
| The answer of the conductor  | own marks  | all           | no            |
| How many marks a bar has     | own marks  | all           | no            |
| The plan and the bar on show | yes        | yes           | yes           |

The fields of a `Mark` row carry no label of their own. Therefore no export
gives such a row out, and each view filters the marks before it uses them. The
export `readable` is only a number. A new view or export must keep to this rule.

The rule holds between the people who use the pattern. An owner can install a
changed pattern, and whoever runs the server can read its files.

## How a tap reaches every page

`tap` stores the bar in `now` and adds one to `taps`. Each page remembers after
how many taps its reader last turned it (`turnedAt`). While that number is
behind, the page follows the conductor. So a singer can leaf through the score
during the rehearsal, and the next tap brings them back.

A pattern cannot scroll a page. On a narrow page the banner therefore holds a
second, larger picture of the singer's own staff at that bar (`Lens` in
`pages.tsx`), which stays in view wherever the page is scrolled.

## Files

| File                         | What it holds                                      |
| ---------------------------- | -------------------------------------------------- |
| `main.tsx`                   | The page and what it exports                       |
| `handlers.ts`                | Everything that somebody can do                    |
| `schemas.ts`                 | What is stored, and for whom                       |
| `pages.tsx`, `over.tsx`      | Eight bars at a time, and what lies over the notes |
| `lines1.tsx` to `lines3.tsx` | Fixed pictures of the 14 lines                     |
| `strip.tsx`                  | One box for each bar                               |
| `people.tsx`                 | Marks, answers, the plan                           |
| `plan.ts`                    | The plan in words, and one digit for each bar      |
| `samples.ts`                 | The marks of the invented singers                  |
| `notes.ts`                   | What each voice sings, for the player              |
| `iframe-sound/`              | The player, a guest frame                          |

The pictures and `notes.ts` were drawn from one description of the piece. If you
change a note in one of them, change it in the other one too.

The player is a frame because a pattern cannot make a tone. It gets the notes
and the bars, sends nothing back, and brings out the voice of the singer. After
a change in `iframe-sound/`, run `deno task bundle-iframe-guests`.
