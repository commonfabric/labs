---
status: historical
created: 2027-01-01
archived: 2027-01-02
reason: "Executed plan; the examples are in patterns/examples/learn/."
---

# Examples that teach the pattern language in order

`patterns/examples/learn/` holds forty patterns for personal use, numbered
in reading order. Each one introduces one to three new ideas and otherwise uses
only ideas from earlier numbers. A person or an agent can read from the start
and stop at the level that their own pattern needs.

The other directories in `patterns/examples/` each show one control or one
policy, and have no order. They stay as they are.

## What each example has to do

- It is useful or enjoyable to a real person, and it shows something before
  anybody types. Starting rows are believable and belong to the subject.
- It looks like its subject and not like an administration form. It uses the
  theme of its host and adds at most a tint.
- The main file fits on a few screens: about 80 lines at level 1 and about 350
  at level 8. Larger examples are split into modules.
- The comment at the top says in two or three sentences what the pattern does
  and which ideas are new. Comments in the code explain only the new ideas.
- Its tests cover the main action, one refusal or edge case, and from level 5 on
  a second person.
- Somebody has used it in a browser on a desktop and a phone width, across a
  reload, and from level 5 on as two people at once.
- People are identified by their principal and shown with their own profile.
  Nobody picks a name from a list.

## The levels

"New" names what a reader has not seen before.

### Level 1: one value on one page

| Number | Pattern | Use | New |
| --- | --- | --- | --- |
| 01 | `water-glass` | Count today's glasses of water, with a glass that fills | State with a default, a handler, a derived value, a drawing that follows a value, showing a part only under a condition |
| 02 | `mood-today` | Choose how today feels and see the page take its color | A union of texts, `switch`, a choice among buttons, a tint |
| 03 | `tip-split` | Split a restaurant bill | Number fields, `PerSession` values, reading a number from a text, text that is no number |
| 04 | `door-sign` | A note for the door: back at three, baby asleep | A form, sending what the page shows to a handler, a shared value beside a draft |
| 05 | `dinner-dice` | Let chance decide what to cook | Constants, `ctx.random`, refusing an action with a message, `map` over a written-out list |

### Level 2: lists

| Number | Pattern | Use | New |
| --- | --- | --- | --- |
| 06 | `grocery-list` | Shop from one list | Rows, `push`, `remove`, changing a field of a row, a count, a second file |
| 07 | `packing-list` | Pack for a trip, by bag | Starting rows, groups, progress, an empty state |
| 08 | `book-shelf` | Books to read, reading and finished | Filter, sort, a selected row kept by reference, editing a row |
| 09 | `plant-care` | Which plant needs water today | Dates, `utcDay`, a value computed for each row |
| 10 | `workout-log` | Log sets and see personal records | Two linked lists, a maximum, a small chart |

### Level 3: time, numbers and pictures

| Number | Pattern | Use | New |
| --- | --- | --- | --- |
| 11 | `birthday-board` | Whose birthday is next | Sorting by a computed value, leap days, undo of the last removal |
| 12 | `sleep-diary` | See a month of sleep | Loops, a chart from rows, averages |
| 13 | `use-it-up` | Eat what expires first | `time`, states by urgency |
| 14 | `week-of-meals` | Plan dinners by dragging them onto days | Drag and drop, with buttons for people who do not drag |
| 15 | `what-it-costs` | Subscriptions, and what they cost in a year | Money in whole cents, a tagged union, a total per group |

### Level 4: text and documents

| Number | Pattern | Use | New |
| --- | --- | --- | --- |
| 16 | `recipe-box` | Cook from a recipe and change the servings | Markdown, taking a text apart, building a text from its parts |
| 17 | `pocket-journal` | Write a few lines a day and find them again | `searchText`, highlighted results, a collaborative text |
| 18 | `flash-cards` | Learn vocabulary with spaced repetition | `PerUser`, progress through a tagged union, keys, scheduling |
| 19 | `bank-import` | Paste a statement and see where the money went | Reading CSV and JSON, reporting bad lines, a preview before saving |
| 20 | `itinerary` | A trip across time zones | `Temporal.ZonedDateTime`, a map drawn as SVG, a timeline |

