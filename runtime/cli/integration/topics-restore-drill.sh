#!/usr/bin/env bash
# The Topics content-safety drill: deploy a board, seed it, snapshot the
# store, export, clobber a topic the worst way a bad migration would, restore
# it, prove the restore byte-exact, and recreate the export on a fresh board
# the way a board migrates to a new board pattern — the loop
# docs/history/plans/topics-migration-rehearsal.md's "restore drill" section makes
# part of every clean rehearsal pass, runnable as one command.
#
# Unlike verbs-over-the-cli.sh, this deliberately exercises the REAL topics
# pattern (patterns/apps/topics/main.tsx): its subject is content safety
# for that pattern, so a topics change that breaks export or restore SHOULD
# break this script.
#
# Requirements beyond the usual: sqlite3 on PATH (for the VACUUM INTO
# snapshot — preinstalled on the CI runners and on macOS, so it is checked
# rather than installed), and a server whose store this process can read,
# because a snapshot is taken from the store file, not over the API. Which
# file that is, `cf inspect` answers; the snapshot step below says how.
#
# An identity is minted when CF_IDENTITY names none, the way
# verbs-over-the-cli.sh does: CI sets no key, and every cf command here needs
# one.
#
#   API_URL=http://localhost:8000 \
#     runtime/cli/integration/topics-restore-drill.sh
#
# CI runs it through integration.sh's `topics-drill` section, which the test
# topology's `cli-core` suite makes a unit of. The `piece-call` section runs it
# too, among the other steps a person running that group by hand gets.
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
API_URL="${API_URL:-http://localhost:8000}"

source "$SCRIPT_DIR/cf-launcher.sh"

PASS=0
FAIL=0
step() { printf '\n== %s\n' "$1"; }
ok() {
  PASS=$((PASS + 1))
  printf 'PASS: %s\n' "$1"
}
bad() {
  FAIL=$((FAIL + 1))
  printf 'FAIL: %s\n' "$1"
}

command -v sqlite3 > /dev/null || {
  echo "sqlite3 is required for the snapshot step" >&2
  exit 1
}
command -v jq > /dev/null || {
  echo "jq is required" >&2
  exit 1
}
# CF_DRILL_STORE_DIR named the store before `cf inspect` found it, and MEMORY_DIR
# is the name it answers to now. A caller who still sets the old one means to
# point the drill at a particular store, so say that it is not read rather than
# ignore it and hand back a result about whichever store was found instead.
[ -z "${CF_DRILL_STORE_DIR:-}" ] || {
  echo "CF_DRILL_STORE_DIR is no longer read; set MEMORY_DIR to the store" \
    "directory of the toolshed serving $API_URL" >&2
  exit 1
}

WORK="$(mktemp -d)"

# Every cf command below reads CF_IDENTITY from the environment, and CI sets
# none. Mint one for this run rather than failing on the first deploy with
# nothing to say about why.
if [ -z "${CF_IDENTITY:-}" ]; then
  CF_IDENTITY="$WORK/identity.key"
  "${CF[@]}" id new > "$CF_IDENTITY" 2> /dev/null || {
    echo "could not mint an identity for the drill" >&2
    exit 1
  }
fi
export CF_IDENTITY

# Opening a space never creates it, so the drill makes a fresh one; `cf space
# create` prints the new space's DID.
SPACE=$("${CF[@]}" space create --quiet --api-url "$API_URL")
case "$SPACE" in
  did:key:*) ;;
  *) echo "cf space create printed no DID: $SPACE" >&2; exit 1 ;;
esac

