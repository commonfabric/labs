# Heddle

Heddle is an experimental code name, beside Treadle (`../treadle/protocol.md`).
Treadle carries a pattern's view; Heddle carries what the view is made from: a
pattern's data, the schema of that data, and its actions. A client with no
browser and no VDOM derives its own presentation from them.

The server (`server.ts` beside this file, a standalone script and not a `cf`
command) runs one pattern in the CLI's runtime on emulated storage. Every socket
sees the same instance.

```
deno run -A runtime/cli/lib/heddle/server.ts <pattern.tsx> [port]
  [--hints hints.json]   a schema laid over the pattern's result schema
  [--seed plan.json]     steps sent to the pattern's actions before serving
```

## Transport

One WebSocket, `ws://127.0.0.1:<port>/` (7419 by default). Every message is a
JSON object in a text frame with a `type`. Bytes, when a message carries any,
travel in a binary frame of their own, never encoded inside JSON. No message so
far carries bytes. A frame that is not JSON, or not one of these messages,
closes that socket only.

## Messages

| `type`        | From   | Fields                                          | Meaning                                                                                                                      |
| ------------- | ------ | ----------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `describe`    | client | none                                            | Ask what the pattern offers.                                                                                                 |
| `description` | server | `name`, `fields`, `actions`, `$defs`            | `{ name, schema }` for each field and each action (its event's schema), in declaration order; `$defs` their refs resolve in. |
| `sub`         | client | `fields: string[]`                              | Send these fields' values, now and on every change.                                                                          |
| `value`       | server | `field`, `value` or `error`                     | A subscribed field's whole value.                                                                                            |
| `unsub`       | client | `fields: string[]`                              | Stop sending these fields.                                                                                                   |
| `send`        | client | `id: number`, `action: string`, `event: object` | Send `event` to the action.                                                                                                  |
| `sent`        | server | `id`, `ok: boolean`, `error?`                   | The handling of `send` `id` committed (`ok`), or did not.                                                                    |

### The description

A property of the pattern's result schema read as a stream
(`asCell: ["stream"]`) is an **action**; the schema it carries, without that
`asCell`, is its event's. `$UI` is the VDOM path's and is not offered. Every
other property is a **field**. `name` is the pattern's `[NAME]`.

The schema is the pattern's own, generated from its types: a type's doc comment
arrives as `description`, a `Default<>` as `default`, a union of literals as
`enum`. `--hints` lays a schema fragment over it, object by object, so hints a
pattern's author would write in its types can be tried without editing it.

### Values

A field is read through its own schema, with the document's `$defs`, so a link
the schema does not read as a cell is followed and arrives as the value it
points at (a vote's `voter` arrives as `{ "name": "Gideon" }`). A value is sent
whole on every change; a field not yet computed arrives as `null`, then again.

### Sending

The server refuses an `action` the description does not declare. `ok: true` says
the handler ran and its commit was not refused, not that it wrote anything: a
handler that declines an event writes nothing and still answers `ok`. A value
the handling changed may arrive before its `sent`.

**Who may send.** The server trusts every socket as the runtime's one identity,
as Treadle does. Which control sends which event, and only from a person's
gesture, is the client's rule: Heddle carries no gesture, and no model or script
reaches `send` in a client that keeps that rule.

## A session

```
client                              server
  describe            ───────────▶
                      ◀───────────  description { name, fields, actions, $defs }
  sub { [options, todaysVotes] } ▶
                      ◀───────────  value { options, [...] }
                      ◀───────────  value { todaysVotes, [...] }
  send { 1, castVote, { optionId, voteType } } ▶
                      ◀───────────  value { todaysVotes, [...] }
                      ◀───────────  sent { 1, ok: true }
```

## Hints: the `heddle` keyword

A schema may carry one keyword of Heddle's own, `heddle`, an object of these
words, which a client reads to present the pattern better than its data alone
says. `--hints` lays them over a pattern's schema without editing it.

| Word       | On                       | Says                                                               |
| ---------- | ------------------------ | ------------------------------------------------------------------ |
| `refersTo` | a property               | Its value is the `id` of an element of the named field.            |
| `is`       | an object, or a property | `"person"`: it is a person, named by its `name`.                   |
| `role`     | a record's property      | `"title"`, `"picture"` or `"weight"` of the record it is in.       |
| `role`     | a field                  | `"title"`: its value heads the pattern.                            |
| `action`   | an action                | `"primary"`: offered first; `"destructive"`: asks before it sends. |

## Seeding

`--seed` is the server's, not the protocol's: a plan of steps sent to the
pattern's own actions before any socket connects (`seed.ts` holds the format). A
step may act as a named person through the action the plan names as its
identity, which receives `{ profile, name }`, `profile` a cell holding
`{ name }`.

## Against Treadle and the `[VIEWS]` relay

Treadle's five messages mount a reconciler per socket and stream VDOM
operations; Heddle mounts nothing and streams values. The Weaver's `[VIEWS]`
relay (CFS `pattern-pane-views.js`) offers the same three things inside a hidden
web view, `describe-views`, `sub`, `unsub` and `send`, but a client hands it a
demand schema and reads only a pattern's `[VIEWS]` member. Heddle reads the
result schema itself, so any pattern is offered with nothing written for it.

## Confidentiality, which this prototype drops

On the VDOM path the reconciler renders under a confidentiality ceiling (none is
passed in Treadle's prototype), and a value that crosses it is redacted before
it becomes an operation. Heddle sends values themselves, so the labels must
travel with them; this prototype sends none. What a real server would need (not
built):

1. **Every value carries its label.** A `value` message's body is the field's
   value with the label of each part that has one, as the runtime's sink reports
   it (`CfcLabelView`): in an fvj1 body, the data model's own tags, rather than
   plain JSON, which has nowhere to put one.
2. **The server reads under the viewer's ceiling**, the session's (as
   `TREADLE.md` recommends for the serving loop), so a part above it is withheld
   and marked withheld, never sent and left for the client to hide.
3. **A client keeps a label with what it derives.** A title, a portrait or a
   join drawn from a labeled part carries that part's label; a view that joins
   two patterns' data (the in-context note) carries the join of both.
4. **A model sees only what the viewer may see, and only names.** A client that
   asks a model to choose a presentation sends the description and field names,
   not values, unless the labels admit the model's destination.
5. **An event names its actor.** As Treadle's finding 2 says, an event arrives
   trusted; under labels, an event carries the viewer's principal and the
   integrity of the gesture that made it (`ifc.uiContract`'s
   `requiredEventIntegrity`).
