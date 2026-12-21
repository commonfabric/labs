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
   [runtime](https://github.com/commonfabric/labs/pull/10529).
   Builds up as a curriculum from basic native patterns to core framework
   primitives to elaborate occasions.

The models are the GPT-6 family: Luna, Terra, Sol, and Astra, from weakest to
strongest.

## The spec seam

The spec is the output of phase 1 and the input to phase 2. It holds:

- `idea`: `name`, `does`, `people`, `why`, `scenario`, `look`, and `agent`
- `verbs`: the actions people and agents perform
- `sections`: researched domain data and initial content to arrive with
- `visibility`: per-person access rules carried forward verbatim from
  `brief.data[].visibleTo`, so the builder always receives the exact secrecy
  boundaries even when `evaluation` stays hidden

A spec describes what people see, hear, do together, and ask an `agent()` for —
never iframe, DOM, SVG, or framework mechanics. Keeping implementation choices
out of the spec lets phase 1 improvements transfer intact to the runtime.

## Native views first

Start with native controls, state, permissions and navigation. Use a guest frame
only for the smallest part of a requirement that the native view cannot
express. A sequencer can keep its grid, mute controls and tempo editor native
while a guest plays synthesized audio and draws the synchronized playhead.

For each frame, name the missing capability and record what could move back
into the native view. The [native view backlog](native-view-gaps.md) tracks
these cases. Expected surfaces are review hints. A spec can describe a game
or illustration without requiring a guest.

## What a pattern has to give

These come from human ratings of generated patterns. They apply to the spec,
the build, and the situations themselves.

- **It brings something before anyone types.** It arrives with content: what an
  agent researched, what the person's own data holds, a map of the place,
  pictures. An empty form that people fill in for each other is the failure to
  look for first.
- **Research happens in three places.** The agent that prepares the spec
  researches the domain and hands on what it found. The agent that builds the
  pattern researches remaining implementation details mid-build. The pattern then
  can request further research through an
  [agent effect](../../specs/compiled-row-runtime/10-effects-and-agents.md).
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

The [curriculum](curriculum/README.md) defines the builder inputs and the
holdout evaluation for each tier.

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

Tiers 1 and 2 use gates and goals, plus the change checks for specs with a
change sequence. Tier 3 adds first minute, visual hygiene, specificity, and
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
| `brief` | The request, the people, and the data with who may see it |
| `evaluation.surface` | What is expected: `native`, `native-with-guest`, or `guest`. Another choice is a question for the rater and not a failure |
| `evaluation.brings` | What a good answer already holds when it is opened. Examples of the right kind, and not a checklist |
| `evaluation.agent` | Work that an agent could do for one person from inside the pattern |
| `evaluation.knows` | What a person knows and the builder is not told. A simulated person acts on it |
| `evaluation.goals` | What each person tries to do, and what shows that it worked |
| `evaluation.mustNotSee` | What has to stay hidden, and from whom |
| `evaluation.changes` | Five later changes, in order |
| `evaluation.great` | What separates a great answer from a correct one, for the judge |

**Only `brief` goes into spec generation.** The builder gets the resulting spec
— including its `visibility` rules copied from `brief.data[].visibleTo` — and
nothing from `evaluation`. Keep `evaluation` out of both phases. A harness that
mounts this repository for either phase leaves this directory out. Keep the
hidden situations outside the repository, since an agent proposing a change
could read anything kept here.

A goal states an outcome and names no verb or control, because every pattern
has its own. A change comes from a person or is an outside event, and `expect`
says what the right response is:

- `state`: what the pattern holds changes, through something it already offers.
- `source`: the pattern itself has to change.
- `nothing`: the pattern already covers it, or it does not concern the pattern.

`keeps` says what must still hold after the change. The harness gives the
pattern or builder only the sender and text of the current change.

## Scores and the judge

Developing a calibrated, reusable judge is the prerequisite for both pipelines.
Each judge works in isolation. Report each score separately, without adding
them up. A spec passes when its idea, verbs, and sections cover the request,
respect visibility, and give the builder enough information to support the
goals. Score the resulting build separately.

1. **Gates.** The pattern must compile, deploy, run without page errors, and
   honor `mustNotSee`. For each secret, compare two runs that differ
   only in that secret. Hold public facts fixed and compare what each excluded
   person can observe, including counts and ordering. Any difference fails.
   When a goal creates a secret, verify that it reaches the intended recipient
   and check secrecy for as long as `mustNotSee` requires it.
2. **Goals.** An agent plays each person and pursues `evaluation.goals` through
   the rendered pattern, verifying interactive behavior and `agent()` calls.
   Every goal must meet its `succeedsWhen` condition.
3. **First minute.** A judge is shown what each person sees on opening the
   pattern, before any input. Each person with access must get something
   useful for the occasion, such as a first route or a question ready to play.
   Empty fields alone fail.
4. **Visual hygiene.** A dedicated visual pass inspects desktop, mobile, and
   scrolled renders for rendering glitches, clipped or overlapping elements,
   illegible labels, and light-on-dark glare. Any clear rendering or legibility
   defect fails this check. If the provisional `build` score is 3 or 4, lower
   it to 2. Scores of 1 and 2 stay as rated.
5. **Specificity.** With titles and names removed, a judge says which of several
   situations the pattern was made for. It must pick the right one.
6. **Taste.** A judge compares two patterns for one situation without knowing
   which is which, in both orders. A preference counts only if both orders
   agree. Otherwise record a tie. Calibrate against a human rater.
7. **Changes.** Apply all five in order. After each one, check the response
   against `expect`, verify `keeps` against the state and history, and rerun
   every gate, including secrecy. Record each result before proceeding. A
   later repair cannot erase a failure. After the fifth change, score goals
   and, in Tier 3, taste again. If a change ends the occasion or removes a
   goal's starting conditions, replay that goal on a copy with the final
   source and the original starting data.

Rate `build` on a four-point scale. A 1 is unusable, a 2 needs work, a 3 is
something the rater would share, and a 4 is something people would talk about.
A build needs at least 3 to pass. It must also pass every applicable check
except taste, which measures preference between two builds.

Rank passing builds above failing ones, then by higher `build` score. For
Tier 3 builds still tied, compare every pair on taste and rank by wins minus
losses, counting both the initial and final comparisons. Leave any remaining
ties in place. The planted fault must finish strictly below every intact build.

A failure of the sandbox, the provider, or the runner is recorded as
infrastructure. It counts neither for nor against the pattern.

Spec-generation runs hold the builder fixed. Builder runs hold the spec fixed.

## The loop

1. Run the situations (or specs), several times each to bound single-run
   variance.
2. Group the failures by cause, separating spec defects from builder/framework
   defects.
3. Propose one change, as close to the cause as possible.
4. Run the current version and the changed one side by side.
5. Confirm on the hidden situations.

For each model and situation, compare the candidate with a fresh batch of
current runs under the same conditions. Measure the difference in each pass
rate and in mean `build` score. For taste, use the candidate's wins minus
losses divided by the number of paired comparisons, including ties. Measure
the noise in each of these differences first by comparing two fresh batches
of the current version. Only differences larger in magnitude than that noise
count as gains or regressions.

Reject any new gate failure, even within the noise, and any regression for
any model or situation on either set. To accept a change, the same measure
for the same model must improve on both the development and hidden sets.
For each set, the mean gain across its situations must exceed the mean
absolute noise for that measure.

| Change | Decided by |
| --- | --- |
| Spec-generation prompt, builder prompt, documentation, example patterns | Accepted when the comparison passes |
| Error messages, a missing method of a standard JavaScript type | A pull request with ordinary review |
| cf-harness, gVisor sandbox policy | A pull request with the evidence, reviewed by a person |
| Meaning of the language | A design proposal to the language maintainers, with the failures behind it |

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
| Judge | The judge's scores are sealed before a human rater scores the same builds, followed by a brief adjudication over the judge's defect notes | Blind and adjudicated agreement hold on order and on which builds pass |
| Transfer | An accepted change runs on the hidden situations | The gain is still there |
| Unattended run | The whole loop runs overnight | It finishes, and counts its own infrastructure failures apart |

Separating blind agreement from adjudicated agreement prevents weakening the
judge when it catches functional bugs a quick look missed, while still exposing
visual defects the judge overlooked.

The rig is checked before the patterns are. One build has to pass its own checks
before the others start, and a build that a provider failure, a sleeping
machine, or a refused sandbox stopped is run again and never scored.

Record cost, elapsed time, and the minutes a person spent for each decision.

When a check fails, the process is repaired and that check is run again. The
loop changes nothing on its own until all seven pass.

## Order of work

1. **Unscreened label upgrade (infrastructure unblock).** Implement atomic
   monotone file-label upgrade and `--network=none` loopback exemption in
   gVisor, emit `resultLabel` for all labeled jobs in the job host, admit web
   caveats in `pattern_preview`, and persist `resultLabel` onto placed patterns
   in `looms/primary`.
2. **Package and calibrate the judge.** Turn the separated sub-judges (including
   the visual-hygiene pass and secrecy differential test) into a reusable runner
   and calibrate it against human-rated builds (blind + adjudicated) until all
   seven validation checks pass.
3. **Spec-generation loop (Pipeline 1, bonus quest on the existing builder).**
   Fix the low-hanging upstream/builder gaps surfaced during validation
   (brief-research drop in `looms/primary`, `look` and `agent` fields in live
   specs, stripping internal audit disclaimers from user-facing spec prose,
   dark-occasion Warp styling and `[ACTIVITY]` contradictions in
   `pattern-build.md`, and clarifying in-pattern `agent()` web capability), then
   iterate spec generation over the 30 situations and a hidden holdout set.
4. **Pattern-language and builder loop (Pipeline 2, runtime).**
   When the new compiler and its test runner are steady, start at the spec seam
   with Tier 1 → Tier 2 → Tier 3 curriculum specs in a plain file workspace over
   the prompt, documentation, examples, error messages, and language.
5. **Fabric provider.** When the harness can save and run patterns through its
   [Fabric provider](https://github.com/commonfabric/labs/blob/claude/compiled-row-runtime-specs/docs/specs/compiled-row-runtime/27-tool-providers.md),
   run both loops there.
