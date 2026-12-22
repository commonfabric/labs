---
name: pattern-deploy
description: Check and install a compiled pattern on an authorized deployment.
user-invocable: false
---

# Installing a pattern

Read `docs/development/cf.md` and confirm the server, space and signer. Run the
local pattern tests and verify the plan first. Check a new lineage with
`cf check SPACE ENTRY --first`. For an update, use the revision your source was
read at and its matching lock. Inspect diagnostics and proposed changes before
saving.

`cf save SPACE ENTRY --lock FILE` returns the lineage and records its lock on
commit. It also records the saved revision in `FILE.revisions`, and later saves
with that lock require it. If a save is refused with class `guard`, someone else
may have saved. Fetch the installed source with `cf source`, merge it, and pass
the `revision` it printed as `--revision`. Never take the number from
`cf lineages` or the refusal without reading the source. Keep the lock with the
entry. Explicitly review renames and retirements before accepting lock changes.
Use `cf instantiate SPACE LINEAGE` only when a new instance is wanted. Verify
the resulting instance with `cf describe`, read its expected views, and exercise
its UI as the intended viewer. Report the deployment, space, instance, revision
and checks performed.
