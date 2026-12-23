# Updating patterns and updating the runtime

Read this before you change how a pattern is upgraded, or change anything in
the runtime that already installed patterns depend on. It states who decides
each kind of update. The specification modules it links hold the exact rules.

## Two kinds of update

| | A pattern update | A runtime update |
| --- | --- | --- |
| What changes | The pattern's source | The server, the compiler, the core, or the data they are built with |
| Who decides | An owner of the space, by saving or by following a publisher | The operator of the deployment |
| What a space's owner does | Saves, or follows once | Nothing |
| What it may change | Anything the upgrade rules allow | Nothing the source does not already say |

An owner approves source. A plan is what the compiler makes from that source,
so a plan compiled again from the same source needs no second approval. The
owner already relies on the server's core to run every plan and to enforce
every label ([The trusted base](../../specs/compiled-row-runtime/04-core-execution.md#the-trusted-base)).

Three rules follow:

1. **New source needs an owner's authority.** A save comes from an owner. A
   later release installs under a follow that an owner recorded. Nothing else
   brings new source into a space.
2. **A runtime update asks nothing of owners or publishers, and leaves every
   space working.** If a runtime change would stop installed patterns, the
   change is not ready to deploy. A security fix may stop a pattern that
   cannot run safely. Its release says which patterns stop and why.
3. **A runtime update brings in no new behavior under the name of a
   recompile.** If compiling the same source gives a plan that stores, admits,
   or sends something different, the server does not install it on its own.

## What a runtime change has to do

Find the first row that describes the change.

| Change | Installed plans | Stored data |
| --- | --- | --- |
| Data the core is built with: Unicode tables, time zones, SQLite, mathematical functions | Untouched. They run with the new data | Rebuild what was computed from the old data |
| A faster executor, or a fix to an operation that was wrong | Untouched | The same |
| A new operation, or a new part of the plan format | Untouched. Only newly compiled plans use it | Untouched |
| A change after which the core cannot run an installed plan, or would run it with another meaning | The server compiles them again from their stored source | Untouched |
| A change after which stored source no longer compiles | Avoid it. Keep accepting the source, or ship the security fix described in rule 2 | Untouched |

### Changing Unicode or time zone data

A web browser updates its Unicode tables and time zones without asking the
author of any page. The same holds here. These versions belong to the build of
the core and are not part of a plan's execution profile
([CORE-113](../../specs/compiled-row-runtime/04-core-execution.md#the-executor)).
The plan, its hash, its signed releases, and its follows all stay as they are.

Do these things in the change that updates the data:

- Update every table together, so that the server's build, the browser's build,
  and the compiler use one version.
- Raise the format number of each stored index computed from the tables. Today
  that is the text search index, `FORMAT` in
  `runtime/core/store/src/search/index.rs`. The store then rebuilds it from the
  rows.
- Leave stored rows alone. A row keeps the text a handler wrote.

For a while, an open tab, a native application, or another server may use the
older data. Its predictions and local views can differ for the few characters
that changed. The server that holds a space decides what is stored there, and
a browser gets the new build when it reloads.

### Compiling installed patterns again

The server does this when its core cannot run a plan that a space holds, or
when the operator asks for it, for example to deliver a compiler fix
([LIFE-90](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md#saving-a-pattern)).
It uses the exact source and lock the space holds, verifies the result like any
plan, and compares it with the plan it replaces. It installs the result only
if the two have the same relations, fields, labels, verbs, views, writers, and
reach. Followed patterns are included, because their publisher signed the
source as well as the plan.

Before a deployment switches to a build that needs this, the operator compiles
every distinct bundle in the deployment with the new build. A failure or a
difference is found then, while the old build is still serving.

## What is built

Changing the core's data works today: the execution profile in the code is one
fixed name that states no data version.

Automatic recompiling is **not built**. The server has an operation that
compiles a stored bundle again for an owner, but no command or message calls
it. Until automatic recompiling exists, do not merge a runtime change that
needs it. Three questions have to be settled first:

- **Protected fields and endorsements.** The Contextual Flow Control
  specification treats a recompiled plan as new code. It lets an owner or a
  follow authorize that code to write a protected field, and names no other
  way (§8.15.12). It has to say whether the same source, compiled again by the
  server, keeps the authority of the plan it replaces.
- **Plans with no source.** A space can hold a plan without its bundle, and a
  publisher can offer a release without one. The server cannot compile those
  again.
- **Replaying old events.** The store refuses a storage upgrade while its
  retained history names a plan the core cannot run (STORE-71). Undo and
  recovery do not need that, because they use recorded values.

## Where the rules are

- [Lifecycle and migration](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md):
  saving, recompiling, what an upgrade keeps, and when it is refused.
- [Releases and following](../../specs/compiled-row-runtime/25-releases-and-following.md):
  how a publisher's later versions reach a space.
- [Core execution](../../specs/compiled-row-runtime/04-core-execution.md): the
  execution profile and the data a core is built with.
- [Using cf](../../development/cf.md): the commands for saving, checking,
  publishing, and following.
