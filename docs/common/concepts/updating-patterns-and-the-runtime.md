# Updating patterns and updating the runtime

Read this before you change how a pattern is upgraded, or change anything in
the runtime that installed patterns depend on. It states the philosophy: who is
responsible for an update, who is asked, and how much may change. The first
sections describe where this is going, and little of that is built.
[What is built](#what-is-built) says what works now and what to do until the
rest exists. The specification modules linked at the end hold the exact rules.

## The model is the web browser

Common Fabric is meant to be an open ecosystem. Operators provide
infrastructure and cannot see the data or the private source of the people they
serve. That is close to the web, and updates work the way browser updates do:

| On the web | Here | What they do about a runtime update |
| --- | --- | --- |
| The browser's maker | The maintainers of this repository | Make it safe, and answer for what it breaks |
| The hosting provider | The operator of a deployment | Deploys it. Cannot inspect what it does to a person's data |
| The site's developer | The publisher of a pattern, and the agent that writes it | Is asked rarely, when the source has to change |
| The visitor | The owners and members of a space | Are not asked |

A browser changes under every site several times a year. It fixes bugs, and it
tightens security rules and sometimes relaxes them. Its makers do this
carefully, try not to break existing pages, and occasionally break some for a
good reason. They almost never ask the visitor. We take the same position.
**Most runtime updates are fine, and the work of making them safe is ours.**
Do not add an approval, a version pin, or a refusal to move that work to
someone else.

## Two kinds of update

A **pattern update** changes the pattern's source. It needs an owner's
authority: an owner saves the new source, or has recorded a follow that lets a
publisher's later releases in. Nothing else brings new source into a space.

A **runtime update** changes the server, the compiler, the core, or the data
they are built with. The source stays the same, so nobody approves anything
again. Owners approved source. The plan is what our compiler makes of it, and a
space already relies on our core to run the plan and enforce its labels.

The rest of this document is about runtime updates.

## What a runtime update may do

It may change what an installed pattern does. A compiler fix that changes
nothing would not be a fix. In particular, it may:

- **Tighten a label or a check.** The tighter label holds for stored rows too.
- **Relax a label or a check** that was stricter than it needed to be. If every
  relaxation needed a person's approval, we could never correct a rule that is
  too strict.

A change to what Contextual Flow Control decides still goes through its
specification first
([the procedure](../../development/cfc-spec-correspondence.md)). That review is
where a relaxation is argued. It does not happen again in each space.

The recompiled plan keeps write access because the lock keeps the identifiers
of the handlers that may write each field. An endorsement covers the plan hash
it names. If recompilation changes that hash, the new plan needs its own
endorsement wherever one is required. LABEL-126 specifies how to extend an
endorsement to a recompilation of the same bundle. The runtime does not yet
implement that extension.

A looser label would also apply to stored rows. Suppose the source says that
members may read a note, and a compiler wrongly made that "only the author".
After a later build corrects it, members could read the old notes too. A note
computed from the author's private data keeps the label it got from that data.

This needs a server that compiled the source itself. The plan of a followed
release comes from the publisher. Until our server has compiled that source with
the same result, an update of a followed pattern relaxes nothing. The server
compiles the source itself after it installs a release, where the publisher
offers the source and the follow keeps it.
[What is built](#what-is-built) names one exception.

A page can look different after a recompile, without a save. Something that a
compiler fault kept from working can start to work. For example, an older
compiler stored the fields of a theme without their names, so the theme had no
effect. After the recompile, the page has the theme's colors and fonts. The
state inspector shows "server" for a version that the server compiled, and the
succession in the `lineages` view
([LIFE-68](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md))
marks it.

A label that becomes looser by accident is a security bug, like any other.
[Finding regressions](#finding-regressions) describes how to find those.
Refusing every relaxation is not the way to do it.

## When a change would break patterns

Use the first of these that works:

1. **Change nothing the pattern can notice.** Most changes are of this kind.
2. **Convert it ourselves.** The server compiles the stored source again, or
   the core or compiler carries a mechanical migration.
3. **Ask the publisher.** This is for a change that needs a decision about what
   the pattern should do. The publisher is told what changes, why, and by when.
   Their agent updates the source, and followers get it as a release.
4. **Let a user's agent change a fork**, where the publisher does not respond.

Asking someone makes sense only when an agent could decide something that we
cannot do mechanically. If the answer would be the same for every pattern, it
belongs in step 2.

We can break patterns more often than browsers break pages, for two reasons the
web does not have:

- **Agents write nearly all patterns.** Once a publisher is notified, their
  agent can do the upgrade. On the web, a person had to find the time.
- **Users can fork.** An owner can take over a pattern's source, have an agent
  fix it, and go on with almost the same rights. What a fork loses is
  integrity: endorsements of the original do not cover changed code. Ideally it
  loses that only for the parts that were changed.

This is not permission to do it often. Each break costs work for many people
and agents, some patterns have nobody looking after them, and a runtime that
keeps breaking things is one nobody builds on. A change that breaks patterns
states what it gains and why steps 1 and 2 were not enough.

**Remove old behavior in two releases.** The first runs both the old and the
new form and converts installed patterns in the background, including those in
spaces nobody has open. A later one removes the old form, once no installed
plan uses it or the remaining publishers have had their notice. An urgent
security fix may skip this and stop some patterns. It says so.

## Why we do not ask users

A person using a space usually cannot tell whether a label change is safe. If
we ask anyway, the answer is nearly always "yes", because the change is nearly
always fine. People learn to approve without reading. The dialog then protects
nobody, and an attacker who can cause one gets an approval.

So a runtime update never prompts. The space records what changed, and an owner
or their agent can read it there.

**The exception is a setting for the most sensitive data.** A pattern, or an
owner for an instance, may state that a runtime update must never relax
anything: a label, who may write, a required confirmation. An update that would
is then held back until an owner decides. All instances of a pattern in a space
run one plan, so this holds back all of them. If the runtime drops the old form
in the meantime, the pattern stops there. That is the cost of the setting, and
why it is off by default and why no interface should suggest it for ordinary
data.

## Finding regressions

Browsers find most breakage before a release reaches everyone, by testing
against known pages and by collecting anonymous failure reports from early
releases. The equivalents here are:

1. **Compare the patterns we can read.** Continuous integration compiles the
   patterns in this repository with the old and the new compiler, and lists by
   kind how the plans differ. Generated patterns can be compared the same way,
   which is not built.
2. **State what should change.** A compiler change names the effects it is
   expected to have, such as `confidentiality relaxed` or `writers`, in its file
   in `runtime/core/compiler/plan-changes/`. Continuous integration fails where
   an unchanged pattern shows such an effect and the file does not name it.
3. **Do a blind run.** This is our canary release. The new build compiles the
   patterns installed in a deployment without installing the results. Nobody
   sees the patterns. It reports only from a fixed list: the kind of
   difference, the compiler's error code, the kinds of language construct
   involved, and coarse counts. It never reports a name, a literal, source
   text, an identifier of a space or a lineage, or a hash, since a hash
   confirms a guess about which pattern a space runs. Whoever runs the server
   turns this report on and names who receives it. Otherwise none is made.
4. **Reproduce it from the report.** The generator builds patterns from the
   reported constructs until one shows the same difference.
5. **Enlist the publishers' agents.** A publisher can read their own source, so
   their agent can try the new build early and report failures in detail, or
   send us a small example. This is voluntary.

The blind run still says something about private source, so its report is a
deliberate, reviewed release of information with a fixed format. It is not
logging.

When a regression gets through, we fix it in the next runtime update. That fix
reaches every space the same way, without asking anyone.

## What a runtime change has to do

Find the first row that describes the change.

| Change | Installed plans | Stored data |
| --- | --- | --- |
| Data the core is built with: Unicode tables, time zones, SQLite, mathematical functions | Untouched. They run with the new data | Rebuild what was computed from the old data |
| A faster executor, or a fix to an operation that was wrong | Untouched | The same |
| A new operation, or a new part of the plan format | Untouched. Only newly compiled plans use it | Untouched |
| A compiler fix that installed patterns should get, or a change after which the core cannot run an installed plan | The server compiles them again from their stored source | Rewritten only where a type changed or a label requires new evidence |
| A change after which stored source no longer compiles or no longer means the same | See [When a change would break patterns](#when-a-change-would-break-patterns) | Depends on the change |

### Changing Unicode or time zone data

A browser updates its Unicode tables and time zones without asking the author
of any page. The same holds here. These versions belong to the build of the
core and are not part of a plan's execution profile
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

## What is built

| Part | State |
| --- | --- |
| Changing the core's data | Works. The execution profile in the code is one fixed name that states no data version |
| Follows, releases, and an owner taking over a followed pattern with `cf unfollow` and `cf save` | Works. An endorsement stays with the plan hash it names. |
| Checking that a followed release's source compiles to its plan | Works where the publisher offers the source (`cf publish --offer-source`) and the follow keeps it (`cf follow --keep-source`). The plan's source record names a compiler version once the server got the same plan (LIFE-97). A server that compiles in its own process (`--compile-mode in-process`) leaves out releases from other servers. A save by an owner who has taken over that release uses the result (LIFE-96). The server compiles a refused plan again only if its record names a version |
| Keeping a space open when the core cannot run one of its plans | Works on a server that holds many spaces. Only the instances of that plan, and of plans that link it, are unavailable. Their data stays, and the server's log names the plan. A branch on which a version was saved that does not decode is unavailable as a whole. Change 8 of [this plan](../../plans/runtime-layers/01-reasons.md) removes that limit. A worker that serves one space does not start when a stored plan does not decode |
| Recompiling an installed pattern on the server's own decision | Works for a plan that the core refuses, for one with an outdated form that the core names, and for one from before a fix the compiler lists for installed patterns (LIFE-99). An older compiler version must have made the plan from source that the space keeps. The server does it after it opens the space. It installs no result with a relaxed label or integrity floor yet, and none that needs stored rows rewritten. If recompilation fails, a refused plan stays unavailable until a later compiler succeeds or an owner saves a version that the space can take. An outdated plan or one that lacks a listed fix keeps running. A followed pattern gets listed fixes with its next release. The server does not recompile other plans. Where a publisher replaces a followed pattern by another one, a space whose plan the server recompiled does not take the replacement yet. The server replaces no plan where the operator's settings name plans by their hashes, and no release of the Proposals pattern. It also keeps a plan that still runs while the space offers a release of it |
| Keeping write access and endorsements when a pattern is compiled again | Write access follows the handler identifiers in the lock. An endorsement covers only the plan hash it names. Extending it to a new hash for the same bundle (LABEL-126) is pending. |
| Saving over a plan that an older compiler made | Works where the compiler relaxed a label or a check. Only what the new source loosens is refused (LIFE-96). A confidentiality label that the compiler tightened applies to stored rows without rewriting them. A raised integrity floor requires a check of the evidence for each stored value. A save is still refused where stored rows would have to be rewritten, for example for a new type. After a label was relaxed, a handler that reads a field and writes the result back to it, such as `s.done = !s.done`, is refused on rows where it had done so before. A compiler change that relaxes a label has to wait until that works |
| Relaxing a label in a runtime update without a save, or in a release that a follow brings | Not built. The upgrade check refuses every loosened label there, whether the source or the compiler caused it |
| Comparing plans between two compilers | Works for the patterns in this repository. A pull request that changes the compiler shows the differences by kind in its job summary, and a warning for each kind of relaxed label. A difference fails the pull request only where the compiler gets no new version, or where it is a looser label, another writer, a retired number, a refusal or a plan that only one compiler makes, and the file of the change does not name it. A comparison that cannot run fails it too. Generated patterns are not compared |
| Checking that a server can update its own patterns | Works for Home, Proposals and Profile. `deno task check-system-patterns` fails a pull request where the update from the base commit's version is refused, by the deployment or by a space with rows that follows it. It names the pattern and the reason |
| The setting that forbids relaxations | A pattern states it with `pattern(fn, { runtimeUpdates: "never-relax" })`, and an owner for a pattern in a space with `cf runtime-updates`. The server keeps the installed plan if compiling it again would loosen it. A save is refused if it keeps something that only a newer compiler relaxed, also in an embedded pattern, wherever the source puts it. It is accepted if the source states the stricter form itself, or after the owner withdraws the statement. A statement in the source cannot be withdrawn this way, and no command admits an update that it holds back. Where the server cannot compile the installed source again, only the labels of stored rows are judged, and the save says so. The statement holds back no release that a follow brings. `cf lineages` lists the owner's statement |
| The blind run and notices to publishers | Not built |

**The missing parts are not a reason to hold back a runtime update.** Until
they exist:

- Prefer a change that leaves installed plans running. If the core can cheaply
  run both the old and the new form, let it.
- If installed patterns have to be saved again, because the server cannot
  replace their plans itself, say so in the pull request. Say which ones and
  who will do it. Their instances are unavailable until then.
- Review a compiler change for labels that became looser or tighter without
  anyone intending it. `deno task compare-row-plans` lists them for the
  patterns in this repository.
- Add a file to `runtime/core/compiler/plan-changes/` in every change after which
  the compiler can give another plan for the same source or refuse it, or the
  verifier can refuse an installed plan. The `README.md` there says what to
  write. Never remove, rename or change a file that is on `main`.
  `deno task compare-row-plans` fails where a pattern in this repository shows
  such a change and no file was added, and where an earlier file or the closed
  list in `src/version.rs` was changed. It prints the effects that the file has
  to name. The server compiles a refused plan again only with a later version of
  the compiler (LIFE-99).
- If a new check of the plan verifier covers more than a pattern's pages, leave
  stored plans out of it (`predecessor` in `runtime/core/verify/src/plan/`)
  where an upgrade does not rely on it. An upgrade also checks the plan that it
  replaces (LIFE-98).
- If installed patterns should get a compiler fix without a save, wait until the
  fix is on `main`, and add its version to `INSTALLED_FIXES` in
  `runtime/core/compiler/src/version.rs`. Say what a plan from before it lacks.
  The reason has to be a wrong result, or a saving that you measured on
  installed patterns. The server compiles eligible plans on first use. An
  open page reloads if its plan changes. If a particular form is wrong and
  most plans do not have it, name the form in `outdated()` in
  `runtime/core/exec/src/space_instance/recompile.rs` instead.
- Before a server with such a fix or a stricter verifier is deployed, check
  which forms of plan the earlier server knows. The new server may install a
  plan in a form the earlier server does not know. After a rollback, that
  pattern is unavailable until the newer server is back.
- Do not build a stricter rule as a stand-in for the missing parts.

Four cases still have no solution. An owner's save does not help in the
second and the third:

- **Plans with no source.** A space can hold a plan without its bundle, and a
  publisher can offer a release without one. The server cannot compile those
  again.
- **Plans refused for a label flow.** The comparison with the new plan relies on
  the label flows of the old one (LIFE-98). An upgrade therefore does not
  replace such a plan, and its instances stay unavailable until an upgrade can
  also correct the labels of stored rows.
- **Plans that do not decode.** An upgrade compares the new plan with the old
  one. When this build cannot decode the old plan, neither the server nor an
  owner can replace it (LIFE-98). Its instances stay unavailable until a build
  decodes it.
- **Replaying old events.** The store refuses a storage upgrade while its
  retained history names a plan the core cannot run (STORE-71). Undo and
  recovery do not need that, because they use recorded values.

## Where the rules are

- [Lifecycle and migration](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md):
  saving, runtime updates (LIFE-90 to LIFE-93), what an upgrade keeps, and when
  it is refused.
- [Releases and following](../../specs/compiled-row-runtime/25-releases-and-following.md):
  how a publisher's later versions reach a space.
- [Core execution](../../specs/compiled-row-runtime/04-core-execution.md): the
  execution profile and the data a core is built with.
- [Using cf](../../development/cf.md): the commands for saving, checking,
  publishing, and following.
