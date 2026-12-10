# Local loopback effect fixture

The row server installs the fixture only when `CF_ROW_LOOPBACK_EFFECT_FIXTURE`
sets a numeric loopback socket and whether it honors idempotency. Directory
hosting refuses this fixture. The connector uses newline-delimited JSON over one
TCP connection per attempt. It sends the stable request key and UTF-8 text. A
sink replies with bounded `{"chunk":"..."}` records and an `"end"` record. The
connector has a five-second deadline and a fixed response byte limit.

The installed echo handlers accept a UUID retry key, text, and a bounded expiry.
Authority comes from the authenticated writer session. The public handler gives
the payload the public fixture label. The protected handler adds its fixed
synthetic confidentiality atom and requires the corresponding fixture ceiling.
The host rechecks its bound sink, current role, expiry, cancellation, and
payload digest before reserving an attempt. Protected replies use a detached
acknowledgment and withhold progress and payload from the requester. The fixture
label and ceiling come from installed code and configuration.

The fixture supports these authenticated endpoints.

| Method and path                   | Result                                                                 |
| --------------------------------- | ---------------------------------------------------------------------- |
| `POST /api/effects`               | Enqueue with `event_id`, `handler`, `text`, `ttl_seconds`; return `id` |
| `POST /api/effects/{id}/dispatch` | Reserve and run; stream public chunks or acknowledge protected work    |
| `POST /api/effects/{id}/cancel`   | Mark pending work or signal the active connector                       |
| `GET /api/effects/{id}`           | Read the authorized durable outcome                                    |

The writer syncs the reservation before opening the socket and syncs a
create-only terminal record before clearing pending state. The journal retains
the immutable request fingerprint and a copy of the fixture payload for
recovery. An idempotent sink receives the same key on retry. An unresolved
non-idempotent attempt is fenced and reported as unknown. Restoring an older
snapshot reapplies reserved keys, cancellations, refusals and terminal outcomes
from the journal. An interrupted reply from a non-idempotent sink reports an
unknown outcome once a socket write has started. A terminal response clears the
request body in the primary store. The directory ledger still retains its
original reservation. Journal growth and fixture receipt retention still need a
production policy.

The acceptance driver runs its own loopback sink and disposable database.

```sh
cargo build --locked -p commonfabric-row-server
python3 -B server/tests/effects_loopback.py target/debug/commonfabric-row-server
```

The fixture covers manual dispatch and public SSE chunks, current role and
ceiling refusal, cancellation, connector decode errors, and a process loss after
the sink receives a reserved request. General fetch, model instances, credential
injection, automated dispatch ticks and timing shaping, response verbs, and
every-step crash qualification remain separate. Requests from derived values,
including embeddings, still require the ruling listed in
[Labels and policy](../../../docs/specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed).
