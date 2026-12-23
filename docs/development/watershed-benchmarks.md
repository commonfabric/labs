# Measuring the published shell on Watershed

Start with the team's actual Topics and FabriChat links. Check both against
the live deployment before measuring anything. The
[shell runner](../../runtime/client/scripts/bench-shipped.ts) serves the
published binary on a separate loopback port on the Watershed machine.
It opens the same installed plans through the normal shell with a new
writer, Home and profile. This measures a warm server with synthetic data.
It excludes the tailnet, TLS, other members' content and device speed.

[Recorded results and limitations](../history/development/performance/2026-12-22-watershed/README.md)
include the separate diagnostic workloads. Never use a demo result as the
user-facing baseline.

## Verify the links on the workstation

Set `TOPICS_URL` and `CHAT_URL` to the full direct links from team onboarding.
Check the board against [the Topics client](../../tasks/topics/board.ts).
Set `CF_KEY_FILE` to an authorized local signer's path and `CF_DEPLOYMENT`
to the independently trusted deployment DID. Use Bash in the Labs checkout.
The following reads descriptions, source and access only.

```bash
set -euo pipefail
umask 077
: "${TOPICS_URL:?}" "${CHAT_URL:?}" "${CF_KEY_FILE:?}" "${CF_DEPLOYMENT:?}"
export CF_KEY_FILE CF_DEPLOYMENT
host=watershed.saga-castor.ts.net
export CF_SERVER="wss://$host"
capture=$(mktemp -d)
input="$capture/input"
mkdir "$input"
gh api repos/commonfabric/infra/contents/releases/watershed.json \
  --jq '.content | @base64d' > "$input/release.json"
curl -fsS "https://$host/build-manifest.json" > "$input/manifest.json"
read_cf() { bin/cf --journal-dir "$capture/journal" "$@"; }
capture_app() {
  local app=$1 link=$2 addr space plan
  addr=$(python3 - "$link" "$host" <<'PY'
from sys import argv
from urllib.parse import urlsplit, unquote
u = urlsplit(argv[1])
if (u.scheme, u.netloc, u.query, u.fragment) != ("https", argv[2], "", ""):
    raise SystemExit("Expected the direct Watershed link")
address = unquote(u.path.removeprefix("/"))
if not address.startswith("cf://" + argv[2] + "/"):
    raise SystemExit("Wrong authority")
print(address)
PY
  )
  space=${addr%/*}
  printf '%s\n' "$addr" > "$input/$app.addr"
  read_cf members "$space" |
    jq -e 'any(.edits[]; .fields["1"] == "" and .fields["2"] == 2)' >/dev/null
  read_cf describe "$addr" |
    jq -e '{address,plan_hash,lineage,everyone:"writer"}' > "$input/$app.desc"
  plan=$(jq -er .plan_hash "$input/$app.desc")
  read_cf source "$space" "$plan" > "$input/$app.source"
  jq '{entry,revision,plan_hash,modules:(.modules|keys)}' "$input/$app.source"
}
capture_app topics "$TOPICS_URL"
capture_app chat "$CHAT_URL"
```

The empty subject and role 2 mean everyone can write. Stop on any difference
in access or intended link. The runner pins SHA-256 of each decoded address
without the trailing newline. Change a pin only after verifying a replacement
team link. Check the source modules before transferring them. Transfer only
`input/` and a clean Labs checkout containing the runner to private scratch
on the host. Keep credentials, journals, application rows and snapshots off
the transfer. Repeat the capture after measuring and compare the manifest,
release and both descriptions. Discard the comparison if any changed.

## Run on the host

Use `gcloud compute ssh watershed --project=commontools-core --zone=us-west1-a
--tunnel-through-iap` and the same options for `gcloud compute scp`. Use an
unprivileged account, Deno from the repository toolchain and Google Chrome.
Create the directory before transferring the files. Hold the lock in this
shell for the entire run. Check free space and load and avoid a busy host.