step "deploy the topics board into a fresh space ($SPACE)"
# `--root` is the repository root because the board imports the member-naming
# library from a sibling directory (`../collection-naming/`). Without it the
# program root is the entry's own directory, every such import is refused as
# escaping it, and no fid is printed. Any deploy of this board needs the same
# flag, which is why the failure is captured and shown rather than discarded:
# a deploy that refuses and a deploy that prints nothing look identical once
# stderr is dropped, and only one of them is this script's fault.
#
# The two streams stay apart, and the match is a WHOLE LINE. Under `-q` today
# stdout carries the new piece's id and nothing else, while every diagnostic,
# hint and log line goes to stderr. Merging them and taking the first `fid1:`
# token anywhere would accept a token out of a message — a source reference in
# a warning, an id inside a suggested command — and the drill would then run
# against a board that does not exist, failing several steps later with a
# message about something else.
#
# What the anchor buys is narrower than "stdout holds only the id", and the
# difference matters to whoever next asks whether this still holds. `grep -x`
# accepts a LINE that is a fid and nothing more, so a fid embedded in a longer
# line cannot match however the streams are arranged. It does NOT require
# stdout to hold that line alone: a future `cf` printing something beside the
# id would keep working, and silently. What breaks this is stdout ceasing to
# carry a bare fid line at all, and that failure is loud — nothing matches,
# `BOARD` is empty, and the step stops here naming what it did not find.
"${CF[@]}" piece new -q "$REPO_ROOT/patterns/apps/topics/main.tsx" \
  --root "$REPO_ROOT" --space "$SPACE" --api-url "$API_URL" \
  > "$WORK/deploy.out" 2> "$WORK/deploy.err"
BOARD="$(grep -xE 'fid1:[A-Za-z0-9_-]+' "$WORK/deploy.out" | head -1)"
[ -n "$BOARD" ] && ok "board deployed: $BOARD" || {
  bad "board deploy produced no bare fid line on stdout"
  echo "--- deploy stdout ---" >&2
  cat "$WORK/deploy.out" >&2
  echo "--- deploy stderr ---" >&2
  cat "$WORK/deploy.err" >&2
  exit 1
}

step "seed: one topic with markdown body, two comments, one link"
BODY='# Drill\n\n    indented code block\n    second line\n\ntrailing prose'
"${CF[@]}" piece call -q --piece "$BOARD" --space "$SPACE" --api-url "$API_URL" \
  addTopic "{\"title\":\"Drill: alpha\",\"body\":\"$BODY\",\"agentName\":\"drill\"}" \
  > "$WORK/create.json" 2> /dev/null
TOPIC_ALIAS="$(jq -r '.result.topic["$link"] // empty' "$WORK/create.json")"
# The create may or may not render an address depending on selection; the
# canonical fid comes from the export below either way. Seed through the
# address the create returned when present, else through the one the board
# publishes: its `index` output, whose rows each carry their topic as a
# reference under `topic`. A row is a copy the board's collection holds and
# not the topic, so the address wanted is the one of the row's `topic`.
# `index` is a query's result, so the read steps the board first rather than
# taking whatever output was last stored, which can predate the create.
if [ -z "$TOPIC_ALIAS" ]; then
  TOPIC_ALIAS="$(
    "${CF[@]}" cell get -q --piece "$BOARD" --space "$SPACE" --api-url "$API_URL" \
      index --step --select 'topic@' 2> /dev/null |
      jq -r '.[0].topic["$link"] // empty'
  )"
fi
[ -n "$TOPIC_ALIAS" ] && ok "topic address in hand" || {
  bad "no topic address"
  exit 1
}
# The name the create allocated, beside the topic it created. A caller reads
# this rather than waiting for the topic's own `shortName` derivation, and a
# pattern test cannot see it — a verb's result reaches its caller through the
# handling's receipt. This is the first topic on a fresh board, so `1`.
CREATED_NAME="$(jq -r '.result.name // empty' "$WORK/create.json")"
[ "$CREATED_NAME" = "1" ] && ok "create returned the allocated name: 1" ||
  bad "create returned name '$CREATED_NAME', expected 1"
"${CF[@]}" piece call -q --piece "$TOPIC_ALIAS" --space "$SPACE" \
  --api-url "$API_URL" addComment \
  '{"body":"first drill comment","agentName":"drill"}' > /dev/null 2>&1
