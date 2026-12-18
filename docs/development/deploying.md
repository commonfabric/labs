# Deploying a release

Server deployments run through the bastion using binaries that CI has built
and published. Rapids releases coordinate Labs, Loom, Weaver, gVisor, and infra
at verified green revisions, and take Labs at the commit Loom's `main` pins
rather than at Labs' own `main`, so a Labs change reaches Rapids only once a
Loom pull request moves that pin. Estuary deploys the Labs revision named when
its deployment is dispatched. Loom dispatches it with the pin each time the pin
changes, and a person can dispatch any Labs commit on `main` by hand, which
reaches Estuary without moving the pin.

Two browser shells reach users, and they are configured in different places.
The toolshed binary carries one and serves it from its own origin, so it is
configured when that binary is built; "The shell inside the binary" below
covers it. The other is a static site published to its own bucket, and "The
staging shell" covers that one.

The server deployment entrypoints are:

| Job | Workflow | Bastion command | Trigger |
| --- | --- | --- | --- |
| `deploy` | `.github/workflows/rapids-release.yml` | `/opt/cf/deploy-rapids.sh "$INFRA_SHA"` | infra dispatch on Labs `main`, naming the candidate's infra commit |
| `deploy-estuary` | `.github/workflows/deploy-production.yml` | `/opt/cf/deploy.sh <environment> <Labs SHA>` | dispatch on `main` naming a full SHA, by Loom when its Labs pin changes or by hand |
| `deploy` | `.github/workflows/estuary-replica-service.yml` | `/opt/cf/deploy-replica-service.sh "$INFRA_SHA"` | dispatch on `main` by hand, naming the infra commit whose selection to install |

The production job reads the environment name from a repository variable rather
than naming it, because the variable is defined on the GitHub environment the
job declares.

The Rapids job declares GitHub's `toolshed` environment, which holds
`BASTION_HOST` and `BASTION_SSH_PRIVATE_KEY`. It connects as `bastion`. The
production job downloads the selected commit's artifacts itself and fails with
a message naming that commit if they are absent.

## Fetch a compiled row CLI by commit

`compiled-row-publish.yml` publishes `cf` for Linux x86-64 and
`cf-macos-arm64` for Apple silicon from `compiled-row/v2` and `main`. The Linux
binary has a provenance attestation. Only successful runs on
`compiled-row/v2` notify Watershed. Neither build changes the Estuary deployment
or replica service.

Pin the full commit in `SHA` and the selected artifact's `binary_sha256` from
the run summary in `BINARY_SHA256`. Set `RUN_ID` to the pinned run ID or let
the command select the latest successful run for that commit. Use
`ARTIFACT=cf` on Linux.

```sh
set -eu
ARTIFACT=cf-macos-arm64
repo=commonfabric/labs
RUN_ID=${RUN_ID:-$(gh run list -R "$repo" --workflow compiled-row-publish.yml \
  --commit "$SHA" --status success --limit 1 --json databaseId --jq '.[0].databaseId // empty')}
dest=$(mktemp -d)
gh run download "${RUN_ID:?No matching publication}" -R "$repo" -n "$ARTIFACT" -D "$dest"
cd "$dest"
test "$(cat SOURCE_COMMIT)" = "$SHA"
printf '%s  cf\n' "$BINARY_SHA256" | shasum -a 256 -c -
chmod +x cf
```

The archive also includes `SHA256SUMS`. The independently pinned digest above
checks the downloaded binary against the version the consumer selected.

## Reaching the bastion

Each deploy job reaches the bastion with the runner's own OpenSSH client. Its
step "Pin the bastion's host keys", the same in every such job, writes the
client a configuration of its own in the job's temporary directory: the
address from `BASTION_HOST`, the private key from `BASTION_SSH_PRIVATE_KEY`,
and a known-hosts file listing exactly the host keys in the repository
variable `BASTION_HOST_KEYS`, with `StrictHostKeyChecking yes`. The client
refuses a server that presents any other host key, and gives up on a connection
whose server stops answering its keepalive messages. A remote command has no
time limit of its own: the Rapids and replica service jobs end at their job
limits, and the production job, which sets none, at GitHub's. Every later call names
that configuration (`ssh -F "$RUNNER_TEMP/bastion/config" bastion …`).

