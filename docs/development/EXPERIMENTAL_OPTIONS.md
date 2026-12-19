# Experimental Flags Registry

This is the single central registry of experimental flags in the repository. An
experimental flag is a toggle that gates the incremental rollout of an
in-progress feature: it lets the new behavior ship in a dormant state, be
enabled deliberately for testing or dogfooding, and be graduated to always-on
(or removed) once the feature is finished.

Update this registry in the same change that adds, changes or removes a flag.
Record its default, owner, purpose and the condition for removing it.

## FUSE mount cache tuning

### `fuseNfsCacheTuning`

- **Toggle via.** `cf fuse mount --attrcache-timeout <seconds>` or
  `cf fuse mount --noattrcache` (mutually exclusive). Both plumb through the
  background supervisor and the compiled binary's hidden
  `fuse-daemon`/`fuse-supervisor` subcommands to `-o attrcache-timeout=<n>` /
  `-o noattrcache` in the args handed to FUSE-T's `fuse_mount`
  ([`runtime/fuse/mount-options.ts`](../../runtime/fuse/mount-options.ts),
  `buildMountFuseArgs`). The options are applied only when the loaded provider
  is FUSE-T; Linux and macFUSE mounts accept and ignore the flags, matching
  `--allow-other`'s Linux-only handling in reverse.
- **Added by.** Ian Hickson (noattrcache evaluation following #4642/#4654).
- **Purpose.** FUSE-T serves mounts through the macOS NFS client and ignores the
  entry/attribute timeouts the filesystem returns, so the client's age-based
  5-60 second caching defaults apply: a daemon-side `ENOENT` seeds a negative
  name cache entry served without daemon round-trips, and cached directory
  listings are served stale. Measured against a live space on FUSE-T 1.2.7 /
  macOS 26 (2026-07-14, recorded in
  [the evaluation](../history/packages/fuse/noattrcache-mount-option-evaluation.md)):
  untuned mounts showed stale-`NotFound` windows of 3.2-56.3 s and listing
  staleness of 0.8-53.4 s, while `attrcache-timeout=1` bounded both below half a
  second at no measurable stat cost (about 2 microseconds per stat,
  cache-served) and with zero read errors through sustained rebuild storms.
  `noattrcache` on FUSE-T 1.2.x maps to the NFS `nonegnamecache` flag only; it
  left 7.5-29 s windows and is kept as a diagnostic dial.
- **Current default and planned end state.** The flag value is a whole number of
  seconds. When neither flag is given, cf itself adds `-o attrcache-timeout=1`
  (one second) to every FUSE-T mount — the default lives in cf's
  `buildMountFuseArgs`, not in FUSE-T, whose own default is the untuned NFS
  client caching. `--attrcache-timeout 0` turns cf's addition off and leaves
  that untuned caching in place.
- **Status on 2026-07-14.** Implemented, on by default for FUSE-T mounts.
  Validated by a 5-minute live-space soak (1296 daemon-side writes, ~2790 reads
  per probe target, p99 read latency 4 ms, worst transient 110 ms, zero
  stale-negative false positives, daemon CPU ≤3%, no livelock).
- **Path to removal.** Fold the default into permanent documented behavior
  or retire the dial if FUSE-T replaces its NFS backend.