```bash
set -euo pipefail
umask 077
base=/srv/cf-row/bench
exec 9>"$base/.rerun.lock"
flock -n 9
work=$(mktemp -d "$base/shell.XXXXXXXX")
echo "$work"
df -h "$work"
uptime
```

Put `input/` and `labs/` under `$work`. Copy the current executable so a
deployment cannot change it mid-run. The server binary embeds the shell,
worker and WebAssembly. Avoid asset overrides and development servers.

```bash
cd "$work/labs"
export TMPDIR="$work/tmp"
mkdir "$TMPDIR"
for name in "${!CF_@}"; do unset "$name"; done
unset MALLOC_ARENA_MAX TOPICS_CF CHAT_CF
cp /opt/cf-row/current/cf-row "$work/cf"
chmod 700 "$work/cf"
git rev-parse HEAD
git status --short
deno --version
google-chrome --version
```

Use the installer release that produces each saved plan. By default both
installers are the current binary. For Topics plan `50748fb13590…` use the
following retained release. Set `CHAT_CF` similarly if its compiler differs.
Verify each older installer against its published checksum.

```bash
if [[ $(jq -r .plan_hash "$work/input/topics.desc") == 50748fb13590* ]]; then
  export TOPICS_CF=/opt/cf-row/releases/07c3924df8f2f7d069ca5a6dc67a7f2aa7fe19b5-51ea38f8deba/cf-row
  echo "51ea38f8deba894aa6a4cfd7a8fde59adf9563ec5bf52090b1c5dcefae31609c  $TOPICS_CF" | sha256sum -c -
fi
deno run -A --frozen runtime/client/scripts/bench-shipped.ts \
  "$work/cf" "$work/input" 7 > "$work/shell.json"
jq . "$work/shell.json"
uptime
```

Every invocation creates a fresh directory and two local identities. It
installs the saved modules with their original locks, restarts on the
published release and checks the binary checksum, shell manifest identifier
and both plan hashes before timing. A mismatch invalidates the run. The
installer's revision counter in a fresh space can differ from the source
revision. The executable plan must match exactly.

The owner files 4,774 synthetic discussions. A separate writer signs in
through the key picker, creates a profile, adds one and twelve replies to
two discussions and sends 100 short messages. Setup is untimed. The two
discussions exercise alternating selection. This small reply distribution
does not represent long threads, links, mentions, multiple authors or files.

- `boardReload` and `roomReload` start at navigation in signed-in Chrome.
  One untimed navigation precedes each series. Require the sidebar and
  count, or the composer, a visible message and the newest seed row.
- `switches` starts at click. Require the requested heading to pass a
  center hit test and all expected replies to match in order.
- `sends` starts at Send. `frameMs` requires the exact new text in the
  visible preview or timeline. `pending` identifies a preview. `rowMs`
  records the matching timeline row even offscreen. `visibleAfterSettle`
  checks that row again after settlement. The run fails if any row vanishes
  at settlement or after a final reload. Limit the count to 1–29 to keep
  the first send in the 30-row window. A null time means no visible
  match through the first row observation. Keep misses in the report.
- Report medians in milliseconds, sample counts, misses, `firstSwitch`
  and `firstSend` separately. The browser samples at animation callbacks
  before paint. These times include frame scheduling and hit tests. They
  cannot establish physical display time or isolate server CPU.

Save the output with the benchmark revision, host load and tool versions.
Repeat on a fresh database. Remove only your own private scratch after
copying results. Keep real-network and cold sign-in traces separate.

## Reproduce the diagnostic suite