`BASTION_HOST_KEYS` holds one host public key per line, such as
`ssh-ed25519 AAAAC3…`: the first two fields of the bastion's
`/etc/ssh/ssh_host_<type>_key.pub`, read from the host or from infra and not
from a scan of its address. The client accepts the bastion presenting any key
listed, so a connection is only as hard to impersonate as the weakest key in
the list. The variable therefore lists the bastion's strongest host key alone,
today its Ed25519 key, and not the ECDSA P-256 or RSA keys it also holds. It is
a variable rather than a secret because host keys are public, and a variable's
value can be read back where a secret's cannot. To replace the pinned key,
install the new key on the bastion, list both keys in the variable, and only
then remove the old key from the variable and from the bastion.

The configuration offers only the hybrid post-quantum key exchange methods the
runner's OpenSSH implements, `mlkem768x25519-sha256` first and then
`sntrup761x25519-sha512` (named `sntrup761x25519-sha512@openssh.com` before
OpenSSH 9.9), so a server that offers none of them is refused
rather than reached over classical key exchange. The step connects once, before
any deploy, and prints the key exchange and the host key the bastion
negotiated. Ubuntu 24.04's OpenSSH 9.6, on the runner and on the bastion,
negotiates `sntrup761x25519-sha512@openssh.com`; `mlkem768x25519-sha256`
needs OpenSSH 9.9 or later on both ends.

A step sends the values a wrapper reads from its environment as `declare -x`
lines on the remote shell's standard input, so the bastion's process list does not
show the token. A step whose output a later step reads saves the bastion's
standard output as its `stdout` output; standard error goes to the job log
alone.

## Estuary deployment and verification

**Manual Production Deployment** (`deploy-production.yml`) runs from `main`.
Loom's `deploy-labs-from-vendor-bump.yml` dispatches it with Loom's Labs pin
whenever a push to Loom's `main` changes `vendor/config/`. It can also be
dispatched by hand with any Labs commit on `main`, which Loom's pin does not
constrain. It takes these inputs:

- `ref`: the full lowercase Labs commit SHA to deploy or verify. The SHA must
  be an ancestor of `main`, verified through GitHub before the protected job
  can start.
- `verify_only`: `false` (default) deploys through the existing bastion wrapper;
  `true` checks the running backend without deploying or downloading artifacts.

The protected job declares the `estuary` environment, so one of its required
reviewers approves each run before it starts. Concurrent Estuary runs serialize
without cancelling an in-progress run.

After deployment, or immediately in verification-only mode, the workflow uses
the existing bastion connection to read `/api/meta` from every Estuary worker
and from `https://estuary.saga-castor.ts.net/api/meta`. From the bastion it
signs in to Estuary as `deploy` with whichever of OpenSSH's default key files
the `bastion` account holds, such as `~/.ssh/id_ecdsa` and `~/.ssh/id_ed25519`,
which OpenSSH tries in that order. Infra can therefore replace the bastion's
key without a change here, as long as the new key has a default name or an
`IdentityFile` line in that account's SSH configuration. Which workers those are
comes from the host: infra records the Toolshed layout Estuary last completed
in `/opt/cf/releases/toolshed-capacity.json`, as an object of `api` and
`storage` instance counts, and the workers listen on consecutive ports from
8001. Only the two layouts infra supports are accepted: 5 API and 16 storage
instances (ports 8001–8021), which a host without the file runs, and 4 API and
12 storage instances (ports 8001–8016), which server-side execution selects.
Any other recorded layout fails the verification. Every response must be HTTP
200 at the requested URL and report the selected SHA. The verification makes
one request per endpoint and fails on an unavailable or mismatched endpoint.

