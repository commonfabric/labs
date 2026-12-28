# Experimental Flags Registry

This is the single central registry of experimental flags in the repository. An
experimental flag is a toggle that gates the incremental rollout of an
in-progress feature: it lets the new behavior ship in a dormant state, be
enabled deliberately for testing or dogfooding, and be graduated to always-on
(or removed) once the feature is finished.

Update this registry in the same change that adds, changes or removes a flag.
Record its default, owner, purpose and the condition for removing it.

## Trusted action endorsement

The compiled-row server owns `require_plan_endorsement` in `creation.json`.
The temporary default is `false`. A pattern can declare a trusted action on
its own verified template. Set it to `true` to require deployment approval
of the plan hash or the specific binding. Both modes require a signed
gesture. See [reviewed pattern actions](cf.md#reviewed-pattern-actions).
Remove the flag when the server can enforce the agreed trust policy for
installed plans and their successors without a deployment allowlist.

## Recording what a delegate writes

The server records the person and the agent on fields that declare
authorship. This has no switch. See
[LABEL-112](../specs/compiled-row-runtime/08-labels-and-policy.md#the-acting-principal-and-evidence).

## FUSE mount cache tuning

The row mount has a fixed cache policy. [Mount startup](../../runtime/fuse/mod.ts)
passes `noattrcache: true` to
[`buildMountFuseArgs`](../../runtime/fuse/mount-options.ts). On FUSE-T this
selects `-o noattrcache`, and startup also requests `namedattr`. Other
providers ignore the FUSE-T cache setting. The mount exposes no cache
tuning flag. See the [FUSE-T evaluation](../history/packages/fuse/noattrcache-mount-option-evaluation.md)
for the distinction between negative name caching and attribute timeouts.
