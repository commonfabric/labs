---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# How new readers got on with the material

Twenty-five agents that had not seen the pattern language each wrote one pattern on
January 2, 2027, with tests, and recorded every run of `cf test`. Some could read
the learning examples and the rest of the documentation. The others had the
documentation and all patterns outside `patterns/examples/learn/`. No run used a
server or a browser, so this measures how hard it is to write a pattern that
compiles and passes its tests, and not how good its page is.

| Reader | Pattern | Material | Runs | Did not compile |
| --- | --- | --- | ---: | ---: |
| a1 | My medicines | with the examples | 9 | 7 |
| a2 | My medicines | without them | 18 | 16 |
| b1 | School run | with the examples | 22 | 20 |
| b2 | School run | without them | 23 | 20 |
| c1 | Flat hunt | with the examples | 18 | 11 |
| c2 | Flat hunt | without them | 13 | 9 |

In this first round the examples saved clearly more than they cost in one pattern
of three. In Flat hunt, c1 also chose a stricter design for closed ratings than
c2. Five of the six named a list inside a list as what cost them most, from 3 of 9
runs (a1) to about 10 of 22 (b1), and the sixth named it second. None of the
examples showed one. After that, `REFUSALS.md`, `day-plan` and `moving-boxes`
were added, and the index was extended.

| Reader | Pattern | Material | Runs | Did not compile |
| --- | --- | --- | ---: | ---: |
| b3 | School run | with the additions | 13 | 8 |
| b4 | School run | with the additions | 4 | 1 |
| d1 | Band book | with the additions | 8 | 3, all in tests |
| d2 | Band book | without the examples | 17 | 14 |

The third round used two new tasks and the finished examples, after the last
review.

| Reader | Pattern | Material | Runs | Did not compile |
| --- | --- | --- | ---: | ---: |
| e1 | Our cat | with the examples | 15 | 2 |
| e3 | Our cat | with the examples, a smaller model | 5 | 3 |
| e2 | Our cat | without them | 17 | 13 |
| f1 | Choir | with the examples | 11 | 3 |
| f2 | Choir | without them | 29 | 21 |

The tests of e1 passed at the third run. It then used eight runs to try its page
with the entries of two years. Over all rounds, the six readers without the
examples had 9 to 21 runs that did not compile, 15.5 on average. The six with
`REFUSALS.md`, `day-plan` and `moving-boxes` had 1 to 8, on average 3.3.

The fourth round were ten readers with the examples. Each wrote one of the later
practice patterns, and then used it in a browser. The numbers are from before the
browser.

| Pattern | Runs | Did not compile |
| --- | ---: | ---: |
| `keep-in-touch` | 2 | 0 |
| `four-in-a-row` | 3 | 1 |
| `tasting-notes` | 5 | 2 |
| `find-a-date` | 5 | 2 |
| `school-timetable` | 6 | 3 |
| `meter-readings` | 7 | 4 |
| `job-hunt` | 7 | 3 |
| `our-cat` | 8 | 4 |
| `wish-list` | 8 | 4 |
| `interview-practice` | 12 | 9 |

That is 3.2 on average. In `interview-practice` six of the nine had one cause that
`REFUSALS.md` did not name: `generateText` in a `map` under a constant. Three
readers lost a run to `align-content`. After these ten, both are on the page.

Then each pattern was checked by the writer of another one. Every check found
at least one fault that the writer had missed with all tests passing and after use
in a browser: an answer lost when the host settles the date (`find-a-date`), a line
saved with the wrong friend (`keep-in-touch`), a use of gas that was "150% more"
because a year was compared with four weeks (`meter-readings`), wrong days from a
date field (`job-hunt`).

All three readers of "Our cat" wrote the same hole, and no test or message showed
it: one `remove` handler took several optional entries and checked the author of
only the first. An event with two entries removed somebody else's. Each found it
by reading their own code again.

One or two readers for each case are few, and b3 and b4 differ by a factor of
three. All readers but e3 were the same kind of agent. People may fail in other places.
Some readers of the first round also saw single lines of these notes in the output of a
search over `docs/`.

What the readers asked for most:

1. An explanation of a list inside a list, by the text of the message. Nine of the
   first ten records mention it, and the messages (`cannot capture`, `expected a list
   pipeline`, `unsupported list source`) do not name the case or the solution, a
   part.
2. All errors in one run. The compiler stops at the first one, so each further
   error needs another run.
3. The CSS properties and the attributes that are accepted. `dom.d.ts` declares
   some that the compiler refuses, such as `inputmode` and `min` on `input`.
4. `compiled.md` divided by what a first pattern needs. It has about 3,500 lines.
5. A way to test a part that takes a `Verb`, or a sentence that there is none.
6. The day at the place of the person who looks at the page.
