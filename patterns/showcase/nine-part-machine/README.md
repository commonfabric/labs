# Nine-Part Machine

A marble goes through nine panels, one step for each turn of a crank. Every
panel is a separate pattern with its own state. The machine knows only what
[`panel.ts`](panel.ts) says about a panel, and hands the marble from each one to
the next.

| File                               | What it is                                                    |
| ---------------------------------- | ------------------------------------------------------------- |
| [`panel.ts`](panel.ts)             | The interface: the marble, `take`, `turn`, and what to export |
| [`marble.ts`](marble.ts)           | Styles that draw and move the marble, shared by all panels    |
| [`main.tsx`](main.tsx)             | The machine: windows, covers, crank, order, seats             |
| [`people.tsx`](people.tsx)         | The round picture or letter for a person                      |
| [`bench.tsx`](bench.tsx)           | Where a person makes a panel out of parts                     |
| [`box-office.tsx`](box-office.tsx) | Where a person takes a seat, under the name in their profile  |
| [`door.tsx`](door.tsx)             | The front page of the space, which links to the other pages   |
| [`panels/`](panels/)               | The nine panels                                               |

`panels/pegboard.tsx` and `panels/street.tsx` are built by placing parts. The
other seven are finished programs.

## Real people and invented builders

The names on the covers of the nine sample panels, such as Dmitri and Consuelo,
are invented. They are text in those panels. Everybody else on the page is a
signed-in person, shown by the name in their own profile.

- A person with a profile takes a seat at the box office. From then on the
  machine names them, also on what they did before: turning the crank, bringing
  a panel or moving one. They keep the name when they leave the seat.
- A person without a profile can do everything except sit, and is called
  "somebody without a seat". People make a profile on their home page.
- The box office accepts a profile only if it belongs to the person who presses
  the button, and sends the name in it to the machine. Somebody who calls the
  machine directly can give another name, as they can in their own profile. They
  cannot sit or turn the crank as somebody else.
- The machine accepts a panel's `hand` only if that person turned the crank.
- At the bench, a cover gets the name in the builder's profile. Somebody without
  one types a name.

The machine stores the names and reads no profile, because a profile is in a
space of its owner. A page that reads another space, also through a pattern it
shows, makes the server do more work each time anything on it changes. The
server can also refuse an event that reads a space while somebody else uses it.
A changed name reaches the machine when the person takes a seat again.

A seat says that a person sat down, and not that their page is still open. The
machine does not use presence, because a page cannot combine live entries with
stored people.

The machine shows the first letter of a name. The bench shows the picture from
the builder's profile over that letter, or only the letter when the profile has
no picture or cannot be read.

## Write a panel

Export everything in `Panel`. Draw a view 320 pixels wide and 220 high.

- `take` receives a marble on the left. It is the panel's first step.
- `turn` is one more step. The machine sends it until `done` is true.
- When `done` becomes true, `marble` holds the marble as it leaves. Change its
  height, pace, hair or pocket to affect the next panel.
- Keep state from earlier marbles, so that a later one meets something else.
- In both, replace the one row in `hands` with the event's `issuer`, so that the
  machine can name the person who turned the crank. `panels/salon.tsx` shows
  how.

Panels may not know each other or the machine. `panels/salon.tsx` is a good
first one to read.

## Install it

All parts go in one space, because a handler cannot send an event to an instance
in another space.

1. Create the space with `door.tsx` as its root.
2. Save and instantiate `main.tsx`, `bench.tsx`, `box-office.tsx` and the nine
   panels in `panels/`. Call `place` on the pegboard and `build` on the street
   for each of their parts.
3. Call `add` on the machine with `{ panel }` for each panel, in order.
4. As the owner of the space, call `connect` on the bench and on the box office
   with `{ machine }`.
5. Call `put` on the door with `{ machine, bench, office }`.

The covers only hide a panel on the machine's own page until somebody takes them
off. A member of the space who has a panel's address can open it before that.

Run the tests from `patterns/` with
`cf test --root . showcase/nine-part-machine/`.
