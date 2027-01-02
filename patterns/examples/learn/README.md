# Learn the pattern language by example

These patterns are small pieces of personal software, numbered in reading order.
Each one introduces one to three ideas and otherwise uses only ideas from
earlier numbers. The comment at the top of its `main.tsx` says what is new.

Read from the start, and stop at the level that your own pattern needs. Most
patterns for one person need levels 1 to 4. Level 5 is for pages that several
people use.

[Write a compiled pattern](../../../docs/common/patterns/compiled.md) has the
rules behind the examples.

When `cf test` refuses your source, search [REFUSALS.md](REFUSALS.md) for the
message. It says what to write instead. The compiler reports one error at a
time, so read the page once before you write your first pattern.

## Run an example

Run the tests of an example from the root of the repository:

```sh
bin/cf test patterns/examples/learn/06-grocery-list
```

To use it, start a local server with `bin/cf dev`. Then, in another terminal
with `jq` installed, install the example and print its address:

```sh
export CF_SERVER=ws://127.0.0.1:8090 CF_KEY_FILE=$HOME/.cf/dev.key
example=patterns/examples/learn/06-grocery-list
space=$(bin/cf create | jq -er .address)
lineage=$(bin/cf save "$space" $example/main.tsx --root patterns --first | jq -er .lineage)
app=$(bin/cf instantiate "$space" "$lineage" | jq -er .instance)
echo "http://127.0.0.1:8090/$(printf %s "$app" | jq -sRr @uri)"
```

Add `--bindings '{"children":[]}'` to `cf instantiate` for 36, and
`--bindings '{"readers":[]}'` for `quiz-night` and `--bindings '{"givers":[]}'`
for `wish-list` in `practice/`.

After that, change something in `main.tsx` and see what happens, and then write
a pattern of your own.

Your pattern can use `people.ts`, `join.tsx` and `testing/profile.tsx`, which
the examples for several people share. In a directory under `patterns/`, import
them from here, and give `--root patterns` to `cf save`. Anywhere else, copy
them beside your pattern. Otherwise the message is `outside bundle`.

A list of rows inside another list cannot use the row around it. Most first
patterns meet this. For a few fixed groups, such as the days of a week, do as
`day-plan` in `practice/` does: store the groups as starting rows, and choose
among lists made above the view. For groups that people add, make a part, as
`moving-boxes` does.

## The examples in order

| Level                                       | Examples                                                                                                                                                                                                                              |
| ------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1: one value on one page                    | [01 water-glass](01-water-glass/main.tsx), [02 mood-today](02-mood-today/main.tsx), [03 tip-split](03-tip-split/main.tsx), [04 door-sign](04-door-sign/main.tsx), [05 dinner-dice](05-dinner-dice/main.tsx)                           |
| 2: lists                                    | [06 grocery-list](06-grocery-list/main.tsx), [07 packing-list](07-packing-list/main.tsx), [08 book-shelf](08-book-shelf/main.tsx), [09 plant-care](09-plant-care/main.tsx), [10 workout-log](10-workout-log/main.tsx)                 |
| 3: time, numbers and pictures               | [11 birthday-board](11-birthday-board/main.tsx), [12 sleep-diary](12-sleep-diary/main.tsx), [13 use-it-up](13-use-it-up/main.tsx), [14 week-of-meals](14-week-of-meals/main.tsx), [15 what-it-costs](15-what-it-costs/main.tsx)       |
| 4: text and documents                       | [16 recipe-box](16-recipe-box/main.tsx), [17 pocket-journal](17-pocket-journal/main.tsx), [18 flash-cards](18-flash-cards/main.tsx), [19 bank-import](19-bank-import/main.tsx), [20 itinerary](20-itinerary/main.tsx)                 |
| 5: several people                           | [21 family-chores](21-family-chores/main.tsx), [22 movie-night](22-movie-night/main.tsx), [23 trip-split](23-trip-split/main.tsx), [24 gift-exchange](24-gift-exchange/main.tsx), [25 cooking-together](25-cooking-together/main.tsx) |
| 6: patterns made of patterns                | [26 habit-garden](26-habit-garden/main.tsx), [27 trip-binder](27-trip-binder/main.tsx), [28 family-wall](28-family-wall/main.tsx), [29 widget-tray](29-widget-tray/main.tsx), [30 reading-club](30-reading-club/main.tsx)             |
| 7: services, models and agents              | [31 what-to-wear](31-what-to-wear/main.tsx), [32 kind-words](32-kind-words/main.tsx), [33 receipt-reader](33-receipt-reader/main.tsx), [34 cake-orders](34-cake-orders/main.tsx), [35 trip-scout](35-trip-scout/main.tsx)             |
| 8: privacy, approval and whole applications | [36 care-notes](36-care-notes/main.tsx), [37 pocket-money](37-pocket-money/main.tsx), [38 practice-room](38-practice-room/main.tsx), [39 photo-memories](39-photo-memories/main.tsx), [40 household](40-household/main.tsx)           |