### Level 5: several people

| Number | Pattern | Use | New |
| --- | --- | --- | --- |
| 21 | `family-chores` | Whose turn it is | Principals, profiles through `Wish`, roles |
| 22 | `movie-night` | Agree on a film | One vote per person, a result that changes live |
| 23 | `trip-split` | Settle what a group spent | Rows that name people, an algorithm in a module, immediate feedback for a press |
| 24 | `gift-exchange` | Draw names so that each person sees only their own | `Confidential`, checking what another person receives |
| 25 | `cooking-together` | See who is at which step of a recipe | `Presence`, several live cursors |

### Level 6: patterns made of patterns

| Number | Pattern | Use | New |
| --- | --- | --- | --- |
| 26 | `habit-garden` | Habits that grow as plants | A pattern used as an element, inputs and outputs |
| 27 | `trip-binder` | One page per day of a trip | Creating instances in a handler, showing their views |
| 28 | `family-wall` | A wall of whatever the family made | Rows with an `InstanceRef`, instances of unknown patterns |
| 29 | `widget-tray` | Choose which small tools are on a page | `PatternRef`, `bind` |
| 30 | `reading-club` | A club that reads from each member's shelf | Reading rows and queries of another instance, `isUnavailable` |

### Level 7: services, rules and agents

| Number | Pattern | Use | New |
| --- | --- | --- | --- |
| 31 | `what-to-wear` | Clothes for today's weather | `fetchText`, waiting, failure, `mock` in a test |
| 32 | `kind-words` | Turn blunt notes into a kind letter | `generateText`, keeping a draft beside a suggestion |
| 33 | `receipt-reader` | Turn the text of a receipt into rows | `generateObject`, approving a proposal before it is saved |
| 34 | `cake-orders` | Tell people when their cake is ready | `once` for each row |
| 35 | `trip-scout` | Ask an agent to find things to do | `agent`, `CommandByAction`, verbs as tools, stopping and trying again |

### Level 8: trust, and complete applications

| Number | Pattern | Use | New |
| --- | --- | --- | --- |
| 36 | `care-notes` | Notes about a parent's health, some for the siblings only | `AllowListingSkip`, `listWithSkip`, reader groups |
| 37 | `pocket-money` | A child asks, a parent approves | `RequiresOwner`, reviewed actions, a disclosure |
| 38 | `practice-room` | Practice an instrument with a metronome and a log | A guest frame, its contract, sound |
| 39 | `photo-memories` | A shared album with stories | Files and images, captions by several people |
| 40 | `household` | One page for a home | Chores, meals, groceries and calendar from earlier examples, in one application |

Every level covers several parts of life. Health, food, money, home, learning,
travel, family, play, making things and memory each appear at least twice.

## Practice: more patterns at each level

`patterns/examples/learn/practice/` holds patterns that introduce nothing new.
Each one names its level and uses only ideas up to that level, in another part of
life. They show how far the ideas of a level reach, and give a reader something
to compare with after an own attempt.