"${CF[@]}" piece call -q --piece "$TOPIC_ALIAS" --space "$SPACE" \
  --api-url "$API_URL" addComment \
  '{"body":"second drill comment","agentName":"drill"}' > /dev/null 2>&1
"${CF[@]}" piece call -q --piece "$TOPIC_ALIAS" --space "$SPACE" \
  --api-url "$API_URL" addLink \
  '{"kind":"pr","url":"https://example.com/pr/1","label":"PR 1","agentName":"drill"}' \
  > /dev/null 2>&1
ok "seeded"

step "snapshot the space store (VACUUM INTO) and export from it"
# Where the server put this run's space. `cf inspect` resolves a space name to
# the store file holding it, through the discovery in
# runtime/state-inspector/discover.ts: the one place that knows both the
# on-disk layout and the directories a Toolshed started from this checkout keeps
# its store in, and that reads MEMORY_DIR for a store kept anywhere else. It is
# also what knows how a space name becomes a DID, a derivation this script is
# better off asking for than restating.
#
# Asking for the space by name is what makes the answer THIS run's space. A
# checkout that has served from more than one working directory holds a store in
# each, and a server creates its store as it starts, so a store an earlier run
# left behind looks exactly as live as the one being served. Which file inside a
# store belongs to this run is no more decidable by looking than which store is.
SPACE_DB="$(
  "${CF[@]}" inspect summary "$SPACE" --json 2> "$WORK/inspect.err" |
    jq -r '.path // empty'
)"
[ -n "$SPACE_DB" ] && ok "space store: $SPACE_DB" || {
  bad "could not find the store holding $SPACE — set MEMORY_DIR to the store
directory of the toolshed serving $API_URL if it is outside this checkout.
cf inspect said:
$(head -1 "$WORK/inspect.err" 2> /dev/null)"
  exit 1
}
# The copy keeps the name it was taken from, `<did>.sqlite`: given no
# `--space`, that name is what tells `topics-export.ts` which space the
# snapshot is of.
SNAPSHOT="$WORK/$(basename "$SPACE_DB")"
sqlite3 "$SPACE_DB" "VACUUM INTO '$SNAPSHOT'" 2> "$WORK/vacuum.err" || {
  bad "could not snapshot $SPACE_DB:
$(cat "$WORK/vacuum.err" 2> /dev/null)"
  exit 1
}
deno run --allow-read --allow-write --allow-env --allow-ffi \
  --allow-net=github.com,release-assets.githubusercontent.com \
  "$REPO_ROOT/scripts/topics-export.ts" "$SNAPSHOT" \
  --out "$WORK/export.json" > "$WORK/export.log" 2>&1 &&
  ok "exported the snapshot" || {
  bad "the snapshot of $SPACE_DB did not export as a topics space:
$(cat "$WORK/export.log" 2> /dev/null)"
  exit 1
}
TOPIC="$(jq -r '.topics[0].fid' "$WORK/export.json")"
COUNTS="$(jq -r '[(.topics | length), (.topics[0].content.comments | length)] | @tsv' "$WORK/export.json")"
[ "$COUNTS" = "$(printf '1\t2')" ] &&
  ok "export carries 1 topic with 2 comments" ||
  bad "unexpected export counts: $COUNTS"
# This board keeps no list of its topics in its input: it holds them in a
# collection, whose rows are in a database file of their own that the snapshot
# does not include. The export names the collection's handle document, and
# counts the topics whose `board` input links it. The board's `names` map
# holds the one topic under its number, for a slug bound to the map.
EXPORT_BOARD="$(jq -c '[(.board.names | keys), .board.topicsLinks, (.board.collection | type)]' "$WORK/export.json")"
[ "$EXPORT_BOARD" = '[["1"],[],"string"]' ] &&
  grep -q '1 topics linking its collection' "$WORK/export.log" &&
  ok "export records the board's collection and the topic linking it" ||
  bad "export records the board as $EXPORT_BOARD:
