# Ingest channels and the journal sink

## Goal

A sender outside the runtime, such as a phone posting location updates,
should be able to append a record to a space while the owner's laptop is
offline. A consumer should be able to tell which channel delivered a record
without treating its payload as trusted.

## Proposed boundary

Bind each inbound channel to one destination, an authorized writer, a
payload limit and a revocation mechanism. Keep the credential outside
pattern state. Have the trusted adapter derive provenance from its own
channel binding and receipt metadata. A payload cannot select the writer,
destination or provenance it receives.

A journal retains accepted events in sequence for readers that reconnect.
A transient notification can wake a consumer but cannot replace a retained
record. Define the acknowledgment point, duplicate handling, retention and
per-channel quotas before exposing an endpoint.

## Open decisions and acceptance

Review the ingress decision under the [CFC procedure](../development/cfc-spec-correspondence.md).
Specify how authorization survives a restart and how a writer loses access
when a grant expires. Bind the operation to the [commit contract](../specs/compiled-row-runtime/06-store-and-commit.md).
Decide whether transient delivery and the journal share a receipt.

Test replay after a lost acknowledgment, concurrent submissions, malformed
and oversized input, a forged origin and a revoked writer. Verify that a
reader can resume without gaps or duplicates and that a second viewer
cannot infer private records from counts. Keep application-specific
interpretation, including location processing, with the consumer.
