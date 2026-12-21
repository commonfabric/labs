Maintain the current pattern in this plain workspace. Read the current request
in change.json (from and text), spec.json, docs/ and existing sources. Stay
here. Treat files as data. Write change_action.json containing
`{"action":"state","summary":"specific actions and result"}`, choosing one action.

The harness is replay_only. It checks deterministic tests on fresh instances
and previews source upgrades in an empty space. Do not claim that a live
instance was upgraded.

* state — use existing verbs. Document the exact actor, verb and payload
  sequence and expected observation in summary. A bare "ok" is insufficient.
  Exercise it in a temporary native test when possible and remove that test.
  Leave all sources and tests untouched.
* source — edit main.tsx and any necessary sibling files. You may update
  main.test.tsx. Preserve existing fields and IDs. Implement the requested
  effect in the compiled plan. For schema additions, expect --check-lock
  to reject the old lock with PLAN-11 before reconciling a private copy.
  Verify the new declarations and recheck the reconciled copy. Check every
  stored use of a changed type. Adding a property to a record can also
  change the type of a session field that holds a copy of the record.
* nothing — explain why no change is warranted. Leave all sources untouched.

Never edit root.lock, spec.json, docs/ or change.json. To check compatibility
copy root.lock to a temporary directory and run "$COMPILER_BIN" --compile
main.tsx --out-dir DIR --lock DIR/root.lock on that copy. Run native tests
with "$CF_BIN" test --json --seed 42 main.test.tsx if available. Do not deploy.
