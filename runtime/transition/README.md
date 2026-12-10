# Rehearsing a carry map

The transition client reads a copy of a memory-v2 space through the state
inspector. It can inspect a map offline or submit its candidates to a fresh
local compiled host. Prepare the copy with the
[space clone rehearsal procedure](../../docs/development/space-clone-rehearsal.md).

A map identifies the source space and the source pattern's identity, symbol and
argument schema reference. The `topic` map sends the original title and body to
Topics' ordinary `file` verb. The `chatMessage` map sends an independent message
body to FabriChat's ordinary `send` verb. The source piece must expose its
membership and its input must carry the selected fields under explicit public
declarations. Other labels, links, scopes and pattern identities are omitted and
reported. The host issues fresh row identities under the transition session.
Other source fields are listed as omissions.

For example, this map selects the pinned November Topics vintage. Its matching
pieces lack an explicit public membership declaration.

```json
{
  "space": "topic-rehearsal",
  "maps": [{
    "kind": "topic",
    "identity": "zgpWHkY-hYRivsCnqOr_8_LexGM1mczkcTXmwBKvbiE",
    "symbol": "default",
    "argumentSchema": "cid:fid1:R3cI7t2_Pr0zbleaMVLTcOyqJXPIw7sP3ECTQVp8lbA"
  }]
}
```

From the checkout root, inspect the copy and then apply eligible rows to a
dedicated loopback server. The destination view must start empty. The rehearsal
requires exclusive use of that destination during application. Keep the state
directory private. It holds the transition cookie and the retry keys needed to
resume the same run. Keep offline reports with the source copies.

```sh
deno run --frozen --allow-read --allow-ffi --allow-env runtime/transition/rehearse.ts inspect copy.sqlite map.json > inspection.json
deno run --frozen --allow-read --allow-ffi --allow-env --allow-write=state --allow-net=127.0.0.1 runtime/transition/rehearse.ts apply copy.sqlite map.json http://127.0.0.1:17367/api/ state > rehearsal.json
```

The client records the key for each attempted event before sending it. It
compares visible fields returned by the destination for the transition session
and a reader to the fields read from the source copy. It reports differences,
including values normalized by an ordinary verb. A failed connection can be
retried with the same state directory. A different source candidate set or
destination needs a new rehearsal.

The [protocol rehearsal](test/rehearsal.py) builds a database using the original
memory engine, reads the expected value through that engine, and checks two
applications to a fresh compiled host. Production carry choices, deployment
admission, and comparison through the original application for each authorized
member remain owner and implementation gates.
