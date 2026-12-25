#!/bin/bash
# usage: rooted.sh CF PORT [ROOTS]
# Three spaces on one server of its own: a page (home) lists a card (naming), and the card reads a profile.
# ROOTS names the programs that are created as the root of their space, for example "naming" or "home naming".
# Without the defect every line that starts with name: or names: shows "Ada".
# Each run makes a new temporary folder with its own HOME and key, and stops its server at the end.
P="$(cd "$(dirname "$0")" && pwd)"; CF=$1; PORT=$2; R=" $3 "
[ -x "$CF" ] && [ -n "$PORT" ] || { sed -n 2,4p "$0"; exit 1; }
lsof -nP -iTCP:$PORT -sTCP:LISTEN >/dev/null && { echo "port $PORT is taken"; exit 1; }
unset CF_KEY_FILE CF_SERVER CF_DEPLOYMENT CF_JOURNAL
U=$(mktemp -d "${TMPDIR:-/tmp}/rooted.XXXXXX"); K=$U/key; mkdir "$U/home"; cp -R "$P/home" "$U/p-home"; cp -R "$P/naming" "$U/p-naming"; cp -R "$P/profile" "$U/p-profile"
export HOME=$U/home CF_SERVER=ws://127.0.0.1:$PORT CF_JOURNAL=$U/journal; cd "$U"; head -c 32 /dev/urandom > "$K"; chmod 600 "$K"
f() { sed "s/.*\"$1\":\"\([^\"]*\)\".*/\1/"; }
"$CF" init "$U/srv" --listen 127.0.0.1:$PORT --creator-key "$K" --key "$K" > "$U/init.log" 2>&1
"$CF" serve "$U/srv" > "$U/srv.log" 2>&1 & PID=$!; trap 'kill $PID' EXIT
for i in $(seq 40); do sleep 1; grep -q listening "$U/srv.log" && break; done
save() { "$CF" save "$1" "$U/p-$2/main.tsx" --first --lock "$U/$2.lock" --key "$K" 2>&1 | tr '\n' ' ' | f lineage | head -c 64; }
one() {
  local space lineage root=
  space=$("$CF" create --key "$K" 2>&1 | f address); lineage=$(save "$space" $1)
  # A space names the lineage of its root when it is created. The lock keeps the lineage the same.
  case "$R" in *" $1 "*) root=--root; space=$("$CF" create --root "$lineage" --key "$K" 2>&1 | f address); lineage=$(save "$space" $1);; esac
  "$CF" instantiate "$space" "$lineage" $root --key "$K" > "$U/$1.out" 2>&1
  grep -oE 'cf://[^"]*cfrow1:[0-9a-f]+' "$U/$1.out" | tail -1
}
add() { "$CF" call "$1/add" "{\"profile\":\"$2\"}" --key "$K" 2>&1 | grep -oE '"(status|message)":"[^"]*"'; }
PROFILE=$(one profile); CARD=$(one naming); PAGE=$(one home); add "$CARD" "$PROFILE"; add "$PAGE" "$CARD"
for x in "profile $PROFILE/name" "card $CARD/name" "page $PAGE/names" "page $PAGE/names"; do set -- $x
  "$CF" read $2 --key "$K" > "$U/read" 2>&1 & r=$!; ( sleep 12; kill $r ) 2>/dev/null & w=$!; wait $r 2>/dev/null; kill $w 2>/dev/null
  echo "$1 ${2##*/}: $(python3 -I -c "
import sys,re
t=open(sys.argv[1]).read()
runs=[bytes.fromhex(h).decode('latin1') for h in re.findall(r'\"([0-9a-f]{20,})\"',t) if len(h)%2==0]
print([r.replace(chr(0),'') for x in runs for r in re.findall(r'(?:[ -~]\x00){2,}',x) if not r.startswith('d\0i\0d')] or t[-200:])" "$U/read")"
done
grep -v listening "$U/srv.log" | sort | uniq -c | cut -c1-200 | head -5; echo "files: $U"