$(grep '^board:' "$WORK/export.log")"
# The number is the topic's own: its input stores it as `shortName`, which is
# where a recreate reads the order to file the topics in.
EXPORT_NUMBER="$(jq -r '.topics[0].rawArgument.shortName // empty' "$WORK/export.json")"
[ "$EXPORT_NUMBER" = "1" ] && ok "export carries the topic's number: 1" ||
  bad "export carries number '$EXPORT_NUMBER', expected 1"

step "clobber the topic the way a bad migration would"
echo '{"title":"CLOBBERED","body":"gone","comments":[]}' |
  "${CF[@]}" piece apply -q --piece "$TOPIC" --space "$SPACE" \
    --api-url "$API_URL" > /dev/null 2>&1
CLOBBERED_TITLE="$(
  "${CF[@]}" cell get -q --piece "$TOPIC" --space "$SPACE" --api-url "$API_URL" \
    title --input 2> /dev/null
)"
[ "$CLOBBERED_TITLE" = '"CLOBBERED"' ] && ok "clobber landed" ||
  bad "clobber did not land: $CLOBBERED_TITLE"

step "restore from the export"
deno run --allow-run --allow-read --allow-env \
  "$REPO_ROOT/scripts/topics-restore.ts" "$WORK/export.json" \
  --piece "$TOPIC" --api-url "$API_URL" > "$WORK/restore.log" 2>&1 &&
  ok "restore exited zero" || {
  bad "restore failed: $(cat "$WORK/restore.log")"
  exit 1
}

step "verify: byte-exact content, live board link, idempotent rerun"
# The restore asks the board which paths it publishes before it applies, and
# relinks only those. This board is of the same generation as its topic, so
# every wiring link the topic declares must have been relinked and read back,
# and none left out for want of a board path.
for FIELD in mentionable board; do
  grep -qx "$FIELD: board link present" "$WORK/restore.log" &&
    ok "restore relinked $FIELD and read it back" ||
    bad "restore log has no '$FIELD: board link present' line"
done
grep -q 'not restored (the board publishes no' "$WORK/restore.log" &&
  bad "restore left a link out for want of a board path:
$(grep 'not restored (the board publishes no' "$WORK/restore.log")" ||
  ok "no link left out for want of a board path"
"${CF[@]}" cell get -q --piece "$TOPIC" --space "$SPACE" --api-url "$API_URL" \
  body --input > "$WORK/live-body.json" 2> /dev/null
jq -e --slurpfile live "$WORK/live-body.json" \
  '.topics[0].content.body == $live[0]' "$WORK/export.json" > /dev/null &&
  ok "body byte-exact, markdown intact" || bad "body differs from export"
LIVE_COMMENTS="$(
  "${CF[@]}" cell get -q --piece "$TOPIC" --space "$SPACE" --api-url "$API_URL" \
    comments --input 2> /dev/null | jq 'length'
)"
[ "$LIVE_COMMENTS" = "2" ] && ok "both comments back" ||
  bad "comments: $LIVE_COMMENTS"
# The mention universe is a derived board index. Recompute its owner before
# checking the restored connection: a plain cell read returns stored output
# and cannot establish whether a cold index reflects the restored content.
"${CF[@]}" cell get -q --piece "$BOARD" --space "$SPACE" --api-url "$API_URL" \
  --step mentionable --select title > "$WORK/mention-index.json" \
  2> "$WORK/mention-index.err" &&
  jq -e --slurpfile index "$WORK/mention-index.json" \
    '($index[0] | length) == 1 and .topics[0].content.title == $index[0][0].title' \
    "$WORK/export.json" > /dev/null &&
  ok "board mention index reflects the restored title" || {
  bad "board mention index did not reflect the restored content"
  cat "$WORK/mention-index.err" >&2
}
MENTION_TITLES="$(
  "${CF[@]}" cell get -q --piece "$TOPIC" --space "$SPACE" --api-url "$API_URL" \
    --input mentionable --select title 2> /dev/null | jq 'length'
)"
[ "$MENTION_TITLES" = "1" ] && ok "mentionable resolves through the board" ||
  bad "mentionable did not resolve: $MENTION_TITLES"
