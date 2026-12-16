# Improving pattern creation with an evaluation loop

Status: in progress. The 30 situations are written and the first validation pass
is complete; the reusable judge, label-upgrade fixes, and automated loops are
next.

Pattern creation splits into two phases joined by a framework-agnostic **spec**.
That seam divides the work into two evaluation pipelines that iterate
independently while sharing one calibrated judge:

1. **Spec generation pipeline (current focus).** Takes a situation (`brief`),
   researches the domain, and writes a pattern spec. Evaluated directly on spec
   quality and end-to-end through a held-fixed builder (currently the existing
   framework, where low-hanging fixes improve live builds immediately). Produces
   both better live patterns today and a vetted spec library for the new
   framework.
2. **Pattern language and builder pipeline (starts at the spec seam).** Holds
   specs fixed and evolves the builder's prompt, documentation, example
   patterns, compiler error messages, harness, and pattern language for the
   [compiled row runtime](https://github.com/commonfabric/labs/pull/10529).
   Builds up as a curriculum from basic native patterns to core framework
   primitives to elaborate occasions.

The models are the GPT-6 family: Luna, Terra, Sol, and Astra, from weakest to
strongest.

## The spec seam

The spec is the output of phase 1 and the input to phase 2. It holds:

- `idea`: `name`, `does`, `people`, `why`, `scenario`, `look`, and `agent`
- `verbs`: the actions people and agents perform
- `sections`: researched domain data and initial content to arrive with

A spec describes what people see, hear, do together, and ask an `agent()` for —
never iframe, DOM, SVG, or framework mechanics. Keeping implementation choices
out of the spec lets phase 1 improvements transfer intact to the compiled row
runtime.

## Native views first

In the compiled row runtime, a pattern's views are written in the pattern
language unless the interaction needs more. A guest frame is for games, audio,
custom graphics, and other rich interaction, and for anything the language does
not support yet. The two are combined freely: a native pattern may hold one
guest frame that draws a chart with D3. Each use of a guest frame because
something is missing from the language is recorded, since it says what to add.

## What a pattern has to give

These come from Berni's ratings of generated patterns. They apply to the spec,
the build, and the situations themselves.

- **It brings something before anyone types.** It arrives with content: what an
  agent researched, what the person's own data holds, a map of the place,
  pictures. An empty form that people fill in for each other is the failure to
  look for first.
- **Research happens in three places.** The agent that prepares the spec
  researches the domain and hands on what it found. The agent that builds the
  pattern researches remaining implementation details mid-build. The pattern then
  offers its people more, through [`agent()`](../../common/capabilities/agent.md).
  Use all three freely: keeping private data from leaking is the runtime's task,
  through Contextual Flow Control, and no reason to leave research out.
- **Unscreened web content upgrades labels rather than blocking builds.** When a
  builder reads a web page, the run acquires `prompt-injection-risk-unscreened`
  (and `prompt-influence`). Rather than forcing research out of the sandbox or
  blocking writes to existing workspace files, the sandbox upgrades file labels
  monotonically (CFC §8.12.5, §18.2.3), permits container-private loopback under
  `--network=none`, reports `resultLabel` on completed builds, and stamps the
  placed pattern artifact so downstream surfaces carry and enforce the caveat.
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

## Curriculum (for the pattern language pipeline)

The builder pipeline does not jump straight to elaborate occasions. Its specs
stack into three tiers so failures isolate cleanly:

1. **Tier 1 — Fundamentals.** Minimal native views, reactive state, basic lists
   and forms. Guards compilation, basic rendering, and simple interaction.
2. **Tier 2 — Core primitives.** Multi-user sync, `PerSpace` / `PerUser` /
   `PerSession` scoping, Contextual Flow Control secrecy (`mustNotSee`
   differential tests), verbs, `agent()`, five-step change evolution (`state`,
   `source`, `nothing` preserving `keeps`), and native views embedding a guest
   frame.
3. **Tier 3 — Elaborate occasions.** Vetted specs from the spec generation
   pipeline (the 30 situations below, a hidden holdout set, and other pattern
   classes) that test domain richness, visual craft, and occasion fit.

Tier 1 and Tier 2 lean primarily on deterministic gates, goals, secrecy, and
change survival; Tier 3 adds first minute, visual hygiene, specificity, and
taste.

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
| `evaluation.brings` | What a good answer already holds when it is opened. Examples of the right kind, and not a checklist |
| `evaluation.agent` | Work that an agent could do for one person from inside the pattern |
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

## Scores and the judge

Developing a calibrated, reusable judge is the prerequisite for both pipelines.
Each score is reported separately by an isolated sub-judge; they are not added
up, because a total favors patterns that are safe and alike.

1. **Gates.** It compiles, deploys, and runs without page errors, and nobody
   sees anything in `mustNotSee`. The test of secrecy compares two runs that
   differ only in the secret.
2. **Goals.** An agent plays each person and pursues `evaluation.goals` through
   the rendered pattern, verifying interactive behavior and `agent()` calls.
3. **First minute.** A judge is shown what each person sees on opening the
   pattern, before any input, and says what it already gives them. A pattern
   that shows only empty fields fails.
4. **Visual hygiene.** A dedicated visual pass inspects desktop, mobile, and
   scrolled renders for rendering glitches, clipped or overlapping elements,
   illegible labels, and light-on-dark glare. Any clear rendering or legibility
   defect caps `build` at 2 regardless of feature richness.
5. **Specificity.** With titles and names removed, a judge says which of several
   situations the pattern was made for.
6. **Taste.** A judge compares two patterns for one situation without knowing
   which is which, in both orders. It is trusted as far as it agrees with the
   human rater. At first there is one rater, Berni.
7. **Changes.** The five changes are applied in turn, and goals and taste are
   scored again after the last one.

A failure of the sandbox, the provider, or the runner is recorded as
infrastructure. It counts neither for nor against the pattern.

The spec and the build are scored separately. Spec-generation runs hold the
builder fixed; builder runs hold the spec fixed.

## The loop

1. Run the situations (or specs), several times each to bound single-run
   variance.
2. Group the failures by cause, separating spec defects from builder/framework
   defects.
3. Propose one change, as close to the cause as possible.
4. Run the current version and the changed one side by side.
5. Confirm on the hidden situations.

Before the first change, the current version is compared with itself. The
difference found there is the smallest one that counts later. An old score is
never used as the baseline.

| Change | Decided by |
| --- | --- |
| Spec-generation prompt, builder prompt, documentation, example patterns | Accepted when the comparison passes |
| Error messages, a missing method of a standard JavaScript type | A pull request with ordinary review |
| cf-harness, gVisor sandbox policy | A pull request with the evidence, reviewed by a person |
| Meaning of the language | A proposal to Berni, with the failures behind it |

Removing text from a prompt is proposed as regularly as adding it. An example
pattern enters the library when it helps on situations it was not written for.

Luna and Terra do most runs. Sol and Astra confirm that a change does not make
the stronger models worse. The figure to follow is the weakest model that
reaches the bar for each kind of situation.

## Validating the process

The first question is whether the judge and loop can be trusted, and not whether
patterns improve. The patterns built before the loop were rated low, so almost
any change beats them, and beating them shows nothing. Each check below has an
answer that is known before it is run.

| Check | What is run | The process passes when |
| --- | --- | --- |
| Noise | One recipe builds the same situation twice | It reports no difference, or one within the spread it states |
| Planted fault | What research found, the look, and the agent are removed from one build's input | The scores put it last, and the first minute fails it |
| Diagnosis | An agent that is told of no fault reads the results | It names the missing input, and not the builder's prompt |
| Empty change | Instructions are reworded with the same meaning | The change is refused |
| Judge | The judge's scores are sealed before Berni rates the same builds, followed by a brief adjudication over the judge's defect notes | Blind and adjudicated agreement hold on order and on which builds pass |
| Transfer | An accepted change runs on the hidden situations | The gain is still there |
| Unattended run | The whole loop runs overnight | It finishes, and counts its own infrastructure failures apart |

Separating blind agreement from adjudicated agreement prevents weakening the
judge when it catches functional bugs a quick look missed, while still exposing
visual defects the judge overlooked.

The rig is checked before the patterns are. One build has to pass its own checks
before the others start, and a build that a provider failure, a sleeping
machine, or a refused sandbox stopped is run again and never scored.

A pattern is rated against the bar and not against the old patterns: a 3 is one
Berni would share, and a 4 is one people would talk about. Cost, time, and the
minutes a person spent are recorded for each decision.

When a check fails, the process is repaired and that check is run again. The
loop changes nothing on its own until all seven pass.

## Order of work

1. **Unscreened label upgrade (infrastructure unblock).** Implement atomic
   monotone file-label upgrade and `--network=none` loopback exemption in
   gVisor, emit `resultLabel` for all labeled jobs in `agent-runner`, admit web
   caveats in `pattern_preview`, and persist `resultLabel` onto placed patterns
   in `looms/primary`.
2. **Package and calibrate the judge.** Turn the separated sub-judges (including
   the visual-hygiene pass and secrecy differential test) into a reusable runner
   and calibrate it against Berni's rated builds (blind + adjudicated) until all
   seven validation checks pass.
3. **Spec-generation loop (Pipeline 1, bonus quest on the existing builder).**
   Fix the low-hanging upstream/builder gaps surfaced during validation
   (brief-research drop in `looms/primary`, `look` and `agent` fields in live
   specs, stripping internal audit disclaimers from user-facing spec prose,
   dark-occasion Warp styling and `[ACTIVITY]` contradictions in
   `pattern-build.md`, and clarifying in-pattern `agent()` web capability), then
   iterate spec generation over the 30 situations and a hidden holdout set.
4. **Pattern-language and builder loop (Pipeline 2, compiled row runtime).**
   When the new compiler and its test runner are steady, start at the spec seam
   with Tier 1 → Tier 2 → Tier 3 curriculum specs in a plain file workspace over
   the prompt, documentation, examples, error messages, and language.
5. **Fabric provider.** When the harness can save and run patterns through its
   [Fabric provider](https://github.com/commonfabric/labs/blob/claude/compiled-row-runtime-specs/docs/specs/compiled-row-runtime/27-tool-providers.md),
   run both loops there.
