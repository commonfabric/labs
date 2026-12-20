---
name: state-inspector
description: Inspect a checkpointed compiled-row backup offline and verify its plans, membership, batch history, and upgrades.
---

# State inspector

Start with `runtime/state-inspector/README.md`. Use a checkpointed backup with
the adjacent journals and upgrade directories intact. From
`runtime/state-inspector/` run `deno task inspect summary <db> --json`. Use
`--address` to supply the space address. For follow verification pin the
deployment with `--server-did` and supply the publisher's checkpoint with
`--publication-source`.

Distinguish a failed verification from unavailable evidence. Report the
generation, history floor and batch head so the reader knows what the backup
covers. Treat data outside its retained history and projections as unknown.
