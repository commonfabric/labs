#!/bin/bash
# race.sh: two people sign conflicting words while my server is paused. Says whether the refused person keeps the page.
cd "$(dirname "$0")"; . ./env.sh; . ./browser.sh; d=$PWD/cases/lost; G=${SOURCE:?the folder of main.tsx}
spot() { b "$1" eval "(()=>{const deep=(r,o=[])=>{for(const n of r.querySelectorAll('*')){o.push(n); if(n.shadowRoot) deep(n.shadowRoot,o)} return o}; const n=deep(document).find(n=>n.nodeName==='BUTTON'&&!n.disabled&&(n.getAttribute('aria-label')||n.textContent).replace(/\s+/g,' ').includes($(jq -nc --arg a "$2" '$a'))); if(!n) return 'none'; n.scrollIntoView({block:'center'}); const r=n.getBoundingClientRect(); return Math.round(r.left+r.width/2)+' '+Math.round(r.top+r.height/2)})()" | tr -d '"'; }
click(){ b $1 batch "mouse move $2" "mouse down" "mouse up" >/dev/null; }
did(){ as $1 identity | jq -er '.principal//.did//.identity//.address'; }
run(){ ids="\"$(did owner)\",\"$(did ann)\",\"$(did ben)\""; sp=$(as owner create | jq -r .address); ./confirm.exp $CF --key keys/owner.key grant $sp everyone writer >/dev/null 2>&1; as owner save $sp $G/main.tsx --root $G --first --lock $d/lock$1 > $d/save$1; at=$(as owner instantiate $sp $(jq -r .lineage $d/lock$1) --bindings "{\"neighbors\":[$ids]}" 2>&1 | tail -1 | tee $d/i$1 | jq -r .instance); [ "$at" = null ] && { head -c 300 $d/i$1; return; }; as owner call $at/open >/dev/null
  for w in ann ben; do LIMIT=40 b $w open "$(page $at)" >/dev/null & done; wait; sleep 3
  for w in ann ben; do click $w "$(spot $w 'Sentence 3')"; done; sleep 2
  e=$(spot ben "Agree to these words"); p=$(spot ann "Sign other words"); echo "run $1: ben at $e, ann at $p"
  S=$(cat server.pid); kill -STOP $S; click ann "$p"; sleep 0.5; click ben "$e"; sleep 0.5; kill -CONT $S; sleep 6
  echo "  ben after: $(b ben get text body | tr '\n' ' ' | sed 's/.*Inspector//' | cut -c1-170)"; echo "  message: $(b ben get text body | tr '\n' ' ' | grep -o 'This action[^.]*\.\|Pattern subscription[^.]*\|The action[^.]*\.' | sort | uniq -c | tr '\n' ' ')"; grep 'Refused\|refused' server.log | tail -1 | cut -c1-140; }
for i in ${@:-1}; do run $i; done