| Level | Pattern | Use |
| --- | --- | --- |
| 1 | `row-counter` | Keep count of rows and repeats while knitting |
| 1 | `coffee-ratio` | Water for the coffee that is left, and the steps of a pour |
| 1 | `score-pad` | Keep score for two sides at a table game |
| 2 | `lent-things` | What was lent to whom, and since when |
| 2 | `quote-jar` | Sentences worth keeping, one of them each time |
| 2 | `home-inventory` | What is in which room, and where the receipt is |
| 2 | `day-plan` | Tasks for the morning, the afternoon and the evening, with all rows under their headings |
| 3 | `savings-goal` | Save for something, and see when it is reached |
| 3 | `moon-calendar` | The moon tonight and the next full moon |
| 3 | `garden-year` | When to sow, plant and harvest |
| 3 | `car-care` | What the car or bicycle needs next, by date or distance |
| 4 | `chord-sheet` | A song with chords that moves to another key |
| 4 | `phrase-book` | Phrases for a trip, by situation, with search |
| 4 | `family-tree` | Who belongs to whom, drawn from a list |
| 4 | `word-of-the-day` | A word puzzle with six tries |
| 4 | `medicines` | What to take today and how long it lasts, with the day where the person lives |
| 5 | `pixel-canvas` | Draw one small picture together |
| 5 | `potluck` | Who brings what, and what is still missing |
| 5 | `tool-library` | Neighbors lend each other tools |
| 5 | `quiz-night` | Answers stay closed until everybody has answered |
| 6 | `seating-plan` | Tables for a party, each one a part of its own |
| 6 | `project-rooms` | A renovation with a page for each room |
| 6 | `moving-boxes` | What is in which box of a move, with rows inside rows |
| 7 | `bedtime-story` | A story with the child's own hero, told in turns with a model |
| 7 | `reading-digest` | Pages to read later, each with a short summary |
| 8 | `house-rules` | A flat share proposes rules, and a rule needs everybody's yes |
| 8 | `message-in-a-bottle` | Letters that only the person they are for can read |
| 8 | `flat-hunt` | Friends look for a flat, and the ratings of each one open when everybody has rated it |
| 8 | `choir` | A choir plans rehearsals, and each singer keeps private notes on the songs. Added after a new reader wrote it |

The last ten were written by new readers of the finished material, each for a use
that was still missing:

| Level | Pattern | Use |
| --- | --- | --- |
| 3 | `keep-in-touch` | Friends far away, and whom to call next |
| 3 | `tasting-notes` | The taste of cheeses as shapes, and which are near each other |
| 4 | `job-hunt` | What to do next in a search for a job |
| 4 | `meter-readings` | Electricity, gas and water, and the next bill |
| 4 | `school-timetable` | The week of a child at school, and the bag for the next day |
| 5 | `find-a-date` | Friends find an evening for a dinner |
| 5 | `four-in-a-row` | A game for two on two devices |
| 5 | `our-cat` | Who fed the cat, her weight, and the vet |
| 7 | `interview-practice` | One question at a time, with a model or without |
| 8 | `wish-list` | Birthday wishes, where the person who wishes does not see what is taken |

## Order of work

1. Build 01 alone, with the tools for tests and browser checks that the others
   share. Correct the instructions for builders with what that shows.
2. Build the rest in parallel, two or three neighboring numbers per agent. The
   table says which ideas an example may assume, so the order of building does
   not matter. 40 comes last, because it uses the others.
3. Different agents verify the examples from the files alone. It runs the tests,
   uses each page in a browser, and checks that an example uses no idea before the
   table introduces it. The builder's claims are not evidence.
4. Write `patterns/examples/learn/README.md`, the index for readers, and link it
   from `docs/common/README.md`.
5. Build and verify the practice patterns in the same way.
6. Combine the notes into one report, ordered by how much each finding would help
   the next author.

An example that the runtime cannot support is replaced or reduced, with a note
that says what was missing. Work on the other examples goes on.

## Notes

Builders and verifiers write to files in `notes/` beside this document as they
work. Each note has a kind (documentation, bug, missing feature, surprise), what
was expected, what happened with the exact message, the smallest source that shows
it, and what was done instead. A note says whether its claim was run or only
read.

## Progress

| Numbers | Built | Verified |
| --- | --- | --- |
| 01 to 04 | yes | yes |
| 05 to 07 | yes | yes |
| 08 to 10 | yes | yes |
| 11 to 13 | yes | yes |
| 14 and 15 | yes | yes |
| 16 to 18 | yes | yes |
| 19 and 20 | yes | yes |
| 21 and 22 | yes | yes |
| 23 to 25 | yes | yes |
| 26 and 27 | yes | yes |
| 28 to 30 | yes | yes |
| 31 to 33 | yes | yes |
| 34 and 35 | yes | yes |
| 36 and 37 | yes | yes |
| 38 and 39 | yes | yes |
| 40 | yes | yes |
| Practice, levels 1 to 4 | yes | yes |
| Practice, levels 5 to 8 | yes | yes |