Reserve a quiet window or use a separate equivalent machine. The load sweep
opens up to 10,000 connections and the mail store writes gigabytes. Use a
fresh checkout at the desired revision, the same scratch and lock protocol,
and an empty results directory outside Git. Do not run these alongside the
shell timings. Check the ports are free. The demo client injects test
identities and opens `?viewer=`. Its chat scale cases change the message
window to 50 and split 10,000 messages into 9,000 archived and 1,000 live.
Lunch Poll is a synthetic fixture. Neither the demo client nor the Rust
workloads verify the deployed shell.

```bash
cd "$work/labs"
ulimit -n 131072
if compgen -G "$HOME/cf-snapshots/topics-board*.json" >/dev/null; then exit 1; fi
unset CF_TEST_BROWSER_WASM CF_FIXTURE
export CARGO_TARGET_DIR="$work/target" ROW_FIXTURE_RELEASE=1
export CF_RELEASE_DIR="$CARGO_TARGET_DIR/release"
out="$work/results"
mkdir "$out"
npm ci --prefix .github/row-binaryen
export PATH="$PWD/.github/row-binaryen/node_modules/.bin:$PATH"
cd runtime/core
cargo build --locked --release --bin cf --bin commonfabric-row-server \
  --bin commonfabric-compiler --bin load_test
cargo build --locked --release -p commonfabric-core-workloads --example mail-store
cargo build --locked --release -p commonfabric-core-floors
cargo build --locked --release -p harness-binary -p harness-kit \
  --bin cf-harness --bin harness-kit --example harness_meter
mkdir -p "$CARGO_TARGET_DIR/browser"
bash wasm/build-browser.sh "$CARGO_TARGET_DIR/browser/commonfabric_core_wasm.wasm"
cd ../..
deno task bench-row-demos --port 18080 --suite all --iterations 7 \
  --rtt-ms 0 --rebuild --history "$out/demo.jsonl"
jq -c 'select(.run=="load")' \
  docs/history/development/performance/2026-12-22-watershed/load.jsonl \
  > "$out/cases.jsonl"
test "$(wc -l < "$out/cases.jsonl")" -eq 7
cd runtime/core
python3 workloads/load.py --bin "$CF_RELEASE_DIR" --replay "$out/cases.jsonl" \
  > "$out/load.jsonl"
python3 workloads/load.py --table "$out/load.jsonl"
mail="$CF_RELEASE_DIR/examples/mail-store"
"$mail" --work "$TMPDIR/headers" --port 18940 --body-bytes 0 \
  --sizes 1000,10000,40000 --floor > "$out/mail-headers.jsonl"
"$mail" --work "$TMPDIR/bodies" --port 18941 --body-bytes 7300 \
  --sizes 1000,10000,215000 --floor > "$out/mail-bodies.jsonl"
"$CF_RELEASE_DIR/commonfabric-core-floors" > "$out/floors.jsonl"
"$CF_RELEASE_DIR/harness-kit" floors --samples 300 > "$out/harness.json"
```

For a revision predating the archive, extract the seven cases from a
checkout containing this document first. Replay uses the presence of
`directory` to select worker profiling. `load.py` clears `CF_*` variables,
so setting `CF_DIRECTORY_WORKERS` on the command line cannot reproduce a
worker override. For a separate 64-worker control run the following in
`runtime/core` with the same shell variables. Label this variant separately.

```bash
PYTHONPATH=workloads CF_DIRECTORY_WORKERS=64 python3 - "$out/cases.jsonl" \
  > "$out/load-w64.jsonl" <<'PY'
import json, os, subprocess, sys, tempfile
from pathlib import Path
import load
binaries = Path(os.environ["CF_RELEASE_DIR"])
for line in Path(sys.argv[1]).read_text().splitlines():
    case = json.loads(line)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "data"
        subprocess.run([binaries / "load_test", "seed", root, case["pattern"],
                        str(case["users"]), str(case["spaces"])], check=True)
        print(json.dumps(load.measure(binaries, root, str(case["events"]),
                                      str(case["seconds"]), str(case["burst"]),
                                      "directory" in case)), flush=True)
PY
```
