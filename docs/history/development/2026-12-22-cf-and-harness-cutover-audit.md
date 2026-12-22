---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Audit of what cf and cf-harness lost, kept and replaced in the compiled row runtime cutover."
---

# What `cf` and `cf-harness` lost in the runtime cutover

Before is `0038f47fce`, the parent of the cutover commit `08fa7a23e2`
(pull request #10529, 2026-12-20). After is `d6759912fa` (2026-12-22).

The status column uses these words:

- **Kept**: the same job is done, perhaps under another name.
- **Replaced**: a different mechanism does the job.
- **Dropped**: a live specification or manual says it is not served.
- **Missing**: no counterpart was found, and no document found says that was
  decided.
- **Broken**: something that still exists refers to something that does not.

"Ran" marks a claim checked with binaries built from the after commit. The rest
comes from reading source, specifications and pull requests. Nothing was run
against a real model gateway, a `runsc` sandbox or a shared deployment.

## Broken

| What | Evidence |
| --- | --- |
| `cf dev --agent` is written to print four `CF_HARNESS_FABRIC_*` exports, which the harness ignores | `runtime/core/cf/src/host.rs` holds the code and `docs/development/cf.md` says to copy them into the agent's environment. The harness binary does not contain the names, and its `describe` output is the same with and without them (ran). The Fabric provider reads only profile `settings`. |
| `cf dev --agent` stops before it prints the exports and the server's URL | It reports that it signed the link, then the server refuses to record the link, with class `policy` (ran). The link lasts one day plus a minute, and `cf dev` admits one day. |
| `cf dev` rebuilds the browser assets at every start | It expects four files in the build manifest. The builder writes five. |
| Module 24 of the specification documents `--fabric-space`, `--fabric-identity`, `--fabric-delegation`, `--fabric-deployment` and `--max-confidentiality` | `cf-harness run --fabric-space` answers "no option of this command" (ran). None of the others is an option of the Rust command either. |
| `scripts/start-local-dev.sh`, `restart-local-dev.sh`, `share-pattern-via-tailscale.sh` and `db_view.sh` | They use `runtime/toolshed`, which the cutover removed. `bin/cf dev` is the replacement. The start script's tests use a stand-in server, so they do not show this. |
| `cf fuse status` and `cf fuse mount` in comments of `runtime/fuse/` | `cf` has no `fuse` command (ran). |
| Requirement RUN-19 says the audit checks AUD-1 to AUD-25 | The Rust audit names 1 to 9, 13 to 15 and 20 to 23. |

## `cf`

### Commands

| Before | After | Status |
| --- | --- | --- |
| `acl ls`, `set`, `remove`, `leave` | `members`, `grant`, `revoke`, `leave` | Kept. Granting and revoking ask for review in a terminal. |
| `agent runner` | `cf-harness serve --requests` | Replaced |
| `agent ls`, `show`, `status` | `cf read` on the `requests` view of the requests pattern | Missing as commands |
| `agent cancel`, `remove` | None. `patterns/system/harness-requests` exports no verb for either. | Missing |
| `cell get` | `read` | Kept. Fields come back under numeric IDs; pull request #10805 adds names. |
| `cell set`, `set-label` | Exported verbs through `call` | Dropped (LIFE-73) |
| `cell get-label` | `labels` as encoded bytes in replies | Missing as readable output |
| `cell release-by-intent` | None | Missing |
| `check FILES` offline | `check SPACE ENTRY`, which needs a server, key and space. With the server stopped it answers "Deployment unreachable" (ran). `cf test` and `deno task check-row-patterns` work offline. | Replaced; offline use is missing |
| `check --show-transformed`, `--pattern-json`, `--output`, `--datafile` | None | Missing |
| `completion` | None (ran) | Missing; pull request #10812 adds it |
| `delegation issue` | `delegation issue`, `list`, `revoke` | Kept, with revocation added |
| `delegation show FILE` | None | Missing |
| `deps update` | None (ran) | Missing |
| `exec` on a mounted callable | `call`, or a verb file in the mount | Replaced |
| `fetch` with a signed request | None (ran) | Missing |
| `fuse mount` | `deno run -A runtime/fuse/mod.ts` | Replaced |
| `fuse unmount`, `status`, `--background` | None (ran) | Missing |
| Editing or renaming mounted files | None | Dropped (module 24) |
| `id new`, `did`, `from-mnemonic`, `retire` | `keygen`, `identity`, `keygen --from-recovery-phrase`, `identity retire` | Kept |
| `id pair`, `id derive` | None | Missing |
| PEM key files | Refused; seeds only | Dropped (manual) |
| `index join` | `index enroll` | Replaced |
| `index admit`, `email-queue`, `allow-email`, `reject-email`, `move-root` | None | Missing |
| `index whoami`, `sharing` | None | Missing |
| `ingest mint`, `ls`, `rotate`, `revoke` | None (ran) | Dropped, with the question open in module 11 |
| `init`, an editor's TypeScript setup | `init DIR` now writes a deployment | Missing. The name has a new meaning. |
| `inspect`, about 25 analyses | `runtime/state-inspector`, `summary` only | Missing, except remote pull, which is dropped (LIFE-74) |
| `invocation-session`, `--invocation` | `--event-id`, `journal`, `outcome`, `replay` | Replaced |
| `pattern share`, `stable` | `index share --channel beta` or `stable` | Kept |
| `pattern publish`, `history` | `publish`, `releases`, `publications`, `retract`, `deprecate` | Replaced |
| Private versions kept outside a space, `checkpoint`, `rollback` | None | Dropped, with the question open in module 13 |
| `pattern unshare`, `unpublish`, `link`, `mine` | None | Missing |
| `piece ls`, `slugs`, `set-slug` | `instances`, `lineages`, `names`, `name`, `unname` | Kept |
| `piece new` | `save`, then `instantiate` | Replaced |
| `piece getsrc` into files | `source`, which prints JSON | Replaced; writing files is missing |
| `piece setsrc`, `setsrc --check` | `save`, `check` | Kept |
| `piece setsrc --origin` | `follow` | Replaced |
| `piece get --select`, `--filter`, `--schema` | `read` of a whole view | Missing |
| `piece set` | Exported verbs | Dropped (LIFE-73) |
| `piece apply`, `link` | `bind`, one input at a time | Replaced |
| `piece call`, `verbs`, `describe` | `call`, `describe` | Kept |
| `piece call --input-file` | None | Missing |
| `piece rm`, `restore` | `remove`, `forget`, `undo`, `recover` | Replaced |
| `piece search` | None | Missing |
| `piece survey`, `repair`, `retarget`, `rollback` in bulk | `follow`, `wake-followers`, `apply` | Partly replaced. Bulk repair is missing. |
| `piece map` | None | Missing |
| `piece render`, `view`, `--watch` | None; `follow` streams data | Dropped (READ-12) |
| `profile` commands | Profile pattern in the shell | Missing as commands |
| `sh` | `session` reads JSON lines and is meant for programs | Missing |
| `space create`, `delete`, `invite` | `create`, `delete`, `invite`, `preview`, `redeem`, `withdraw` | Kept |
| `space invite list` | `read SPACE/~space/invitations` (ran) | Replaced |
| `space invite receipts` | None found | Missing |
| `space clone`, `verify`, `reset`, `fingerprint` | Branches, and the manual steps in `space-clone-rehearsal.md` | Partly replaced |
| `space compact`, `reap` | No command | Missing as commands |
| `space recreate-root` | `set-root`, which applies once | Replaced |
| `test` | `test`, with deterministic principals and `--seed` | Kept |
| `test --pattern-coverage-dir`, `--cfc-*`, `--compile-only`, `--verbose`, storage statistics, timings, `--datafile` | None | Missing |
| `wish` | None (ran) | Missing |
| `--version`, `--log-level`, `--no-color` | None; `--version` is refused (ran) | Missing. `cf which` works through `bin/cf`. |

### New in `cf`

A server (`serve`, `init`, `dev`), branches with `merge`, `discard`, `undo` and
`recover`, signed publishing and following, a journal of calls with `outcome` and
`replay`, `resolve`, `session`, delegation revocation, `index take` with
recorded parents, and exit codes by class of failure.

## `cf-harness`

### Running and configuring

| Before | After | Status |
| --- | --- | --- |
| About 60 flags and 45 environment variables | Profiles and `configuration.json`; four environment variables | Replaced |
| A run from flags alone | `run` needs a profile (ran). A new home has 0 gateways and 0 profiles (ran), and the repository ships no sample files outside the README. | Missing: a default setup |
| `config init`, `set`, `inspect` | Edit JSON by hand, then `config check` | Missing |
| `auth status` | None (ran); `whoami`, `models` and `config check` cover parts | Missing |
| `--resume`, `--continue-run` | `run --session` | Kept |
| `--describe-capabilities` | `describe` | Kept |
| `--result-json` | `--json`, `export` | Kept |
| `--image` | Image parts in the control protocol; no `run` option | Missing in the command |
| `--stream-events` | `events.follow` in the control protocol; no `run` option | Missing in the command |
| Local jobs over HTTP in the agent runner | Sessions in the control protocol | Replaced |
| Console with task form, connector grants, index inspector, health probes and previews | Session list, timeline, approvals and prompt history | Partly replaced; the named panels are missing |
| Deno tasks from a checkout | Build with Cargo. The release and publish jobs ship only `cf`. | Missing: a distributed binary |

### Tools

| Before | After | Status |
| --- | --- | --- |
| `bash`, `read_file`, `write_file`, `edit_file`, `view_image`, `web_fetch`, `submit_result`, `report_progress`, `read_skill_resource`, `run_skill_script`, `search_patterns` | Same names | Kept |
| `delegate_task`, `finish_task`, `record_feedback` | `delegate`, `finish`, `record_pattern_feedback` | Kept |
| `run_pattern`, `revise_piece` | `fabric_save`, `fabric_instantiate` | Broken for `fabric_save`: the harness always states a read bound, and the server refuses `save` to a session that has one |
| `call_verb`, `read_value`, `describe_handle`, `assign_slug` | `fabric_call`, `fabric_read`, `fabric_describe`, `fabric_name` | Kept |
| `read_piece_source` | None for an installed instance. `read_pattern_source` reads the index only. | Missing |
| `pattern_preview` | None | Missing; module 27 lists it as undecided |
| `search_skills` | None. `list_skills` lists configured skills. | Missing |
| `acquire_skill` | Pins in the profile, read from a local mirror directory. The harness does no network fetch. | Replaced; acquisition by the model is missing |
| `research` | A child profile and `search_docs`, a literal phrase search | Partly replaced |
| Publishing to the pattern index | None | Dropped (TOOL-34) |
| Loom tools, `list_commands`, `run_command`, `weaver_action` | External tools endpoint served by CFS | Moved (TOOL-39 to TOOL-46) |
| Browser tools | Provider tools, and `runtime/agent-browsing` for shared sessions | Kept; restored in #10756 |

### Instructions, sandbox and audit

| Before | After | Status |
| --- | --- | --- |
| Task classification with `--depth`, strategy, orientation and pattern-author guidance | Instructions written in each profile | Missing as built-in behavior |
| Built-in child profiles, such as `browser`, `web_search`, `image-review` and `pattern-author` | Written by the operator | Missing |
| Network access limited to named destinations | Loopback destinations only, refused on macOS | Reduced |
| AUD-16 to AUD-18 across runs | None. The README says one export cannot establish corpus claims. | Dropped |
| AUD-24 (label snapshot kept), AUD-25 (labels across a link) | None named | Missing, or in need of a note in RUN-19 |
| Measurement, evaluation and index-seeding scripts | None | Missing |

### New in `cf-harness`

Sealed exports with an offline audit, a durable event log, delegation in place of
signing with the person's key, approvals, named terminals, and handles made by
the provider.

## Open pull requests against removed code

These change the TypeScript harness or agent runner, which no longer exists.
Each needs porting or closing: #10374, #10397, #10454 and #10624.