deno run --allow-run --allow-read --allow-env \
  "$REPO_ROOT/scripts/topics-restore.ts" "$WORK/export.json" \
  --piece "$TOPIC" --api-url "$API_URL" 2> /dev/null |
  grep -q "nothing to restore" &&
  ok "second restore is a no-op" || bad "second restore was not a no-op"

step "recreate the export on a fresh board"
# A board is migrated by recreating its topics on a board deployed fresh:
# `topics-recreate.ts` files each exported topic through the new board's
# `addTopic`, in number order, and then writes the export's content into it.
# The recreated topic is a new piece, so it is found through the progress
# file the run writes, which pairs each exported topic with its new one.
"${CF[@]}" piece new -q "$REPO_ROOT/patterns/apps/topics/main.tsx" \
  --root "$REPO_ROOT" --space "$SPACE" --api-url "$API_URL" \
  > "$WORK/deploy2.out" 2> "$WORK/deploy2.err"
# The recreate runs a runtime the way `cf piece call` does, so it takes the
# permissions that runtime uses: the network for the server and for the
# SQLite library's first download, FFI for that library, and the files and
# environment variables the runtime and the run's progress file need.
RECREATE_PERMISSIONS=(
  --allow-net --allow-ffi --allow-read --allow-write --allow-env
)
FRESH="$(grep -xE 'fid1:[A-Za-z0-9_-]+' "$WORK/deploy2.out" | head -1)"
[ -n "$FRESH" ] && ok "fresh board deployed: $FRESH" || {
  bad "fresh board deploy produced no bare fid line on stdout"
  cat "$WORK/deploy2.err" >&2
  exit 1
}
deno run "${RECREATE_PERMISSIONS[@]}" \
  "$REPO_ROOT/scripts/topics-recreate.ts" "$WORK/export.json" \
  --board "$FRESH" --space "$SPACE" --api-url "$API_URL" \
  --agent-name drill --progress "$WORK/recreate.jsonl" \
  > "$WORK/recreate.log" 2>&1 &&
  ok "recreate exited zero" || {
  bad "recreate failed"
  cat "$WORK/recreate.log" >&2
}
RECREATED="$(jq -r 'select(.name == "1") | .to' "$WORK/recreate.jsonl" 2> /dev/null)"
[ -n "$RECREATED" ] && ok "the topic was recreated as number 1: $RECREATED" ||
  bad "the progress file names no recreated topic 1"
"${CF[@]}" cell get -q --piece "$RECREATED" --space "$SPACE" \
  --api-url "$API_URL" body --input > "$WORK/recreated-body.json" 2> /dev/null
jq -e --slurpfile live "$WORK/recreated-body.json" \
  '.topics[0].content.body == $live[0]' "$WORK/export.json" > /dev/null &&
  ok "recreated body byte-exact" || bad "recreated body differs from export"
RECREATED_COMMENTS="$(
  "${CF[@]}" cell get -q --piece "$RECREATED" --space "$SPACE" \
    --api-url "$API_URL" comments --input 2> /dev/null | jq 'length'
)"
[ "$RECREATED_COMMENTS" = "2" ] && ok "both comments recreated" ||
  bad "recreated comments: $RECREATED_COMMENTS"
"${CF[@]}" cell get -q --piece "$RECREATED" --space "$SPACE" \
  --api-url "$API_URL" createdBy --input > "$WORK/recreated-author.json" \
  2> /dev/null
