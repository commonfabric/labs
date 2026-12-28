# Development

How to work in this repository: coding style, dependencies, running things
locally, testing, debugging, and the policies that govern continuous
integration.

Documents about a single feature, or about one aspect of the runtime, live in
[`../features/`](../features/README.md) instead. The rest of the tree is mapped
in [`../README.md`](../README.md).

## Start here

- [`DEVELOPMENT.md`](DEVELOPMENT.md) — coding standards, design principles, the
  word choice all prose here standardizes on, and the build and test workflow.
  Read this first
- [`code-comment-style.md`](code-comment-style.md) — how a comment is written:
  what earns one, the rule that a comment describes the system as it stands and
  the shapes that break it, the Markdown markup comments and error messages
  share, the `debugStr` template tag for putting a value into a message, and
  what a doc comment carries
- [`imports.md`](imports.md) — why a file's dependencies belong in its import
  list, the two lint rules that keep them there, and what earns a deferred
  `import()` the ignore directive that keeps it
- [`LOCAL_DEV_SERVERS.md`](LOCAL_DEV_SERVERS.md) — start the server and
  browser shell with `bin/cf dev`
- [`TESTING.md`](TESTING.md) — running the test suites, and how unit and
  integration tests are structured. This is the hub that links the other testing
  documents
- [Debugging](debugging/README.md) — isolate a compiler, state, session
  or rendering failure
- [`runtime-layers.md`](runtime-layers.md) — which part of the runtime decides
  what, which statements always hold, and how to change a check, a refusal or a
  label rule. Read it before you treat another space, another server, an agent
  or one particular pattern differently
- [`cfc-spec-correspondence.md`](cfc-spec-correspondence.md) — changing
  Contextual Flow Control: where the specification lives, how to classify a
  change, when the specification moves first, and what a pending ruling permits
- [Updating patterns and updating the runtime](../common/concepts/updating-patterns-and-the-runtime.md)
  — read it before a change to the core, the compiler, or their data (a Rust
  toolchain or Unicode upgrade included) that affects installed patterns: why
  nobody has to approve it, and what the change has to do
- [`automated-gates.md`](automated-gates.md) — what `deno task check`
  type-checks, how the trees it leaves out are recorded, and the gates that fail
  CI on their own. Read it before you push

## Dependencies and configuration

- [`DEPENDENCIES.md`](DEPENDENCIES.md) — adding a dependency, rolling one, the
  version pins the repository requires, and how to diagnose a dependency failure
- [`CONFIGURATION.md`](CONFIGURATION.md) — a categorized guide to environment
  variables, build flags, command-line arguments, and developer tasks, with
  pointers to the schemas that actually define them
- [`EXPERIMENTAL_OPTIONS.md`](EXPERIMENTAL_OPTIONS.md) — the single registry of
  every experimental flag: what it gates, its default, its intended end state,
  and how it will be removed. Update it in the same change that adds, changes,
  or removes a flag

## Testing

- [`unit-test-coding-style.md`](unit-test-coding-style.md) — how a unit test
  file is shaped: where it goes and what it is named, how its `describe()` and
  `it()` blocks nest, which assertions to reach for, and the matcher traps that
  produce a test which cannot fail
- [`UI_TESTING.md`](UI_TESTING.md) — reaching into shadow DOM from an
  integration test, and why accessibility locators are the preferred way
- [`waiting-in-tests.md`](waiting-in-tests.md) — waiting on a real event rather
  than polling: which primitives to reach for, and the few places where a
  browser harness backstop

## Continuous integration, deployment, and measurement

- [Compiled row reference machine](compiled-row-reference-machine.md) —
  measurement conditions and stable storage checks
- [`pr-review-comments.md`](pr-review-comments.md) — reading the review comments
  on a pull request: the commands that list a reviewer's findings and tell you
  which threads are still open, which automated reviewers post here, and why
  `gh pr view` returns none of it
- [Deployment](deploying.md) and [update rehearsals](space-clone-rehearsal.md)
  cover serving and checking an isolated copy
- [`open-previous-deployment.md`](open-previous-deployment.md) — the check that
  a new `cf` can go on with a deployment that the last published one wrote
- [`CI_PERFORMANCE.md`](CI_PERFORMANCE.md) — how continuous-integration wall
  time is tracked, the dials that govern the lanes, and when to move them
- [`COVERAGE.md`](COVERAGE.md) — measured sets and the coverage gate
- [`test-records.md`](test-records.md) — the record of every test execution:
  what gets recorded, the environment surface, opting a workstation in with a
  personal key, and reading the public store
- [`test-records-adoption.md`](test-records-adoption.md) — implementing the
  test-run record system in another repository of the organization: what is
  shared, what the repository adds, and the rules that are not optional
- [`test-selection.md`](test-selection.md) — what a test is worth running, how
  to ask why one did or did not run, where the dials are, and what the publisher
  does
- [Benchmarks](BENCHMARKS.md) — dashboard and native measurements
- [Watershed benchmarks](watershed-benchmarks.md) — published shell, installed
  patterns and isolated host diagnostics
- [Pattern tests](pattern-tests.md) — actor scenarios and refusals

## Priorities

- [`ENGINEERING_PRIORITIES.md`](ENGINEERING_PRIORITIES.md) — the dimensions
  along which our work reaches users, and the shared language for arguing about
  where to focus
- [`PERFORMANCE_PROGRAM.md`](PERFORMANCE_PROGRAM.md) — the speed dimension
  turned into measurements and candidate projects

## Skills and reference

- [`skill-authoring.md`](skill-authoring.md) — what belongs in a repo-local
  skill: the map and the values an agent cannot derive, rather than a procedure
  a capable model already follows
- [`skill-audit.md`](skill-audit.md) — the two mechanisms that keep the facts in
  a skill honest, including the `deno task check-skill-facts` tripwire

## Tools

These are not documents but they belong in the same reach, because nothing else
in the tree names them.

- `deno task docs-links` (`scripts/docs-links.ts`) — the link graph of `docs/`.
  `--orphan` lists documents nothing links to, which is what an index entry
  someone forgot looks like from the outside; `--dot` and `--json` give the
  graph itself; `--html` writes a self-contained interactive viewer. Pass
  `--history` to include the archive, which is excluded by default. Useful when
  restructuring the tree, and largely beside the point otherwise
- `deno task check-docs` — type-checks the TypeScript and TSX blocks embedded in
  these documents. [`../check.md`](../check.md) defines the context comment a
  block uses to pick its scaffold
