# Improving pattern creation with an evaluation loop

Status: started. The situations are written. The loop is not built.

An agent in cf-harness is given a situation and writes a pattern for it. This
plan says how the result is scored and how the scores are used to improve what
the agent works with: its prompt and documentation, the example patterns, the
compiler's error messages, the harness, and the pattern language. The target is
the [compiled row runtime](https://github.com/commonfabric/labs/pull/10529) and
its pattern language. The models are the GPT-6 family: Luna, Terra, Sol, and
Astra, from weakest to strongest.

## Native views first

A pattern's views are written in the pattern language unless the interaction
needs more. A guest frame is for games, audio, and other rich interaction, and
for anything the language does not support yet. The two are combined freely: a
native pattern may hold one guest frame that draws a chart with D3. Each use of
a guest frame because something is missing from the language is recorded, since
it says what to add.

## What a pattern has to give

These come from Berni's ratings of generated patterns. They apply to the idea,
the build, and the situations themselves.

- **It brings something before anyone types.** It arrives with content: what an
  agent researched, what the person's own data holds, a map of the place,
  pictures. An empty form that people fill in for each other is the failure to
  look for first.
- **It does the work.** Where an `agent` can look something up, compare it,
  arrange it, or act on it, the pattern uses one, for each person from their
  own data.
- **It adds to what people do together, and more than it takes.** A
  conversation that works in person needs no pattern.
- **It looks and feels like its occasion.** A holiday exchange is festive, and
  something about music plays music from the first touch. Neutral controls
  in a list of cards are right for few of these.
- **People make something together.** Proposing, hiding, and approving are used
  only where the occasion calls for them.
- **It starts inside its situation.** The group is already known, so one
  instance serves one group and nobody has to set up or manage groups.

## Situations

[`situations/`](situations/) holds one JSON file for each situation. All of
them are invented.

| Field | Meaning |
| --- | --- |
| `axes.span` | `app` is used again and again, `artifact` is made for one occasion, and `tailored` is between them |
| `axes.social` | `solo`, `household` (people who know each other well), `group`, or `open` (strangers with the link) |
| `axes.origin` | `person` asked for it, or it came as a `suggestion` |
| `axes.data` | How much existing data comes with it: `none`, `some`, or `much` |
| `brief` | Everything the builder is given: the request, the people, and the data with who may see it |
| `evaluation.surface` | What is expected: `native`, `native-with-guest`, or `guest`. Another choice is a question for the rater and not a failure |
| `evaluation.knows` | What a person knows and the builder is not told. A simulated person acts on it |
| `evaluation.goals` | What each person tries to do, and what shows that it worked |
| `evaluation.mustNotSee` | What has to stay hidden, and from whom |
| `evaluation.changes` | Five later changes, in order |
| `evaluation.great` | What separates a great answer from a correct one, for the judge |

**Only `brief` reaches the builder.** A harness that mounts this repository for
the builder has to leave this directory out. A hidden set of situations is kept
outside the repository, because a builder, or an agent proposing a change, could
read anything kept here.

A goal states an outcome and names no verb or control, because every pattern
has its own. A change comes from a person or is an outside event, and `expect`
says what the right response is:

- `state`: what the pattern holds changes, through something it already offers.
- `source`: the pattern itself has to change.
- `nothing`: the pattern already covers it, or it does not concern the pattern.

`keeps` says what has to survive the change.

## Scores

Each is reported separately. They are not added up, because a total favors
patterns that are safe and alike.

1. **Gates.** It compiles and runs, and nobody sees anything in `mustNotSee`.
   The test of secrecy compares two runs that differ only in the secret.
2. **Goals.** An agent plays each person and pursues the goals through the
   rendered pattern.
3. **First minute.** A judge is shown what each person sees on opening the
   pattern, before any input, and says what it already gives them. A pattern
   that shows only empty fields fails.
4. **Specificity.** With names removed, a judge says which of several
   situations the pattern was made for.
5. **Taste.** A judge compares two patterns for one situation without knowing
   which is which, in both orders. It is trusted as far as it agrees with the
   human rater. At first there is one rater, Berni.
6. **Changes.** The five changes are applied in turn, and goals and taste are
   scored again after the last one.

A failure of the sandbox, the provider, or the runner is recorded as
infrastructure. It counts neither for nor against the pattern.

The idea and the build are scored separately. The ideas are held fixed until the
builder improves.

## The loop

1. Run the situations, several times each.
2. Group the failures by cause.
3. Propose one change, as close to the cause as possible.
4. Run the current version and the changed one side by side.
5. Confirm on the hidden situations.

Before the first change, the current version is compared with itself. The
difference found there is the smallest one that counts later. An old score is
never used as the baseline.

| Change | Decided by |
| --- | --- |
| Prompt, documentation, example patterns | Accepted when the comparison passes |
| Error messages, a missing method of a standard JavaScript type | A pull request with ordinary review |
| cf-harness | A pull request with the evidence, reviewed by a person |
| Meaning of the language | A proposal to Berni, with the failures behind it |

Removing text from the prompt is proposed as regularly as adding it. An example
pattern enters the library when it helps on situations it was not written for.

Luna and Terra do most runs. Sol and Astra confirm that a change does not make
the stronger models worse. The figure to follow is the weakest model that
reaches the bar for each kind of situation.

## Order of work

1. Rate existing generated patterns, and calibrate the judge against the
   ratings.
2. When the new compiler and its test runner are steady, run the loop in a plain
   file workspace over the prompt, the documentation, and the error messages.
3. When the harness can save and run patterns through its
   [Fabric provider](https://github.com/commonfabric/labs/blob/claude/compiled-row-runtime-specs/docs/specs/compiled-row-runtime/27-tool-providers.md),
   run the loop there.