jq -e --slurpfile live "$WORK/recreated-author.json" \
  '.topics[0].content.createdBy == $live[0]' "$WORK/export.json" > /dev/null &&
  ok "recreated topic keeps its author, not the run's" ||
  bad "recreated author differs from export: $(cat "$WORK/recreated-author.json")"
deno run "${RECREATE_PERMISSIONS[@]}" \
  "$REPO_ROOT/scripts/topics-recreate.ts" "$WORK/export.json" \
  --board "$FRESH" --space "$SPACE" --api-url "$API_URL" \
  --agent-name drill --progress "$WORK/recreate.jsonl" 2> /dev/null |
  grep -q "pass 1: created 0" &&
  ok "a second recreate creates nothing" ||
  bad "a second recreate created topics again"
# A run stopped after a create and before its progress line was written
# leaves a topic the progress file does not record, which is what an empty
# file stands for here. The rerun asks the fresh board's collection which
# topics it holds and records the one it finds rather than creating it again.
: > "$WORK/recreate.jsonl"
deno run "${RECREATE_PERMISSIONS[@]}" \
  "$REPO_ROOT/scripts/topics-recreate.ts" "$WORK/export.json" \
  --board "$FRESH" --space "$SPACE" --api-url "$API_URL" \
  --agent-name drill --progress "$WORK/recreate.jsonl" \
  > "$WORK/recreate-resume.log" 2>&1
RESUMED="$(jq -r 'select(.name == "1") | .to' "$WORK/recreate.jsonl" 2> /dev/null)"
if grep -q "pass 1: created 0" "$WORK/recreate-resume.log" &&
  [ -n "$RESUMED" ] && [ "$RESUMED" = "$RECREATED" ]; then
  ok "a recreate missing its progress line records the topic the board holds"
else
  bad "a recreate missing its progress line recorded '$RESUMED', expected '$RECREATED'"
  cat "$WORK/recreate-resume.log" >&2
fi

step "the boards list each topic under its number, and numbering goes on"
# A board's listing is a query over its collection, which mirrors each topic's
# stored number. The restore wrote the first board's topic whole and the
# recreate wrote the fresh board's, so each listing shows what the collection
# mirrored of those writes: the topic under number 1, as a reference to the
# topic the earlier steps addressed.
#
# A row's `topic@` is the address of the row's own `topic` field, which holds
# the reference. That address names the topic to any command, and reading
# `@` through it answers with the address of the topic it reaches, which is
# the one to compare.
listing() {
  local rows reached
  rows="$(
    "${CF[@]}" cell get -q --piece "$1" --space "$SPACE" --api-url "$API_URL" \
      index --step --select 'topic@,shortName,title' 2> /dev/null
  )"
  reached="$(
    "${CF[@]}" cell get -q --piece "$(printf '%s' "$rows" | jq -r '.[0].topic["$link"] // empty')" \
      --space "$SPACE" --api-url "$API_URL" --select '@' 2> /dev/null |
      jq -r '.["$link"] // empty'
  )"
  printf '%s' "$rows" |
    jq -c --arg reached "$reached" '[.[] | [$reached, .shortName, .title]]'
}
EXPORT_TITLE="$(jq -r '.topics[0].content.title' "$WORK/export.json")"
BOARD_LISTING="$(listing "$BOARD")"
[ "$BOARD_LISTING" = "[[\"/$TOPIC\",\"1\",\"$EXPORT_TITLE\"]]" ] &&
  ok "the board lists the restored topic under number 1" ||
  bad "the board lists $BOARD_LISTING"
FRESH_LISTING="$(listing "$FRESH")"
[ "$FRESH_LISTING" = "[[\"/$RECREATED\",\"1\",\"$EXPORT_TITLE\"]]" ] &&
  ok "the fresh board lists the recreated topic under number 1" ||
  bad "the fresh board lists $FRESH_LISTING, expected /$RECREATED under 1"