Successful verification uploads `receipt.json` in the GitHub artifact
`estuary-deployment-<run_id>-<run_attempt>`. It records `repository`,
`workflow_sha`, `run_id`, `run_attempt`, `verify_only`, `labs_sha`,
`verified_at`, `capacity`, `expected_workers`, `workers`, and `https`.
`capacity` is the layout the host recorded, with `api` and `storage`. Each
worker has `host`, `port`, and `git_sha`; `https` has `url` and `git_sha`.
The receipt is uploaded only after its layout has been checked against the
supported ones and the complete worker set for that layout and the HTTPS
result have been validated.

## Coordinated Rapids releases

Labs CI publishes binaries and attestations on green pushes to `main`.
`.github/workflows/notify-rapids.yml` then dispatches two workflows with the
paired `producer=commonfabric/labs` and `run_id` hints:

- `commonfabric/infra`: `rapids.yml`, which reconciles the release candidate.
- `commonfabric/cfs`: `rapids-dependencies.yml`, which integrates verified
  producer dependencies and resolves their revisions independently.

Each notification uses a separate repository-scoped Actions-write token from
`RAPIDS_APP_ID` and `RAPIDS_APP_PRIVATE_KEY`. Notifications follow successful
main-push CI runs in this repository. They execute no checked-out code.

