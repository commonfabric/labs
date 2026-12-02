# Treadle

Treadle is an experimental code name. Formalized, this protocol becomes the
Common Fabric Pattern Protocol.

A pattern's UI, mounted over a WebSocket by a client with no browser. The
server, `cf serve` (`server.ts` beside this file, a standalone script and not a
`cf` command), holds the runtime and one reconciler for each mount; the client
holds the node tree the operations build, draws it, and sends back the events a
person makes on it.

## Transport

One WebSocket, `ws://127.0.0.1:<port>/`. Every message is a JSON object in a
text frame with a `type`. Bytes, when a message carries any, travel in a binary
frame of their own, never encoded inside JSON. No message so far carries bytes.

## Messages

Five kinds. One socket mounts at most one tree at a time: the server closes a
socket that mounts again while its tree stands, or that sends a frame that is
not one of these messages.

| `type`    | From   | Fields                               | Meaning                                                                                  |
| --------- | ------ | ------------------------------------ | ---------------------------------------------------------------------------------------- |
| `mount`   | client | none                                 | Mount the server's pattern.                                                              |
| `mount`   | server | `root: number`                       | The answer: the id of the node the tree's children are inserted into. Batches follow.    |
| `batch`   | server | `batchId: number`, `ops: VDomOp[]`   | Operations to apply in order, as one change.                                             |
| `applied` | client | `batchId: number`                    | Every batch up to and including `batchId` is applied.                                    |
| `event`   | client | `handlerId: number`, `event: object` | A person's event on a node, for the handler a `set-event` operation named.               |
| `unmount` | either | none                                 | The tree is gone; the server's last batch removes it. Closing the socket means the same. |

`ops` are the operations of `runtime/html/src/vdom-ops.ts`, unchanged:
`create-element`, `create-text`, `update-text`, `set-prop`, `remove-prop`,
`set-event`, `remove-event`, `set-binding`, `set-piece-boundary`,
`clear-piece-boundary`, `insert-child` and `remove-node`. Node ids are the
server's. `insert-child` with `beforeId: null` appends.

`event` carries the fields of `SerializedEvent` in
`runtime/html/src/main/events.ts` that apply: at least `type` (`"click"` for a
press), and for keys and pointers the modifier flags.

A handler removed by a `remove-event`, or with its node by a `remove-node`,
stays callable until the client acknowledges, with `applied`, the batch that
removed it, so an event the client sent before it saw the removal still lands. A
client acknowledges a batch once it is applied to its tree.

A press may produce no batch, or several, and so may a mount: a client applies
batches as they come rather than counting them.

## A session

```
client                         server
  mount            ─────────▶
                   ◀─────────  mount { root: 0 }
                   ◀─────────  batch { batchId: 0, ops: [...] }
  applied { 0 }    ─────────▶
  event { 7, {type: "click"} } ▶
                   ◀─────────  batch { batchId: 1, ops: [update-text ...] }
  applied { 1 }    ─────────▶
  unmount          ─────────▶
```

Every mount of one server sees the same pattern instance, so a press from one
client redraws every other.
