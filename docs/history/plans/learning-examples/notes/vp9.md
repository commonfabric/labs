---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from verifying `medicines` and `moving-boxes`

### Two levels of parts work

Kind: confirmation. Checked: run with `cf test` and in a browser.

I copied `moving-boxes` for days, cars and riders. `DayCard` stands in the page, and
`CarCard` stands in `DayCard`. It compiled at the first try. In the browser a second
person added a day, a car on it and a rider in that car, added a rider to an existing
car and took one out. All of it was there after a reload.

What a reader has to do beyond the copy: `DayCard` takes the riders and the events of the
cars, which it does not use itself, and passes them on.

```text
{s.days.map((day) => <DayCard day={day} cars={s.cars} riders={s.riders} addCar={…} ride={…} leave={…} />)}
// in DayCard
const cars = p.cars.filter((c) => c.day === p.day.number);
{cars.map((car) => <CarCard car={car} riders={p.riders} ride={p.ride} leave={p.leave} />)}
```

The comment of `box-card.tsx` now says this in two sentences.

### A view cannot map a fixed list from another file

Kind: missing feature, documentation. Severity: costs time. Checked: run.

`medicines` has 17 options in a `select`, and they belong in a second file. No form of
that compiled:

| In the second file | In the view | Message |
| --- | --- | --- |
| `export const Z: string[] = ["A", "B"]` | `{Z.map(…)}` | `expected a list pipeline` |
| The same | `const all = [...Z]`, `const all: string[] = Z` or `Z.map(…)` above the view, then `{all.map(…)}` | ``cannot capture `Z` here because it is not a scalar literal`` |
| `export function zs() { return [{ zone: "A" }]; }` | `{zs().map(…)}`, also after `[...]`, `filter` or `map` above the view | `unsupported list source` |
| Nothing | `const all = [{ zone: "A" }]` in the pattern itself, then `{all.map(…)}` | compiles |

So a long fixed list stays in the main file, as the cities in 20 do, or becomes starting
rows, as the headings of `day-plan` are. The message could say so.

### A style cannot have a gradient, or one width of a border

Kind: documentation. Severity: small. Checked: run.

``a style cannot hold the declaration `border-left-width:0.5rem` ``, and the same for
`background-image:linear-gradient(…)`. `border-left:0.5rem solid …` works.

### An event for a row that is gone does not reach the handler

Kind: surprise. Severity: small. Checked: run with `cf call`.

I removed a box and then sent `put` with its address. The answer was `not-found`, and not the
message of the handler. So `if (!s.boxes.includes(e.box)) throw new Error("This box is
gone.")` in `moving-boxes` was not what refused it. I left the line in, because I did not
try two events that arrive at the same time.