The infra coordinator selects Loom's latest green `main` revision and takes
Labs and gVisor from what that revision pins: Labs from the `labs` ref in
Loom's `vendor/config/vendors.json`, never from Labs `main` directly. It refuses
a candidate whose Labs commit differs from that pin. A Labs commit therefore
reaches Rapids once a Loom pull request moves the pin, which Loom's
`docs/development/reference/policies/vendoring.md` describes, and Loom's
`main` is green with it; the commit needs its own successful main-push
`deno.yml` build first. Weaver comes from its latest valid main-push
publication. The coordinator verifies every selected artifact, lands
`releases/rapids-candidate.json` on infra `main`, and keeps that candidate
frozen through deployment and publication. See
[infra's Rapids release documentation](https://github.com/commonfabric/infra/blob/main/releases/rapids.md)
for selection and reconciliation rules.

The coordinator dispatches `rapids-release.yml` on Labs `main` with the single
required string input `infra_sha`. The run is named `Deploy Rapids <infra_sha>`.
The `rapids-release-deploy` concurrency group serializes runs without canceling
an in-progress deployment. The job has a 60-minute total limit covering setup,
validation, deployment, and receipt upload. The receiver performs these steps
in order:

1. Require a 40-character lowercase hexadecimal SHA and ask GitHub whether it
   is an ancestor of infra `main`, before checking out or executing infra code.
2. Check out `commonfabric/infra` at that exact SHA, with full history and no
   persisted credentials. Install `jsonschema[format]==4.23.0` for validation.
   Exchange the job's GitHub OIDC identity for a short-lived, read-only Google
   access token using `RAPIDS_ARTIFACT_WORKLOAD_IDENTITY_PROVIDER` and
   `RAPIDS_ARTIFACT_SERVICE_ACCOUNT`. Infra manages those repository variables
   and the main-workflow trust in `tofu/weaver-dev-builds`.
3. Run `releases/rapids_deploy.py <infra_sha> --validate-only`. The infra
   validator requires a clean exact checkout, main ancestry, a candidate equal
   to the current main candidate, green infra checks, green producer pins, and
   the exact Labs archive and attestation. The candidate file supplies artifact
   selections. `RAPIDS_ARTIFACT_ACCESS_TOKEN` lets this step read the selected
   Weaver completion manifest through the authenticated GCS API. The validator
   verifies its pinned checksum against the downloaded bytes. The token is
   scoped to manifest reads and is passed only to this validation step.
4. Call `/opt/cf/deploy-rapids.sh "$INFRA_SHA"` on the bastion. The wrapper
   locks deployments, verifies the infra checkout and producer main ancestry,
   and invokes infra's `rapids_release.yml` playbook. Deployment is forward-only;
   completion requires all 21 workers to report the expected SHAs.
5. Pass the captured `RAPIDS_RECEIPT:<base64-json>` output to
   `releases/rapids_deploy.py <infra_sha> --save-receipt <path>`. The validator
   binds the receipt to the candidate, the Labs workflow SHA, run and attempt,
   and the expected worker set and SHAs. The captured stream is the bastion's
   standard output, and the parser requires exactly one receipt marker line.
6. Upload only the verified receipt as
   `rapids-deployment-<run_id>-<run_attempt>`, retained for 90 days. A failed
   validation or deployment stops this sequence before proof is uploaded.

The evidence token is read-only for contents and Actions in `infra`, `cfs`,
`labs`, `weaver`, and `gvisor`. The bastion receives that token,
`INFRA_SHA`, and the Labs orchestrator's `GITHUB_SHA`, `GITHUB_REPOSITORY`,
`GITHUB_RUN_ID`, and `GITHUB_RUN_ATTEMPT`.

Every completed `Deploy Rapids release` run on main, including failures and
cancellations, notifies infra with empty dispatch inputs. The coordinator
checks the trusted main workflow, run and attempt, GitHub artifact digest,
candidate hash, and every worker before proposing an update to the active
`releases/rapids.json`. That active file advances only after all-worker success.

## One commit, one set of artifacts

The `build-toolshed` and `build-cf` jobs in `.github/workflows/deno.yml` build
the binaries. Once every lane of the full run has passed, the `attest-binaries`
job signs them, packs them into `labs-<commit>.tar.gz`, writes that
tarball's SHA-256 into `labs-<commit>.hash.txt`, and copies both objects into
the `commontools-build-artifacts` bucket. A host downloads the pair, checks the
tarball against the checksum, and unpacks it. The Rapids candidate additionally
binds the exact archive and producer evidence verified by the coordinator.

Building one commit twice does not produce the same tarball. The binaries are
compiled again, and `tar` records the modification time of every file it packs.
The two objects therefore have to be published together, and what they were
published as has to stay put. A host holding one build's tarball beside another
build's checksum fails `sha256sum -c`, and its deploy stops there.

Two things keep a commit to one pair. The workflow's concurrency group keys a
push by the commit that was pushed, so a second run of a commit waits for the
first to finish instead of building alongside it. Main does receive the same
head commit twice from time to time, which is what starts two runs of one
commit. The second guard is in the publish step: a commit that already has both
objects in the bucket keeps them, so a later build of that commit leaves alone
what an earlier build published and a host may already be holding. That covers
the ways a second build starts without a second run, a re-run of the job among
them. Removing either object from the bucket by hand lets the next build of
that commit publish both of them again.

## Production artifact caching

The production deploy playbook downloads the tarball and the checksum only when
the release directory for the commit is missing a binary, and Ansible's `get_url`
leaves a destination file that is already there as it is. So a release
directory that failed verification stays as it is across later deploys of that
commit. The download tasks report no change, the same mismatched pair is
checked again, and the deploy fails the same way. A re-run cannot recover on
its own; someone has to remove the directory on the host.

That playbook is `ansible/playbooks/toolshed_binary_deploy.yml` in the
[infra repository](https://github.com/commonfabric/infra), behind the
`/opt/cf/deploy.sh` wrapper described above. Making the download replace what
it finds, rather than skip it, is a change in that repository.

## The toolshed's heap limit

The deployed Deno toolshed runs with `--max-old-space-size=16384`.
Under V8's default of about 4 GB, the
main thread, which holds the memory server, outgrew its limit on Estuary and
took its process down every 20 minutes or so (2026-11-16). V8 takes the flag
over the limit each serving worker is started with, so a worker's heap could
grow to 16 GiB without reaching `SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB`. The
pool logs `heap-limit-overridden` when a worker's limit is well past the one it
was given, and then holds the worker to its limit itself: it ends a worker
whose heartbeats report a heap of the limit or more twice in a row. The
compiled binary reads no V8 flags when it starts (it ignores `DENO_V8_FLAGS`,
`NODE_OPTIONS` and `--v8-flags`), so the only V8 flags a deployment runs with
are the ones built in. To let `perf` name the JavaScript a thread runs,
including a stalled serving worker, build the Deno toolshed with
`--v8-flags=` that also includes `--perf-basic-prof-only-functions`,
`--interpreted-frames-native-stack`, `--no-logfile-per-isolate` and
`--logfile=+`. The first makes V8 write each compiled function's name to
`/tmp/perf-<pid>.map`, which grows for as long as the process runs and is left
behind when it ends; with it, `sudo perf record -t <thread> -g` and
`perf report` on the host name the functions a thread runs. The second gives functions still in V8's interpreter a
native frame of their own, so `perf` names them too. The first also turns on
V8's event log, which would otherwise grow an `isolate-<address>-<pid>-v8.log`
file in the working directory for each isolate; the last two give each
isolate's log an unnamed temporary file instead, which the system frees when
the isolate ends.
A toolshed runs a serving worker per served space, up to
`SERVER_EXECUTION_MAX_WORKERS` of them (default 4; more only while spaces
separated at a heap limit each hold a worker of their own, until one of those
closes) and
`SERVER_EXECUTION_SPARE_WORKERS` more kept started (default 1), and each holds
about 110 MB before it serves anything
([`serving-loop.md`](../history/specs/server-side-execution/v2/serving-loop.md) §1,
"Workers"). `SERVER_EXECUTION_WORKER_HEAP_BUDGET_MB` bounds what the workers'
heaps come to together by closing the workers kept only for a parked space's
runtime; it closes no worker that serves a space, so it does not bound a space
that grows. `SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB` (default 2048, at least
256) does: each serving worker runs as a `node:worker_threads` thread whose
old generation that limit bounds, and the pool ends a worker whose heap
reaches it, alone. V8 collects a worker's garbage as its heap nears the limit,
as it does any isolate's, so a worker reaches it only when what it still holds
does. The limit bounds each worker, not their sum, so a host that
runs many toolsheds sizes it, with `SERVER_EXECUTION_MAX_WORKERS`, against its
memory. It is not exact. A worker that reaches it while evaluating its modules
or in a timer reports an out-of-memory error and is ended at once. One that
reaches it in a message handler or a promise continuation reports nothing:
Deno ends what was running and raises the limit, and the pool ends the worker
at its next heartbeat, up to ten seconds later, during which the worker can
go on allocating. V8 bounds no memory outside the heap, array buffers among
it, so the pool also ends a worker whose heartbeat reports as many megabytes
of external memory as the limit, which the same ten seconds can exceed.
`SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB=0` sets no limit and starts the
workers as Deno `Worker`s, as before the limit existed.

The serving workers compile in compile workers the toolshed holds,
`SERVER_EXECUTION_COMPILE_WORKERS` of them (default 1), each holding the
TypeScript compiler's heap once it has compiled, and every toolshed on the
host reads and puts compiled modules in one directory,
`SERVER_EXECUTION_COMPILE_CACHE_DIR` (default `compiled-modules` under
`CACHE_DIR`), so a program compiles once on the host for each release the
host runs: the cache is keyed by the runtime version, and a new release
compiles each program again, once. Toolsheds share the directory only where
they are given the same one, so the toolsheds of a host take the same
`CACHE_DIR`, an absolute path, since the default `./cache` is each one's
working directory. That directory holds code the serving runtimes run, so it
belongs to the user the toolsheds run as and to no one else. A compiled
module that cannot be written there is logged
(`shared-compile-cache-write-failed`) and compiled again by the next runtime
that needs it; it fails no compile.

A space whose worker was ended at its heap limit is not served again by itself,
since its program would grow the next worker's heap the same way. If it was
the only space on the worker it stays unserved until a commit that would
start a tenure is admitted for it or a pattern-lifecycle verb names it, which
is when its program or its input may have changed. The toolshed logs
`worker-failed` with the spaces the worker held, and `/api/health/stats`
counts such workers in
`servingLoop.workers.heapLimited` and the spaces left unserved in
`servingLoop.workers.heapStopped`. Meanwhile a read of such a space, such as
`cf cell get`, returns what the store holds and warns on stderr that the space
is not being served and the value may be stale, instead of waiting for a
serving loop that will not start.
Spaces that shared the worker are each moved to a worker of their own, beyond
`SERVER_EXECUTION_MAX_WORKERS` if need be, so that the one that grows ends a
worker nothing else is on ([`serving-loop.md`](../history/specs/server-side-execution/v2/serving-loop.md)
§1, "Workers").

The main thread and the compile workers are Deno isolates under the 16 GiB
limit, and one of those that reaches it takes its process down. Events still
queued survive that, and the restarted process handles them.

## A deploy states when it happened

A toolshed orders the releases of the system patterns it serves by
`TOOLSHED_RELEASED_AT` ([configuration](CONFIGURATION.md#build-info)). Its
patterns route sends that time beside every identity it advertises, and a piece
that adopted one release is not moved to an earlier one. The value describes
the deploy rather than the commit, so it is the time a deploy happens, and every
deploy sets it again — a deploy of a commit already deployed included, since
rolling a bad release back that way makes it the latest release there is.

Every instance a deploy restarts has to read the same value, and to read it
alongside the binary it starts. A host restarts its instances one after another,
so for a while some serve the release being replaced and some the one replacing
it; the time is what tells a piece which of the two to keep. A value kept with
the release the instances run from gives that pairing by construction. A
toolshed whose environment does not set the time advertises identities alone.
A piece it serves then follows whichever identity it was offered last, unless
the source the piece runs carries a time from another release, adopted or
confirmed: an offer with no time is earlier than that one, and the piece keeps
its source unless it has nothing it can start. Without times, a host partway through a deploy and a deliberate
rollback offer a piece the same earlier identity, so a piece cannot be kept
from moving back and forth between the two releases until every instance runs
one of them.

The time has to be the deploy's own. A time from the future would stamp every
release a piece adopts from that deploy, and every correct release after it
would read as earlier, so pieces would stay where they are until a deploy stated
a later time still. A toolshed therefore refuses to start with a time more than
five minutes ahead of its own clock, which allows for skew between the host that
deploys and the hosts that run.

## Estuary's replica service

Loom's replica service runs on Estuary beside the toolshed and holds owners'
copies of connector stores for hosted patterns. It is not a Labs artifact: Loom
builds it, and the infra repository selects which build runs
(`ansible/vars/replica-service-release.yml` there) and installs it with its
own play. `estuary-replica-service.yml` exists so that installing a landed
selection doesn't wait for one person at their own machine: the bastion can
run that play, and this workflow asks it to.

Dispatch it on `main` with the full infra commit:

```sh
gh workflow run estuary-replica-service.yml --ref main -f infra_sha=<infra SHA>
```

The job asks for no approval yet. It declares the `toolshed` environment,
which holds the bastion credentials and has no reviewers, as the Rapids
release does. While the service is being brought up no hosted pattern reads
from it yet, and an install applies only what infra's `main` selects now. Once
the service is in use, the job should declare `estuary` instead, which holds
the same credentials behind the reviewers a production deployment needs.

Before it connects, it checks the SHA's form, asks GitHub whether the commit is
on infra's `main`, and requires the commit's
`ansible/vars/replica-service-release.yml` to be the file `main` has now. With
no reviewer, that last check is what keeps a dispatch from choosing an older
build by naming an older commit: going back means landing the older selection
on infra's `main`. It checks out and runs nothing on the runner. On the bastion,
`/opt/cf/deploy-replica-service.sh` checks the commit against infra's `main`
again, runs infra's play from a clean worktree of that commit, and the play
verifies the build's checksum and provenance before it touches Estuary. The
bastion receives a short-lived token that reads `infra` and `cfs` contents,
because the play asks whether the pinned Loom commit is on Loom's `main`.

It has a concurrency group of its own, so an install runs independently of
production deployments. In the production deployment's group it would not: a
production run that is waiting for approval holds that group, and an install
would queue behind it until someone approved or cancelled the run.

## The wrappers are owned by infra

The [infra repository](https://github.com/commonfabric/infra) generates
`/opt/cf/deploy.sh`, `/opt/cf/deploy-rapids.sh` and
`/opt/cf/deploy-replica-service.sh` in `ansible/playbooks/bastion.yml` and
installs them on the bastion. Their
implementations and deployment validation tests belong there; Labs checks its
call sites against their interfaces.

The production wrapper takes exactly two arguments: an
environment name it recognizes, and a 40-character commit SHA. Given anything
else — an extra argument, an unknown environment, a revision that is not a
full SHA — it prints its usage and exits with status 1, and the deploy job
fails without deploying anything.

The Rapids wrapper takes one full infra SHA. Its GitHub environment variables
identify the Labs orchestrator run, while its candidate identifies the producer
commits to deploy. [`tasks/rapids-workflows.test.ts`](../../tasks/rapids-workflows.test.ts)
checks this interface, the trust gates and receipt upload ordering. The
production interface is checked in
[`tasks/ci-workflow.test.ts`](../../tasks/ci-workflow.test.ts).

Changes to these interfaces land in order: land the infra implementation,
apply the bastion playbook so the host has that implementation, then merge the
Labs call sites. Installing the Rapids wrapper uses the `rapids-deploy-script`
tag, and the replica service's uses `replica-deploy-script`; like the Rapids
wrapper, that one takes one full infra SHA, and
[`tasks/rapids-workflows.test.ts`](../../tasks/rapids-workflows.test.ts) checks
its call site. The deployment transition also blocks the independent `deploy.sh rapids`
entrypoint so queued CI runs cannot race the coordinated release.

## The shell inside the binary

`toolshed` serves a browser shell from the `shell-frontend` directory beside
it, so <https://estuary.saga-castor.ts.net/> and
<https://rapids.saga-castor.ts.net/> each serve the shell that the binary they
run was built with. `tasks/build-binaries.ts` builds `runtime/shell` as part
of the toolshed build and moves the output there. Configuring this shell is
therefore something the `build-toolshed` job does, and a deploy carries
whatever that build baked in. It needs no API host: it is served from the same
origin as the API it calls, which is what the shell falls back to.

## The staging shell

The `deploy-shell-staging` job in `.github/workflows/deno.yml` publishes the
shell on every push to `main`. It does not touch the bastion: it builds
`runtime/shell` and copies the result into the `staging-commontools-dev`
bucket, which is served at <https://staging.commontools.dev/>. Each build also
lands under `builds/<commit>/` so a page that is already open keeps the exact
module graph it started with.

The shell has to be told which API host to talk to, because it is served from a
different origin than the API it calls. The `STAGING_SHELL_API_URL` variable
carries that host, and the build substitutes it into the bundle. It is a
variable rather than a secret: the value ends up in a bundle that anyone can
read, so hiding it from review buys nothing and costs the ability to see what
staging points at. The host it names is the server the coordinated Rapids
release keeps current. This static shell follows Labs main separately; the
same-origin shell inside the Rapids toolshed binary follows the candidate.

Publishing is not the same as working, and this job cannot tell the difference
by uploading alone — it makes no request to the API it just configured. So it
checks three things instead. An unset variable fails the job before the build,
because a shell built with no API host falls back to its own origin, and that
origin serves static assets and no API. The built bundle must then contain the
host that was passed in. Finally the scripts are read back out of the bucket
and checked again, so a green job means the objects being served name the host
they should. That last read goes to the bucket rather than to the site's
address, because the CDN may still be serving the previous build.