## Practice

These patterns introduce nothing new. Each uses the ideas up to its level in
another part of life. Write your own version first and then compare.

| Level | Pattern                                                      | What it does                                                                                     |
| ----- | ------------------------------------------------------------ | ------------------------------------------------------------------------------------------------ |
| 1     | [row-counter](practice/row-counter/main.tsx)                 | Keep count of rows and repeats while knitting                                                    |
| 1     | [coffee-ratio](practice/coffee-ratio/main.tsx)               | Water for the coffee that is left, and the steps of a pour                                       |
| 1     | [score-pad](practice/score-pad/main.tsx)                     | Keep score for two sides at a table game                                                         |
| 2     | [lent-things](practice/lent-things/main.tsx)                 | What was lent to whom, and since when                                                            |
| 2     | [quote-jar](practice/quote-jar/main.tsx)                     | Sentences worth keeping, one of them each time                                                   |
| 2     | [home-inventory](practice/home-inventory/main.tsx)           | What is in which room, and where the receipt is                                                  |
| 2     | [day-plan](practice/day-plan/main.tsx)                       | Tasks for the morning, the afternoon and the evening, with all rows under their headings         |
| 3     | [savings-goal](practice/savings-goal/main.tsx)               | Save for something, and see when it is reached                                                   |
| 3     | [moon-calendar](practice/moon-calendar/main.tsx)             | The moon tonight and the next full moon                                                          |
| 3     | [garden-year](practice/garden-year/main.tsx)                 | When to sow, plant and harvest                                                                   |
| 3     | [car-care](practice/car-care/main.tsx)                       | What the car or bicycle needs next, by date or distance                                          |
| 3     | [keep-in-touch](practice/keep-in-touch/main.tsx)             | Friends far away as dots that drift outward until it is time to call                             |
| 3     | [tasting-notes](practice/tasting-notes/main.tsx)             | The taste of cheeses as shapes, and which ones are near each other                               |
| 4     | [chord-sheet](practice/chord-sheet/main.tsx)                 | A song with chords that moves to another key                                                     |
| 4     | [phrase-book](practice/phrase-book/main.tsx)                 | Phrases for a trip, by situation, with search                                                    |
| 4     | [family-tree](practice/family-tree/main.tsx)                 | Who belongs to whom, drawn from a list                                                           |
| 4     | [word-of-the-day](practice/word-of-the-day/main.tsx)         | A word puzzle with six tries                                                                     |
| 4     | [medicines](practice/medicines/main.tsx)                     | What to take today and how long it lasts, with the day where the person lives                    |
| 4     | [job-hunt](practice/job-hunt/main.tsx)                       | What to do next in a search for a job, and every application as a path                           |
| 4     | [meter-readings](practice/meter-readings/main.tsx)           | Electricity, gas and water meters: the use per day, last year beside it, and the next bill       |
| 4     | [school-timetable](practice/school-timetable/main.tsx)       | The week of a child at school, and what goes into the bag for the next day                       |
| 5     | [pixel-canvas](practice/pixel-canvas/main.tsx)               | Draw one small picture together                                                                  |
| 5     | [potluck](practice/potluck/main.tsx)                         | Who brings what, and what is still missing                                                       |
| 5     | [tool-library](practice/tool-library/main.tsx)               | Neighbors lend each other tools                                                                  |
| 5     | [quiz-night](practice/quiz-night/main.tsx)                   | Answers stay closed until everybody has answered                                                 |
| 5     | [find-a-date](practice/find-a-date/main.tsx)                 | Friends find an evening for a dinner, and the page becomes the invitation                        |
| 5     | [four-in-a-row](practice/four-in-a-row/main.tsx)             | Two people play on two devices, others watch, and the server checks each move                    |
| 5     | [our-cat](practice/our-cat/main.tsx)                         | Who fed the cat and when, her weight, the vet, and a sheet for the neighbor                      |
| 6     | [seating-plan](practice/seating-plan/main.tsx)               | Tables for a party, each one a part of its own                                                   |
| 6     | [project-rooms](practice/project-rooms/main.tsx)             | A renovation with a page for each room                                                           |
| 6     | [moving-boxes](practice/moving-boxes/main.tsx)               | What is in which box of a move, with rows inside rows                                            |
| 7     | [bedtime-story](practice/bedtime-story/main.tsx)             | A story with the child's own hero, told in turns with a model                                    |
| 7     | [reading-digest](practice/reading-digest/main.tsx)           | Pages to read later, each with a short summary                                                   |
| 7     | [interview-practice](practice/interview-practice/main.tsx)   | Practice for an interview, an exam or a talk, one question at a time, with a model or without    |
| 8     | [house-rules](practice/house-rules/main.tsx)                 | A flat share proposes rules, and a rule needs everybody's yes                                    |
| 8     | [message-in-a-bottle](practice/message-in-a-bottle/main.tsx) | Letters that only the person they are for can read                                               |
| 8     | [flat-hunt](practice/flat-hunt/main.tsx)                     | Friends look for a flat, and the ratings of each one open when everybody has rated               |
| 8     | [choir](practice/choir/main.tsx)                             | A plan for rehearsals, and notes on the songs that only their writer can read                    |
| 8     | [wish-list](practice/wish-list/main.tsx)                     | Birthday wishes, where the guests agree who gives what and the person who wishes does not see it |