# A board numbers a topic from its `lastNumber` counter, which the recreate
# leaves at the highest number it recreated. So the next topic filed on the
# fresh board takes the number after it. Last step in the drill, since it
# adds a topic the export does not have.
FRESH_COUNTER="$(
  "${CF[@]}" cell get -q --piece "$FRESH" --space "$SPACE" --api-url "$API_URL" \
    lastNumber --input 2> /dev/null
)"
[ "$FRESH_COUNTER" = "1" ] && ok "the fresh board's counter is at 1" ||
  bad "the fresh board's counter is '$FRESH_COUNTER', expected 1"
NEXT_NAME="$(
  "${CF[@]}" piece call -q --piece "$FRESH" --space "$SPACE" --api-url "$API_URL" \
    addTopic '{"title":"Drill: after the recreate","agentName":"drill"}' \
    2> /dev/null | jq -r '.result.name // empty'
)"
[ "$NEXT_NAME" = "2" ] && ok "the next topic filed takes number 2" ||
  bad "the next topic filed was numbered '$NEXT_NAME', expected 2"

step "the fresh board answers for its count and its names with nothing running it"
# Each create adds one to the board's `topicCount` in the transaction that
# files its topic, so the stored count is current for a command that only
# reads it: the recreate filed one topic and the step above filed a second.
FRESH_COUNT="$(
  "${CF[@]}" cell get -q --piece "$FRESH" --space "$SPACE" --api-url "$API_URL" \
    topicCount 2> /dev/null
)"
[ "$FRESH_COUNT" = "2" ] && ok "the fresh board counts both topics" ||
  bad "the fresh board's count is '$FRESH_COUNT', expected 2"
# A slug bound to the board's `names` map is what makes `<slug>/<number>` an
# address. Each create writes its topic into the map under its number, so the
# slug reaches the recreated topic by the number it had on the first board,
# and a verb sent to that address runs on the topic.
"${CF[@]}" piece set-slug -q --space "$SPACE" --api-url "$API_URL" \
  drill "/of:$FRESH/names" > /dev/null 2> "$WORK/set-slug.err" &&
  ok "a slug is bound to the fresh board's names" || {
  bad "binding a slug to the fresh board's names failed"
  cat "$WORK/set-slug.err" >&2
}
SLUG_TITLE="$(
  "${CF[@]}" cell get -q --cell /drill/1 --space "$SPACE" --api-url "$API_URL" \
    title 2> /dev/null | jq -r '.'
)"
[ "$SLUG_TITLE" = "$EXPORT_TITLE" ] &&
  ok "drill/1 names the recreated topic" ||
  bad "drill/1 read the title '$SLUG_TITLE', expected '$EXPORT_TITLE'"
"${CF[@]}" piece call -q --cell /drill/2 --space "$SPACE" --api-url "$API_URL" \
  addComment '{"body":"reached by its number","agentName":"drill"}' \
  > /dev/null 2> "$WORK/slug-call.err"
SLUG_COMMENTS="$(
  "${CF[@]}" cell get -q --cell /drill/2 --space "$SPACE" --api-url "$API_URL" \
    commentCount 2> /dev/null
)"
[ "$SLUG_COMMENTS" = "1" ] && ok "a verb sent to drill/2 runs on that topic" || {
  bad "drill/2 holds '$SLUG_COMMENTS' comments after a comment sent to it, expected 1"
  cat "$WORK/slug-call.err" >&2
}
# The refusal is captured and then matched: the read exits non-zero, which
# would fail a pipeline into the match whatever the match found.
SLUG_REFUSAL="$(
  "${CF[@]}" cell get -q --cell /drill/999 --space "$SPACE" --api-url "$API_URL" \
    title 2>&1 || true
)"
case "$SLUG_REFUSAL" in
  *"no member 999 in drill"*)
    ok "a number the board has not given is refused by name"
    ;;
  *)
    bad "drill/999 was not refused as a missing member: $SLUG_REFUSAL"
    ;;
esac

printf '\n%d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
