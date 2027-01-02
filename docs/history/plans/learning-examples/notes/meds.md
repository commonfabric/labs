---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from the practice pattern `medicines`

`practice/medicines/clock.ts` is the smallest form found for the day where a person
lives. It is for patterns of one person, from level 3 on.

### The day in a time zone costs little, and the other direction is expensive

Kind: documentation. Severity: small. Checked: run.

`b19-20.md` has about 12,000 units for `plain.toZonedDateTime(zone)`. That is the way
from a time on a clock to a point in time. The day of today needs the way from a point
in time to the clock, and this costs about a twentieth. Measured like there, in a loop
in a handler until it had used its 1,000,000 units. The loop itself (270 to 340) is
taken off, so the values are approximate:

```text
  200  Temporal.Instant.fromEpochMilliseconds(ms)
  700  the same, and .toZonedDateTimeISO(zone)
  750  zoned.hour
1,450  zoned.toPlainDate()
  750  new Temporal.PlainDate(1970, 1, 1).until(date)
3,000  zoned.subtract({ hours: 4 })
3,800  date.subtract({ days: 1 })
```

`clockIn` needs about 3,500 units. Once for a page, that is nothing. In the `filter` over the
stored doses it is computed for each row and each time the list is read: with four doses
a day for each medicine, and the doses of two days stored, the page opened with 10
medicines and not with 20. With one call for the page it opened with 70.

### Taking hours off the time gives the wrong day twice a year

Kind: surprise. Severity: costs time. Checked: run with the clock of a test.

Here a day begins at four in the morning, because a dose at bedtime can be taken after
midnight. The first form that comes to mind, also in `fresh/a1`, is
`clockIn(zone, now - 4 * 3600)`. In New York, on March 10, 2024, the day then began at
five. On November 3 it began at three. The right form reads the clock and then counts one day
less: `hour < 4 ? days - 1 : days`. The guide says
nothing about it in "Read and compute with dates". Confirmed by a second run, also for
November. The right form was also compared with `Intl` in Deno for 24 zones, at each quarter of
an hour from 2023 to 2030, without a difference.

### An open page changes to the new day by itself

Kind: confirmation. Checked: run in a browser, with a copy whose clock was moved.

The page stood open and nobody touched it. Six seconds after the quarter of an hour that
was four o'clock on its clock, on a day when the clocks had changed at two, it showed the new
day with no dose marked. A press that still names the day before counts for that day, and
an older one is refused. Confirmed by a second run.

### One list with headings holds fewer rows than one list for each group

Kind: surprise. Severity: costs time. Checked: run with `cf test`.

The doses are shown by time of day. Two forms compile:

```text
const doses = [...morning, ...noon, ...evening, ...bedtime];
{doses.map((dose) => { const first = doses.find((d) => d.time === dose.time); … })}

{times.map((time) => { const doses = time === "Morning" ? morning : …;
  return <section>{doses.map((dose) => …)}</section>; })}
```

With four doses a day for each medicine, and all of them marked today and yesterday, the
first form opened with 24 medicines and not with 26. The second opened with 70 and not with
80. `nest.md` recommends the second form. Here the same row is in several groups, so the
inner row cannot read its group from the row, and each list holds `{ medicine, time }`.
The type of `time` needs `"Morning" as TimeOfDay`. Without it the view says
`String is not assignable to Enum`.
In a second run, after the page became shorter, 70 opened and 90 did not.

### What a handler does with the zone

Kind: surprise. Severity: blocks. Checked: run, in a test and on a server.

The note in `v40.md` holds here too. `move` computes the time in the zone before it
stores it, and `Nowhere/Town` is refused with the class `handler`. The page stayed open. Confirmed by a second run, in a test.

### Who can read the rows

Kind: documentation. Severity: small. Checked: run on a server.

A person without a role in the space gets `not-found`. A reader of the space gets every
row. With `PerUser<Confidential<…, Private>>` around the list, the compiler answers
`starting rows require a per-space collection of plain scalar fields without policies`.
So an example with starting rows cannot keep them from the other members of its space.
`Confidential` comes in 24, and a space of its own is enough for one person. The pattern
says what holds in its first comment and on the page.

### Left out on purpose

- Earlier days. The page shows one day, so `mark` removes doses older than yesterday,
  and the stored data does not grow with the years. 12 shows a month.
- Medicines that are not taken every day, or only when needed. They need a rule for each
  row, as 15 and 34 have, and the supply can then not be counted in days.
- The place of the reader. No page can find it out (`b16-18.md`). The page starts with New
  York, and shows the time of day there beside the choice, so a wrong place is easy to see.