## Find an example by what you need

A name without a number is a practice pattern.

| To                                                   | See                                                      |
| ---------------------------------------------------- | -------------------------------------------------------- |
| Store a value and change it with a button            | 01, 02                                                   |
| Keep a value for one tab, or one for each person     | 03, 18                                                   |
| Read a number, a price or a date that somebody types | 03, 15, 20                                               |
| Check a number against the entries before and after  | `meter-readings`                                         |
| Use a slider, or rank rows by how near they are      | `tasting-notes`                                          |
| Refuse an action and say why                         | 05, 15                                                   |
| Send a form with one field, or with several          | 06, 11                                                   |
| Add, change, remove and group rows                   | 06, 07, 08                                               |
| Show all groups with their rows at once              | `day-plan`                                               |
| Show rows inside rows that people add                | `moving-boxes`, 26                                       |
| Link rows to each other                              | 10, 23                                                   |
| Filter, sort or search                               | 08, 17                                                   |
| Work with days and clocks                            | 09, 11, 13, 20                                           |
| Choose days on a calendar                            | `find-a-date`                                            |
| Use the day where the person lives, not the UTC day  | `medicines`, `our-cat`, 40                               |
| Show an example until the first real entry           | 12, 13                                                   |
| Show examples whose days do not get old              | `keep-in-touch`, `job-hunt`                              |
| Draw a picture or a chart from data                  | 01, 10, 12, 20                                           |
| Let its writer or an owner remove an entry           | 36, `our-cat`                                            |
| Undo a removal                                       | 11, 13                                                   |
| Undo a change to a row                               | `car-care`                                               |
| Open a link that somebody typed                      | `reading-digest`, `job-hunt`                             |
| Drag and drop                                        | 14                                                       |
| Show Markdown, or edit one text together             | 16, 17                                                   |
| Import a file that another program wrote             | 19                                                       |
| Show people by their own names                       | 21                                                       |
| Give each person one vote                            | 22                                                       |
| Let only one of two people take the last one         | `potluck`                                                |
| Keep both entries when two people act at once        | `our-cat`                                                |
| Take turns, and refuse a move that comes too late    | `four-in-a-row`                                          |
| Keep answers closed until everybody has answered     | `quiz-night`, and `flat-hunt` for one secret in each row |
| Count a yes only for the words that a person saw     | `house-rules`                                            |
| Keep something from some of the people on a page     | 24, 36                                                   |
| Keep something from one person on the same page      | `wish-list`                                              |
| Keep a private note of each person on a shared row   | `choir`                                                  |
| See who is here now                                  | 25                                                       |
| Use a pattern inside another one                     | 26, 27, 29                                               |
| Show instances of patterns that you do not know      | 28, 29                                                   |
| Read the data of another instance                    | 30                                                       |
| Ask a web service                                    | 31                                                       |
| Use a language model, and check its answer           | 32, 33                                                   |
| Go on when a model is slow, fails or answers oddly   | `interview-practice`                                     |
| Do something once when a row meets a condition       | 34                                                       |
| Let an agent work on the page                        | 35                                                       |
| Ask an owner for approval                            | 37                                                       |
| Embed a web page of your own, or play sound          | 38                                                       |
| Store pictures and files                             | 39                                                       |
| Make one application out of several patterns         | 40                                                       |

Most examples from level 5 on share two files. `people.ts` has the people on a
page with their names and pictures, and `join.tsx` has the controls with which
somebody joins. `testing/profile.tsx` stands in for a person's profile in tests.
