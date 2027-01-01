# Deploying a release

Server deployments run through the bastion using binaries that CI has built
and published. Rapids releases coordinate Labs, Loom, Weaver, gVisor, and infra
at verified green revisions, and take Labs at the commit Loom's `main` pins
rather than at Labs' own `main`, so a Labs change reaches Rapids only once a
Loom pull request moves that pin. Estuary deploys the Labs revision named when
its deployment is dispatched. Loom dispatches it with the pin each time the pin
changes, and a person can dispatch any Labs commit on `main` by hand, which
reaches Estuary without moving the pin.

The Rust binary serves its embedded browser assets on the session
origin. For a local build, see [the server guide](../../runtime/core/server/README.md).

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
production job first checks that the selected commit's artifacts are published,
and fails with a message naming the one that is absent.

## Fetch a compiled row CLI by commit

`compiled-row-publish.yml` publishes `cf` for Linux x86-64 and
`cf-macos-arm64` for Apple silicon from `main`. After a successful
publication, `notify-watershed.yml` asks infra to roll Watershed. Infra
verifies the Linux binary's provenance, records the selected build in
`releases/watershed.json` on its own `main` and installs that release.
Neither build changes the Estuary deployment or replica service.

One publication runs at a time and finishes even when newer commits land. The
newest waiting commit is published next, so commits in between may have no
publication of their own. A job or step that reaches its time limit ends the
publication, and Watershed does not get that build. A run also reports whether
the build can
[go on with a deployment of the last published one](open-previous-deployment.md).
A failure of that check does not stop the publication.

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
checks the downloaded binary against the version the consumer selected. The file
`commonfabric_core_wasm.wasm.names` names the functions of the browser module,
for [the stack of a stopped module](../../runtime/core/README.md#core-17-browser-startup-budget).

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
comes from the host: infra records the worker layout Estuary last completed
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

Before dispatching to CFS, Labs checks the dependency workflow's state. If
CFS has manually disabled the workflow, Labs reports the pause and skips only
that dispatch. The next green push after CFS resumes receives the usual
notification. An unexpected state, a failed lookup or a failed dispatch fails
the notification job. The infra coordinator runs independently.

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

The `build-cf` job in `.github/workflows/deno.yml` builds
the release binary. Once every lane of the full run has passed, the `attest-binaries`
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
them.

The login that publishes can add objects to `workspace-artifacts/` and cannot
replace or delete one. The infra repository's `tofu/labs-github-actions` defines
it, and only a push to `main` in `deno.yml` can use it. The tarball is copied
first. When a build stopped before it copied the checksum, the next build of
that commit computes the checksum from the published tarball. To have a commit
published again, remove both objects from the bucket by hand. The publish step
fails when it finds a checksum without its tarball.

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

## Estuary's replica service

Loom's replica service runs on Estuary beside the server and holds owners'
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

The [publication workflow](../../.github/workflows/compiled-row-publish.yml)
builds the browser assets and compiles `commonfabric-core-cf` with
`embed-assets`. Verify the downloaded commit and binary digest before
starting the server. A local checkout can serve assets from a directory
with `cf serve DIR --assets runtime/core/target/row-assets`.
