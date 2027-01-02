# Using cf

The Rust binary `cf` runs the server, its isolated compiler worker and
[the signed client](../../runtime/core/client/). Use `bin/cf` from a
checkout. It finds the nearest checkout and builds a missing or stale binary
with Cargo. Put `bin` on `PATH` for the examples below. Run `cf which`
through the wrapper to see the checkout.

## Start a local deployment

Run `cf dev` through the installed wrapper or `bin/cf dev` from the repository root. Open
<http://127.0.0.1:8090/> and choose `~/.cf/dev.key` to sign in. The shell
has no built-in signer. The command builds missing or stale browser assets
with `deno task row-assets`. The running server, client and browser need no
Deno process. Press Ctrl-C to shut down.

Use `--port PORT`, `--dir DIR`, `--key FILE` or `--home-entry PATH` to change
the defaults. The first run initializes `.cf/dev`, authorizes the selected
key and installs `patterns/system/home/main.tsx` over a signed session.
Restarts reuse the deployment and the installed root. Keep the deployment
seed and the personal key private.

With `--agent`, the command also creates or reuses `~/.cf/agent.key`
and issues an acts-for delegation in `~/.cf/agent.link`, scoped to
the home space with further delegation disabled. The delegation lasts as
long as the deployment accepts, which is 30 days unless `acts_for_ms` in
`.cf/dev/server.json` states another limit. The command writes the matching
Fabric provider to `~/.cf/agent-provider.json` and prints that path. Copy the
JSON object into the `providers` list of a
[harness profile](../../runtime/core/harness/cf-harness/README.md#a-fabric-provider).
The home is private to you, so the provider opens there only when the profile's
`ceiling` names you.
`cf-harness config person` sets that ceiling, and `cf-harness config init --fabric FILE`
does so in new files. What the agent reads of your data then goes to the
gateway's model provider, unless its label excludes the provider.
The object names the agent's key and link by path. Keep the personal key out
of the agent's environment. Run the command again to renew the link; the
provider entry stays valid while the port and the deployment are the same.
A renewal revokes the link it replaces. If that link is for another
deployment, for example after a run with another `--dir`, it stays valid
there, and the command prints its ID and server so that you can revoke it.
If a renewal fails, `agent.link` keeps the earlier link, and the command
revokes the new one or, if that fails too, prints the ID of the new one.
If the server refuses the agent's key, for example because you revoked it,
the command names the key file and stops. Remove that file to give the agent
a new key. The command also stops if it cannot read `agent.link`.

For a standalone deployment, see [the server guide](../../runtime/core/server/README.md).
Run `cf init DIR --creator-key FILE` once and `cf serve DIR` with a
release containing embedded assets, or pass `--assets runtime/core/target/row-assets`
to serve a local build. In another terminal, select the authorized key and run

```sh
export CF_SERVER=ws://127.0.0.1:8090
export CF_KEY_FILE="$HOME/.cf/dev.key"
cf home setup patterns/system/home/main.tsx --lock home.lock
```

`home setup [ENTRY] [--lock FILE]` creates the personal space and installs
its root. Without an entry, setup follows the Home publication from the
signed deployment description. The server binds the creator and constants
by name in the installed lock. When the deployment gives only lineages,
the CLI uses its bundled source and supplies explicit bindings. For a
custom entry, setup compiles locally, saves the source and installs the
root with its owner binding and initial state. It installs the bundled proposals pattern as
a separate instance and returns its address in `proposals`. Repeating setup
reuses both instances. In the personal space the shell shows pending agent
proposals and asks for a signed decision on the selected proposal.
A home can have one collection of instances (`Members`) in each state that its
space shares. Setup refuses an entry with a second one in the same state, or
with one per person or session, and names the field before it makes the space.
`cf home create` is an alias for `cf home setup`.

When the signed deployment advertises system patterns, setup with the bundled
Home source and lineage follows its Home and Proposals releases automatically.
The browser selects automatic updates for new Homes and for the Profile it
creates with a new persona. Each follow keeps source and has no hold.
Repeating setup preserves existing follow settings and withdrawals. To edit a
followed lineage yourself, use `cf unfollow` before `cf save`. Custom Home
sources, a different Home lineage, an explicit `cf dev --home-entry` and servers
without system publications leave setup under manual control.

Use `cf --help` or `cf COMMAND --help`
for syntax. Most commands write one JSON result to stdout. `follow VIEW` writes one
JSON object per line. Prompts, pending event notices and argument errors go
to stderr. Three failure statuses exit with status 1. `closing` means that the
deployment closed the session, for the `reason` the result names, and gives
`retry_after_ms` for a restart. `unreachable` means that no connection to the
deployment carried the request to an answer: it was refused, reset or timed
out. When a call ends with either status, whether its event committed is
unknown, and `cf outcome ID` finds out. The status `uncertain` (exit 16) means
that the deployment answered something that this `cf` does not know, so the
event may have taken effect. `cf` does not send it again in the same session. A
refusal for a reason that this `cf` does not know has the `class` `unknown`. Both
give the number of the unknown answer in `number`. `error` covers failures
without a status of their own. A committed call has `not_kept` in its result if
the instance runs an earlier version of its pattern and wrote a value for a
field that the installed version no longer has. That value is lost, and the rest
is saved. A value that the caller may not read, or that equals the field's
default, is not reported. The result names the field when the caller can read
the source of the instance's version and its lock gives the name. No open page
is needed.

### Configure services

A pattern reaches a model or a web address through a _service_ of the
deployment. `cf serve` reads them at startup from the object `services` in
`server.json`. The key of an entry is the name that a pattern states in its
option `sink`. Without that option, model calls use the name `model`, and
`fetch`, `fetchText` and `fetchJson` use the name `http`. A service works in
every space, for every pattern and after every update, with no further setup.
A request whose service has no entry is not sent, and the page reads an error.

```json
{
  "services": {
    "model": {
      "kind": "model",
      "address": "http://127.0.0.1:8401/v1/chat/completions",
      "credential_file": "private/model.json",
      "models": ["small"]
    },
    "encoder": {
      "kind": "embed",
      "address": "http://127.0.0.1:8401/v1/embeddings",
      "model": "small",
      "dimension": 768
    },
    "http": {
      "kind": "http",
      "address": "https://api.example.org/",
      "recipient": "everyone"
    }
  }
}
```

| Field | Meaning |
| --- | --- |
| `kind` | `model` for chat completions, `embed` for embeddings, `http` for the paths of one origin, or `post` for one address, such as a webhook, that gets the body of a `POST` |
| `address` | The complete address for `model`, `embed` and `post`, and an origin for `http`. It uses `https`, or `http` with an address of this machine such as `127.0.0.1` |
| `credential_file` | A file with the origin of the address and a token |
| `headers` | Headers that each request has, such as `{"x-caller": "bakery"}` for a gateway that wants to know who calls. A secret does not belong here |
| `recipient` | Who learns what the service receives: `deployment` or `everyone`. Required, except for `model` and `embed`, where it defaults to `deployment` |
| `model` | For `embed`, the name of the model that encodes every text |
| `dimension` | For `embed`, the number of components of each vector |
| `models` | For `model`: the names of the models that a pattern may ask for. A request that names none uses the first |
| `model_header` | For `model`: a header that repeats the name of the model, for a gateway that routes by it |
| `methods` | For `http`: the methods that a pattern may use. The default is `GET` alone. A page can cause a request only if `GET` is one of them |
| `response_headers` | For `http`: the headers of a response that a pattern may read |
| `idempotency_header` | The header with the key of a request. The default is `idempotency-key` |
| `idempotent` | For `http` and `post`: whether the service performs a request only once when it arrives twice with the same key |
| `paid` | Requests to `model` and `embed` always count against the daily limits. For other services this defaults to `false`. Set it to `true` for a paid service |
| `limits` | `attempt_ms` (60,000), `request_ms` (3,600,000), `max_response_bytes` (262,144), `max_retries` (0) and `max_requests` (64) |

To choose the `recipient`, ask two questions. Can anybody else see what
arrives? Can a later request read back what an earlier one sent? If either
answer is yes, write `everyone`. Such a service takes requests only from a
space that everybody may read, and a value whose label names its readers is not
sent to it. A `deployment` service takes requests from every space, and it
receives what the person who asks may read, private notes too. Only the readers
of a request read its answer. A model at a provider that keeps no text for
others, a map and a weather service are examples of `deployment`.

For `embed({ sink: "encoder", text })`, the server sends a `POST` with the text
in `input`, the model name in `model` and the length in `dimensions`. The
answer must have one item in `data`. Its `embedding` is an array of that many
finite numbers. Set `max_response_bytes` high enough for the entire JSON
answer, including the numbers as text and any metadata. At startup the server
checks that an answer with every component written as `0.0` would fit.
The server stores the vector with the answer. Changing the model or the
length makes the server ask again.

A pattern sends to a `post` service with the path `/`, as in
`fetch({ sink: "board", method: "POST", url: "/", body })`. Only the entry holds
the address. The service gets the `body` and the headers of the call.

Everybody who can open a page can cause its requests, and a service can cost
money. A request counts for the person whose page or event caused it. A rule
such as `once` reads and asks with the access of the creator, but its requests
count for the person whose event started it, or for the creator if nobody's did.
Each person can send up to `max_requests` requests per second to the service.
Each request site in a pattern instance also has a limit per person for the
interval the plan states. The default is 64 requests. The option `maxRequests`
sets that limit. Visitors outside the member list of a space share these limits
there. The limits count requests regardless of their price.

Each space also has two numbers for a day, which starts at midnight UTC. They
count all requests to `model` and `embed`, requests to other services with
`paid: true`, and the runs of agents.

```json
{ "daily_limits": { "people": 5000, "unattended": 1000 } }
```

`people` covers the requests that people cause, all of them together. A page or
a press over it gets an error that states the number. `unattended` covers chains
that nobody started. These wait for the next day, as does everything that a rule
sends. The numbers above are the defaults. They are starting values that rest on
examples and not on measured use. Zero allows no such request.

The server saves the daily counts after committing the requests and reads them
on restart. If it stops between the commit and the save, the last batch can be
missing from the count and the space can exceed its limit by that many requests.

A stored answer belongs to the name, the kind and the `response_headers` of its
service. With a new address the server keeps the answers and repeats no paid
request. So if you put another service behind an address, give the entry a new
name. A new name, kind or list of `response_headers` starts without the earlier
answers and refusals: pages and rules send their `GET` requests and model calls
again, and the model calls cost money again. What a handler sent is not sent
again.

For a deployment with `sinks`, start the server once with that field in
`server.json` before removing it. The server records the identifiers of the
sites and their destinations in `answer-sites.msgpack` in the data directory.
Keep that file with the deployment. It lets a page read its stored answers
and errors even while the operator configures `services`. Only `services`
can send a new request.

If a pattern uses `generateObject`, list under `models` only models that accept
an answer schema (`response_format` with `json_schema`). The call sends one and
fails without it. `generateText` sends none. A model writes at most 16,384
tokens for a call that states no `maxTokens`.

`attempt_ms` limits how long the service may take to answer, counted from the
moment the server sends the request. `request_ms` is counted from the event that
made the request and includes the time it waits in the server. A request waits
behind those that were made before it, so `request_ms` must be longer than the
longest such wait. Hundreds of requests can wait where a pattern makes one for
each row of a long list. A request that passes its `request_ms` unsent fails as
`Expired`, or as `Canceled` if the server no longer has its service. One whose
answer is too late fails as `Timeout`.

A server that stops in the middle of an attempt sends the request again after
its next start only if a repetition changes nothing: for a `model`, for an
`http` service whose methods only read, and where `idempotent` is `true`.
Otherwise the request ends with an unknown outcome. An `http` service that also
allows `POST` is not `idempotent` unless its entry says so, which holds for its
`GET` requests too. Only an idempotent service can have `max_retries`.

`max_response_bytes` limits a response twice: the body as the service
sends it, and the bytes that are stored. For `http` and `post`, 28 bytes or
more of these are the status and the kept headers, so the largest body is
that much smaller than the limit. A larger response fails the request.
A response is delivered as one event, so the limit itself has a maximum of
about 9 MiB. The server does not start with a larger one, and names the
largest.

Keep the credential file outside the served asset tree, readable only by
the server account. Paths resolve relative to the configuration file.
The file contains `{"origin":"http://127.0.0.1:8401","bearer":"TOKEN"}`.
The origin must match exactly, including the port and excluding the path.
The token cannot contain a quotation mark or a backslash.
The server adds the bearer authorization header. An unreadable file,
empty token or mismatched origin stops startup.

A pattern's `fetch` can read the response headers `Cache-Control`,
`Content-Encoding`, `Content-Language`, `Content-Type`, `ETag` and
`Last-Modified`. To allow others, list every header that a request may ask for,
as in `"response_headers": ["Link", "Retry-After"]`. A request for a header that
is not listed is refused. The log omits the header name. Cookies and
authentication headers such as `WWW-Authenticate` stop startup.

The lock names a `fetch` in a handler by its address as the source has it, and
shows the start of that address. An operator can read a key there that stands in
a constant path, as in the address of some webhooks. If the lock does not show
the whole address, it has a digest of it, and a short key can be guessed from
that. Use a service of the kind `post` for such a webhook, or keep the whole
address in a field of the pattern and send to that field, as in `url: s.hook`.
The lock then shows only the field's name.

The built-in service `harness` needs no entry. An `agent` call puts a request
in the outbox of the space that asked. The person's harness claims the request
there and sends progress and an answer. If no harness answers within a day,
the page shows why the request ended. See [Agent requests](#agent-requests).

If a handler names a missing service, the server logs the reason without the
name. A page reads `MissingService` for a missing entry. For a configured
service, the log names the service and explains a refusal or an invalid model
response. It omits text from the space, including names of unlisted models.
The same line appears at most once an hour, and at most 1,000 different lines
appear in an hour.

Restart after changing the configuration or rotating credentials. If you remove
an entry, its waiting requests stay until their `request_ms` is over. With an
entry of the same name, kind and response headers, the server resumes sending
them. Until then a page without the entry reads `MissingService`.

## Test a pattern locally

`cf test PATH... [--root DIR] [--seed N] [--json] [--store-dir DIR]` compiles
`.test.ts` and `.test.tsx` files and runs each test in an isolated space.
A directory such as `cf test patterns/` selects tests recursively in path
order, skipping symbolic links. An empty selection or a file without an
exported test fails compilation. If the exported tests in a file collectively
have no steps, the file fails with `ran no steps`. Other compiled files run.
It needs no deployment, credentials, or browser. The human-readable report
prints the seed (default `0`), each result, and the source and field
differences for a failing step. Use `--json` for one report on stdout and
`--store-dir` to keep the stores and print their paths.

Use `--root DIR` when a test or its pattern imports a sibling module.
For example, `cf test --root patterns/system patterns/system/fabrichat`
allows imports from `patterns/system/fabrifile`. The paths still select
the tests. Each selected file and its local imports must resolve inside
the root, including through symbolic links.

See [Testing a compiled row pattern](pattern-tests.md) for a runnable example,
the step functions, and how to reproduce failures.

## Connect and save a pattern

Use a key that the deployment authorizes to create spaces. Generate a new
one with `cf keygen FILE` and register its printed DID with the operator
if needed. `cf identity`, or `cf id`, prints the selected key's DID.
Neither it nor `keygen` connects to a server.

This example uses `jq`, a local server and a pattern with a `count` view and
an `add` verb. Run it from the directory containing the entry module.

```sh
set -e
export CF_SERVER=ws://127.0.0.1:8090
export CF_KEY_FILE="$HOME/.cf/owner.key"
cf identity
space=$(cf create | jq -er .address)
cf check "$space" main.tsx --first
cf save "$space" main.tsx --lock pattern.lock > saved.json
lineage=$(jq -r .lineage saved.json)
cf source "$space" "$(jq -r .plan_hash saved.json)"
app=$(cf instantiate "$space" "$lineage" | jq -er .instance)
cf describe "$app"
cf read "$app/count"
```

- `--server ORIGIN` or `CF_SERVER` selects a `ws://` or `wss://`
  deployment. Use `wss://` for remote connections. The client verifies
  the signed `/.well-known/cf-server` description and the session welcome.
  `--deployment DID` or `CF_DEPLOYMENT` pins the expected server identity.
  Plain WebSocket traffic is unencrypted even with a pin.
  The signed description may place the session socket on another host, such as
  `wss://ws.example.com/ws` for `--server wss://example.com`. Without a pin,
  that host must be the server's own or a subdomain of it. A `wss://` server
  cannot move its socket to an unencrypted one.
- `--key FILE` or `CF_KEY_FILE` selects a raw 32-byte signing seed or
  64 hex digits. With no file, `CF_SEED` supplies 64 hex digits.
  `keygen` creates a new file and refuses to overwrite it. `cf` refuses a file
  that other users can read or write. It also refuses one that they can replace,
  because they own or can write to a directory on the way to it. The message says
  what to change. A sticky directory such as `/tmp` is accepted when you or the
  administrator own both it and the entry that the path uses in it.
  A file in any other form, such as the PEM key files of the earlier tools,
  is refused with exit status 2 and a message that names the file and says
  which form it is in, without showing its content.
- `cf recovery-phrase` prints the selected key's DID and the 24 English
  BIP39 words that encode its seed, the same words the shell shows and
  accepts. Show them only to the person who writes them down.
  `cf keygen FILE --from-recovery-phrase` reads the words from standard
  input, never from an argument, and creates `FILE` holding the same key.
  It refuses a terminal on standard input, which would echo the words:
  pipe them in instead. A wrong word count, an unknown word or a failed
  checksum is refused with exit status 2, and no file is written.
- Repeat `--delegation FILE` in order from issuer to signer for a delegated
  session. `--scope JSON` narrows a session. The optional keys are `role`,
  `spaces` (space DIDs), `verbs` (pairs of hex lineage and verb name),
  `reads` (read bound as a list of DIDs) and `further` (boolean). For
  example, `--scope '{"role":"reader","further":false}'` caps the role.
- `--branch N` selects a numeric branch for resolution, description, views,
  calls and source installs or checks. Omit it for the main line.
- Addresses use `cf://`. The client accepts lenient input and prints
  canonical addresses. `SPACE` means the space address, `INSTANCE` an
  instance address or its hex row ID, and `HOME` the principal's own space.
  A view or verb address includes the export name. Use `describe` to get
  these addresses without having to escape names yourself.

## Spaces and source

- `create [--home] [--root LINEAGE]` signs a genesis naming the current
  principal as first owner. The reply includes `address` and `space_instance`.
  A regular space gets a fresh key. `--home` uses the principal's own key.
- `save SPACE ENTRY [--first | --revision N] [--root DIR] [--lock FILE] [--json]
  [--update-lock] [--rename SECTION:OLD=NEW] [--retire SECTION:NAME]
  [--watch]` walks local TypeScript and TSX imports under
  the entry directory or the specified root. With `--lock FILE` it reads an
  existing lock and atomically writes the returned lock on commit. A rejected
  edit leaves the file intact.
  Use `--first` to require a new lineage. With a lock, `--revision N`
  (also `--expect-revision N`) requires the installed revision to equal
  `N` at commit. A source edit can advance the revision even when the plan
  hash stays the same. `--update-lock` permits compiler changes
  to the lock. `--watch` permits those changes and saves again when any
  bundled module changes. For example, run
  `cf save "$space" main.tsx --lock pattern.lock --watch`.
- A committed save with `--lock FILE` records the new revision in
  `FILE.revisions`, a JSON file beside the lock with one entry for each
  deployment origin, space, branch and lineage. So does `home setup` when it
  installs the root. Later `save` and `check` commands without `--revision`
  require that recorded revision, so a save that someone else made in between
  is refused rather than overwritten. Saves that run at the same time take
  turns updating the record by locking `FILE.revisions.lock`, an empty file
  that stays beside it. The record describes one working copy:
  keep it out of version control, and keep it with the source and lock when you
  move them. A lock whose lineage the space does not hold makes a first save.
- When a save with a recorded or given revision ends without an answer, for
  example because the client stopped waiting, repeat the command. Within the
  retry window it finds the same save in the journal, asks the server for its
  result, or sends it again if the server never got it. So a save that the
  server did finish is not refused for the revision that it raised itself, and
  the lock is written. This also works after `cf outcome` or `cf replay`, which
  leave the lock as it was. A first save, one with other source or options and
  one with `--event-id` are new ones. If the server can no longer say what
  became of the earlier try, the command is a new save too. If that is refused
  for its revision, the reply names the earlier one as `unanswered`, and the
  message says that the installed source can be that of the earlier try.
- When the space holds the lineage and there is no record, for example because
  the lock came from version control, `save` and `check` are refused with class
  `guard` and no `revision`. After either `guard` refusal over a revision, find
  the lineage's `plan_hash` with `cf lineages "$space"` and fetch the installed
  source with `cf source "$space" PLAN_HASH`. Merge its `modules` and `lock`
  with yours, then repeat the command with `--revision` set to the `revision`
  that `source` printed. One committed save records the revision again.
- `check` compiles once without installing or writing the lock. Omit
  `--watch`. Inspect `diagnostics` for errors and notices and `changes`
  for the proposed changes. For example,
  `cf check "$space" main.tsx --expect-revision 1 --lock pattern.lock`.
  Repeat the same revision on `save` to guard against intervening edits.
  `check` never changes the recorded revision.
- A successful `check` or `save` can include notices in `diagnostics`. A
  `D18` notice identifies a path on which a handler write can be
  refused. Another path can reach the same write without that refusal.
  The runtime checks the actual execution. A `CLIENT-50` notice names an
  event binding that the browser cannot predict, so the page shows the result
  only when the server answers. The pattern can
  [show a pending action](../common/patterns/compiled.md#show-a-pending-action)
  until then, and the notice remains. A `VIEW-11` notice names a read that
  scans or searches a collection. A `PLAN-104` notice says which values and
  grants a guest receives. A `stored-rows` notice names a field or list that
  now has `CurrentPrincipal` among its readers. On a read, that is the person
  who reads. A new write also stores the readers bound to the writer
  (LABEL-130). Changing the declaration leaves earlier rows with their
  stored labels. A replay can return the recorded installation
  without compiling again or repeating the notices.
- Both commands write JSON to stdout. A revision mismatch returns class
  `guard` (exit 26) with the installed `revision` when present. An unknown
  revision returns the same class and status without one. An upgrade
  that fails compatibility checks or requires a migration returns class
  `incompatible` (exit 4). This includes a malformed stored binding or a
  candidate that drops a bound row reference, changes its type, or requires
  writes through a read-only link. In both cases the installed source and local
  lock stay unchanged. Use `--json` to omit the additional refusal summary
  on stderr.
- An update can add a stored column with a literal default, such as
  `note: Default<string, "">`, to a populated record table. The column can be
  confidential. The store reads
  that default without rewriting existing rows or crediting a writer.
  Changing the default later leaves those values intact. This applies to
  plain scalar columns with inline values when the update only adds
  columns to that table. A default needing a separate blob, or a field that
  only certain writers may write, requires migration for existing rows.
- An update keeps the search index of a `searchText` call that searches the
  same stored fields of the same collection in the same order. The server
  builds the index again when someone next opens or writes to the pattern if
  the update changes those fields, if a release rewrites the rows into another
  schema, or if the server's index format changed. That takes longer for a
  large collection. SEARCH-17 lists every condition.
- A successful update can replace the handlers and paired controls
  authorized to modify existing fields or collections. Look for
  `ReauthorizedWriters` in the `check` report. It shows the target and
  both declarations.
  A direct save or explicit `apply` uses the owner's current update
  authority, which can be delegated. A qualifying automatic release uses
  the issuer's authority under the active automatic follow for that
  lineage. An owner can set it directly or through a standing follow.
  Opening the space can trigger a release check
  without giving the visitor any update rights. This changes no stored
  value, read permission or required integrity floor. An action on the
  installed plan still needs its own evidence.
- An installation with a handler-only trusted gesture can supply the
  schema of an existing field. The plan cannot run until upgraded. Use a
  runtime that supports both paired controls and writer reauthorization.
  On a checkpointed backup, run
  `deno task inspect summary <db> --json` in `runtime/state-inspector/`.
  Check `revisions[].execution` for the affected lineage and the hash of
  any rejected dependency. For a directly managed lineage with a retained
  lock, preview and save the successor with that lock and current revision.
  An active follow takes a verified release under its update settings.
  A new local lock cannot recover a missing installation lock. Check a
  fresh backup after the update.
  The comparison reads saved imports as schemas. Every executable in
  the successor must pass current verification.
- A scalar field whose lock reserves a separate `:uiContract` keeps that
  condition when its writer changes. Preserve its action, surface and
  ordered integrity requirements. Changing them can produce
  `LoosenedIntegrity`. Neither `--rename` nor `--retire` converts the
  reservation into a paired writer. A different contract needs a new
  field or lineage and an explicit decision about existing values.
- To return a pattern to its earlier source, save the earlier modules with
  the present lock and `--update-lock`. The save takes the next revision and
  keeps every row. It is checked like any other update. Rows keep their
  present values. Use `undo` or `recover` to change them back. Take the
  modules from version control. An earlier plan is available from `cf source`
  only while a visible instance runs it. Reverse a `--rename` with another
  one. A name that only the later version had is retired, and declaring it
  again gives it a new identifier and no earlier values.
- When an update removes and adds names in the same section, `PLAN-11`
  lists the missing and added names. Use the exact section and names
  printed, including any prefixes. Sections are `relations`,
  `fields/<relation ID>`, `derivedSites`, `handlers`, `views`, `templates`,
  `exports` and `policies`. Both `save` and `check` accept repeated
  `--rename SECTION:OLD=NEW` to keep the old ID or `--retire SECTION:NAME`
  to reserve it permanently and give the new declaration a fresh ID.
  Each decision needs an existing `--lock FILE`, `--update-lock` and a
  server offering `lock-edits`. Apply the decisions once before starting
  `--watch`. The server still checks upgrade compatibility.
  A decision about a request in `relations` also applies to its site,
  handlers, view, export and policy. A decision about an `interface:` name in
  `exports`, which stands for the type of an `InstanceRef` or another contract,
  also applies to the contract's verbs and policies. An update never asks for
  such a decision.

  For example, if `principal` replaces `profile` with a different meaning,
  preview and commit the retirement with the same flags. Substitute the
  relation ID from your own diagnostic.

  ```sh
  cf check "$space" main.tsx --lock poll.lock --update-lock --retire fields/4252057499:profile
  cf save "$space" main.tsx --lock poll.lock --update-lock --retire fields/4252057499:profile
  ```

  For a change in spelling that preserves the field's identity, use
  `--rename fields/4252057499:profile=principal` instead. Combine decisions
  in one command when the same upgrade also drops a field. For example,
  to keep the ID of `profile` and reserve the ID of `alias`, pass both
  `--rename fields/4252057499:profile=principal` and
  `--retire fields/4252057499:alias` to each command. A successful
  `check` leaves the lock on disk untouched.
  For a FabriChat room whose lock names `entry#select` and both
  `region/27` templates, preserve the selection handler's ID and retire
  the two removed regions. Use the room's lock and the revision that
  `cf source` printed with the room's source. The example assumes
  revision 1.
  Confirm that `check` shows `Post` and `Obliterate` for the message
  author and display name. Use these decisions only when they match
  the names in the lock and the diagnostic.

  ```sh
  revision=1
  cf check "$space" patterns/system/fabrichat/main.tsx --root patterns/system \
    --lock room.lock --update-lock --revision "$revision" \
    --rename 'handlers:entry#select=fabrichat/rows.tsx#select' \
    --retire 'templates:entry#FabriChat.[UI]/region/27/0' \
    --retire 'templates:entry#FabriChat.[UI]/region/27/1'
  cf save "$space" patterns/system/fabrichat/main.tsx --root patterns/system \
    --lock room.lock --update-lock --revision "$revision" \
    --rename 'handlers:entry#select=fabrichat/rows.tsx#select' \
    --retire 'templates:entry#FabriChat.[UI]/region/27/0' \
    --retire 'templates:entry#FabriChat.[UI]/region/27/1'
  ```
- `source SPACE PLAN_HASH` fetches the entry, modules, lock, compiler
  version, lineage revision and debug section (`debug`, in hexadecimal when
  present). Readers and writers in their own unrestricted sessions can fetch
  a pattern with an instance they can see. An owner can also fetch an unused
  pattern. No subscription is needed. An agent acting for a member or a
  session with a read bound cannot read source. A readable plan without
  source returns `no-source`.
- `lineages SPACE` and `instances SPACE` read the two catalogs.
  `instantiate SPACE LINEAGE [--bindings JSON] [--root]` creates an instance
  with optional input bindings keyed by decimal input ID or by input name.
  Resolving names requires access to the saved source lock. Use numeric IDs
  when the lock is unavailable. Array inputs take JSON arrays of the declared
  element type. For example, a `Principal[]` role takes an array of principal
  DID strings. To replace a collection's starting rows, supply an array of
  records keyed by the decimal field IDs in the saved lock. For example,
  `--bindings '{"books":[{"5":"Dawn"}]}'` supplies a book whose title field
  has ID 5. For an empty collection, pass `[]`. For
  example, FabriChat accepts `--bindings '{"attachments":[]}'` or, when its
  lock assigns that input ID 1807219663, `--bindings '{"1807219663":[]}'`.
  An `InstanceRef` input takes the full instance address returned by
  `instantiate`. For example, pass `--bindings "$(jq -nc --arg board "$board" '{board:$board}')"`
  to bind a board in this space or another space on the same server. The
  server checks the caller's access and the declared interface. An optional
  reference can be left out and bound later. A text input keeps the same
  string as text. `--root` makes the new instance the root.
- `set-root SPACE INSTANCE` lets an owner designate an existing top-level
  instance on the main line. The instance must match the lineage signed
  with `create --root LINEAGE`. A space can make its root only once, even
  if the owner removes it. A space created without a root lineage uses
  explicit instance addresses. Open the `instance` returned by
  `instantiate`, or select one from `instances SPACE`.
- `bind SPACE INSTANCE INPUT VALUE` sets one input to a scalar or array.
  For an instance input, pass the numeric input ID from the lock and a
  JSON string, as in `cf bind "$space" "$app" "$input" "$(jq -n --arg ref "$board" '$ref')"`.
  If the replacement fails validation, the original binding stays in place.
  Use `{"int":7}` for an integer binding and the
  [number and text encodings](#read-and-call) for negative zero, NaN,
  infinities or unpaired surrogates. `remove SPACE INSTANCE` removes an instance.
  `forget SPACE LINEAGE` forgets an unused lineage.
- `runtime-updates SPACE LINEAGE never-relax` states, as an owner, that no
  update of the runtime loosens a pattern, for example a label or who may
  write. A save is then refused if it keeps something that only a newer
  compiler loosened. Where the server cannot compare the installed source,
  it checks only the labels of stored rows and reports that limit in the save.
  If a compile needed for the verdict times out, retry the save.
  The statement does not hold back a release that a follow
  installs, because that is the publisher's update. `allow` withdraws the
  statement. It leaves a statement in the pattern's source as it is. `lineages`
  shows the statement in the column `neverRelax`. Readers can see the active
  statements in `~space/runtimeUpdateStatements`.
- `delete SPACE` requests reviewed deletion of the space.

## Releases and following

These commands require a deployment that exposes the
[release and follow interface](../specs/compiled-row-runtime/25-releases-and-following.md).
A missing export returns `not-found`.

### Publish from the source space

Saving a pattern leaves it unpublished. An owner signs each publication
statement with the session key. The chain may contain only `represents`
links. Only the current publisher can append another statement.

- `publish SPACE LINEAGE [--audience members|everyone] [--base N]
  [--offer-source]` prints the change in reach to stderr before sending
  the running compile's signed hashes. Set the audience on the first
  release only. `members` requires at least reader access in the source.
  The base is the lowest release number that can upgrade in one event
  (default 0). Use `--offer-source` to include the bundle. A published
  lineage cannot be forgotten.
- `retract SPACE LINEAGE NUMBER [--reason TEXT]` prevents new installations
  of that release. Existing installations keep running.
- `deprecate SPACE LINEAGE --note TEXT [--replacement-source SPACE
  --replacement-lineage LINEAGE [--replacement-map JSON]]` signs a note
  and optionally points to another lineage. A map also names the
  replacement publisher DID and release number. Each pair of `verbs` maps an
  old verb ID to a new one, for delegations that name the verb. For example, use
  `{"publisher":"DID","number":2,"verbs":[[5,7]]}` with the replacement's
  DID. A service needs no pair, because a pattern finds it by its name. A map
  can still hold pairs of `sinks`, and they have no effect.
- `hand-over SPACE LINEAGE SUCCESSOR_DID` names the next publisher.
  Existing follows suspend on a publisher change.
- `publications SPACE` lists publication heads for owners.
  `releases SPACE LINEAGE` reads signed statements and their commit times
  as a member of the audience. For a public release outside your spaces,
  supply the source's canonical `space_instance` address in place of
  `SPACE` to query the audience view directly.

### Follow in the destination space

An owner can record a follow from a terminal, a pipe or a session acting
for the owner with the owner role and the verb in scope. These commands
require no gesture or confirmation. The CLI prints the terms to stderr
before sending a follow. With `auto`, later releases install whole after
the hold with no owner present. With `review`, an owner runs `apply`.
The follow continues after its issuer leaves. The source server learns
which server reads a publication and, for members-only publications,
which principal reads it.

- `follow SPACE LINEAGE --source SPACE --publisher DID --mode auto|review
  --hold-ms N [--keep-source]` records or replaces the lineage's follow.
  The hold is in milliseconds. Keeping source copies offered bundles.
  While the follow is active, use `check` for a preview or withdraw the
  follow before saving.
- `follow SPACE --standing --mode auto|review --hold-ms N [--keep-source]`
  covers every pattern brought in by reference with a publication the
  issuer can read, including existing references without a follow.
- `unfollow SPACE LINEAGE` withdraws one follow and makes the caller the
  installer of its rules. `unfollow SPACE --standing` ends the standing
  follow and leaves individual follows in place.
- `apply SPACE LINEAGE NUMBER` requests an immediate upgrade as the
  calling owner. Use a fresh event ID to try again after a refusal.
  `apply SPACE LINEAGE --deprecation DIGEST` selects a signed replacement
  map by its 32-byte statement digest in hex.
- `follows SPACE` lists active and ended follows, their issuers, installed
  numbers and signed upgrade records with changes in reach.
- `wake-followers SOURCE_SPACE LINEAGE` uses a direct operator key to
  request a wake on the selected deployment. It sends a signed HTTP
  POST to `/operator/wake-followers` without opening a space session.
  The command waits up to four minutes for the destinations to finish,
  including any migrations. `woken` counts the spaces that looked for a
  release, and `states` counts the followers on this server in each state.
  The status is `committed`, with exit status 0, only if every follower is
  `current`. Otherwise it is `incomplete`, with exit status 15. Beside the
  states that `follows` shows, a follower can be `unfinished`, because its
  refresh failed or the wait ended first, or `closed`, because the server
  could not open the space. A migration that has started continues after
  the command returns. Run the command again to wake the followers that it
  did not reach and to learn how the others ended. The wake itself grants
  no upgrade authority. Each space uses its own follow.

### When a release changes a created pattern

A handler can create instances of another pattern in the same source, for
example the cards of a board. A release installs the new board. It does not move
the cards that the board has already created. If the release added a field to the
card's pattern or changed the type of one, the board can create no other card in
that space. The event is refused with `unsupported`. Existing cards keep their
version and their data.

An owner repairs this with a save. A followed lineage refuses a save, so stop
following first with `unfollow`. `cf source` prints the lock, the revision and
the released modules if the release offers its source and the follow has
`--keep-source`. Save one of these with that lock, `--update-lock` and
`--revision`:

- The released source as it is, if the existing cards can take it, for example
  because the new field has a default. The save moves them.
- The modules from before the release, if the cards cannot take it, for example
  because a field has another type. `cf source` serves only the present bundle,
  so take them from the publisher or from version control.
- The released source with another name for the card's pattern. Retire the old
  names with `--retire`. Existing cards keep their version, and the board creates
  new ones from the renamed pattern.

The space takes no later release until an owner follows again.

## Share through the pattern index

The pattern index lists patterns people share anonymously, under a
pseudonym per lineage. These commands talk to it over HTTPS. Each request
that acts as the selected key carries CF1 first-party request headers; the
enrollment-status lookup is unsigned. They open
no space session. `--index URL` or `CF_INDEX_URL` selects another index.

- `index enroll [--no-open]` prints the key's DID and the index's enroll
  URL for it, and opens the URL unless the key is enrolled already. Signing
  in there with Google adds the key to the person's membership.
- `index search QUERY [--limit N]` prints the index's matches.
- `index take REF DIR` writes a shared version's files into a new or empty
  directory, without its lock. `REF` is a pseudonym, `PSEUDONYM@NUMBER` or a
  link. The copy's first `save` starts a new lineage.
- `index read REF [--into DIR]` prints a shared version's files: text
  files as text, and other files as base64 under `assets`.

`take` and `read` refuse files whose bundle identity differs from the one
the index names. The identity covers the lock's hash, so the check needs
the lock, which the index returns only to its owner, or the `lockHash` the
index may send in its place.
- `index share ENTRY --lock FILE --description TEXT [--root DIR]
  [--name TEXT] [--tag TAG] [--channel beta|stable] [--parent
  PSEUDONYM@NUMBER] [--brand ID]` shares one bundle: the entry, its
  imports and guest files, and the lock a `save` wrote, which names the
  lineage. An index admin shares for a brand with `--brand`.
- `index parents [DIR]` lists the versions recorded for a bundle directory.

Where a shared pattern came from is recorded by default. `take` and `read`
record the version they fetch, as `PSEUDONYM@NUMBER`, in a provenance log against the bundle
directory it feeds into: the directory `take` writes, or `read`'s `--into`,
by default the current directory. `share` sends every version recorded for
its bundle root as the shared version's `parents`, with any `--parent`
added. A recorded version of the shared lineage itself is never sent as its
parent; a `--parent` is sent as given. The log
is `~/.cf/index/provenance.json`, or `--provenance FILE` or
`CF_INDEX_PROVENANCE`.

## Read and call

The native client uses JSON numbers for finite values except negative
zero. It preserves negative zero, NaN and infinities with
[`SpecialNumber@1`](../../base/data-model/src/codec-json/SpecialNumberCodec.ts).
For example, a negative zero in a read or receipt appears as
`{"/SpecialNumber@1":"-0"}`. Use the same object in a number argument or
binding. Its only field takes one of `"-0"`, `"NaN"`, `"+Infinity"` or
`"-Infinity"`.

For an `int` argument, use a JSON integer. The native client preserves
all signed 64-bit integers. When passing a result back through JavaScript,
use a parser that preserves integers outside the safe range of `Number`.
For `bytes`, use a hex string such as `"0080ff"` or `""` for empty bytes.
On the main line, use a row address from a read or creation receipt in
the same space for a row reference.

A field of type `string | null` prints as `{"tag":0,"value":null}` when it holds
`null`, and as `{"tag":1,"value":"milk"}` when it holds text. With `--named` it
prints as `null` or `"milk"`. An argument of such a type takes either `null` or
the plain value.

Use JSON strings for text. If the text contains an unpaired UTF-16
surrogate, use `{"utf16":[55296,97]}` for a lone high surrogate followed
by `a`, for example. The array holds every code unit of the string as an
integer from 0 through 65535. The client accepts this form only when a
surrogate is unpaired and uses it in replies so that the original text
can be sent back unchanged. The Rust client returns such text as
`TypedValue::Utf16` and other text as `TypedValue::Text`.

- `resolve ADDRESS` prints the canonical target and kind.
  `describe ADDRESS` lists visible exports, types and requirements for an
  instance. Its `indexes` array pairs each indexed window or equality filter
  with the query expression, relation and index IDs, and ordered key columns.
  Expressions that share an index have separate entries. Parameters and
  constants appear by ID so the description reveals no filter values.
- `read VIEW` requests one window. `follow VIEW` keeps the session open,
  renews its lease and prints the first window and subsequent deltas until
  interrupted or disconnected. Both accept `--count N` (default 100 or the
  server limit if smaller), `--after HEX_ROW_ID`, `--projection ID,ID`
  for numeric field IDs and `--parameters HEX` for encoded view parameters.
  View replies, including catalog reads and invitation previews, carry the
  position, released row and reference addresses in `rows`, and hex ABI
  bytes in `projection`, `identifiers` and `labels`. `more` says whether the
  view has rows after the window, which `--after` with the last row's ID
  reads. If the view no longer has that row for you, the read is refused. Then
  use an earlier row of those that you have, or leave `--after` out, and skip
  the rows that come again. The `edits` array gives
  each row's canonical `address`, `view`, `slot`, and operation (`op`).
  A `place` sets the row's index in `at`, and a `remove` drops the row.
  An `update` carries decoded `fields` keyed by numeric field ID and a
  `removed` list of field IDs. References appear as canonical addresses.
  A delta contains only changes. Use `describe` to look up field names.
  A field whose computation failed is `null` in `fields`, and `unavailable`
  gives its reason, as in `{"4":"error"}`.
  Add `--named` to `read` or `follow` to use declared names in `fields`,
  nested records, `removed` and `unavailable`, and to print string literal unions such
  as `"open"` by name. A tagged record prints as an object with its case
  name, such as `{"closed":{"by":"Ada"}}`, which is the form `call` takes.
  Undescribed fields keep their IDs. If nested
  names would put the combined description over the frame limit, the
  server uses numeric nested fields for that description. This changes
  only the decoded edits. Projection requests still take numeric IDs
  and the hex bytes keep their ABI encoding. Omit the flag for scripts
  that use field IDs and enum ordinals.
  For a described `[UI]` view, `cf read "$app/%5BUI%5D"` returns the
  outer view's rows. Nested windows participate in projection checks. The
  reply excludes the browser template, handlers and nested window data.
  Open the instance address in a browser to interact with the UI.
- `cf session` shares a signed connection across concurrent requests. Send
  one JSON object per line on stdin with an `op` and a positive integer `id`.
  Increase the ID for each new request. `cancel` reuses the ID of the follow it stops.
  Each output line contains that `id` and a `reply` in
  the corresponding command's JSON format. Replies can interleave.
  - `read` and `follow` take an `address` and optional `parameters`, `count`
    and `after` as for `read`. Set `"named":true` for named edits. For example,
    `{"id":1,"op":"follow","address":"VIEW"}` starts a stream. Substitute
    a view address for `VIEW`. Send `{"id":1,"op":"cancel"}` to stop it.
    Ignore any replies already in flight for that ID.
    With `"labeled":true`, each `update` edit also has its `row_label` and
    `field_labels`, and `view_labels` lists the labels of whole views. Labels
    and names cannot be combined. `"compact":true` leaves out the hex
    `projection`, `identifiers` and `labels`. Every window has the `plan_hash`
    of the plan that numbers its fields.
    A follow beyond the 48th uses a further session on the same connection. A
    later request cannot use the row IDs that such a follow receives. Use the
    row's full address.
  - `resolve` and `describe` take an `address`. `read_row` reads the row at an
    `address` that this connection has received. `lineage` and `initial_release`
    take a `space` and a `lineage`: the first returns the installed plan and
    revision, and the second checks the whole publication history and returns
    the `publisher` with the `number` of the newest release that a new
    installation can use. The `number` is `null` if there is none. `source`
    takes a `space` and a `plan_hash`. `preview` takes an `address`, an
    `invitation` and an optional hex `secret`.
  - `call` takes an `address`, an `args` record and an explicit hex event
    ID in `event`. A request requiring interactive consent is declined.
  - `create` takes optional `home` and `root`, `save` takes a `space`, an
    `entry`, `modules` by path, and optional `lock`, `revision`, `update_lock`
    and `edits`, `set_root` takes a `space` and an `instance`, and `redeem`
    takes an `address`, an `invitation` and an optional `secret`. Each takes an
    `event`. A save without a `revision` requires a new lineage. With
    `"check":true` nothing is installed, and no `event` is needed. `edits`
    renames or gives up names of the lock, as `--rename` and `--retire` do, and
    needs `"update_lock":true`:
    `[{"section":"SECTION","name":"OLD","rename_to":"NEW"}]`, with `null` as the
    new name to give up the old one.
  - `outcome` takes the same `event` to look up a journaled result, and `replay`
    sends the journaled request again. `probe` looks up a result without
    recording it here. `pending` lists the events with no recorded result, and
    `clear` deletes the entry of a settled `event`. With `"labeled":true`,
    `call`, `call_reviewed`, `redeem`, `outcome`, `replay` and `probe` also return
    `result_references`.
  - `retire` gives up a `call`, `redeem` or `save` that the server never recorded,
    given its `event`. If the server
    has a result, or its history no longer reaches back that far, the reply says
    so and the entry stays. Otherwise the session holds the entry and writes a
    `question`, described below. Record what you need, then answer it. The
    session deletes the entry. Do not send the event from another process
    meanwhile. Within one session, a second request that would send it is refused.
  - `bundle` takes an `entry` path and an optional `root`, and returns the
    `entry` and `modules` for `save`. It does not contact the server.
  - `next_lock` takes an `entry`, `modules`, a `lock` and optional `edits`, and
    returns the `lock` that a `save` with `update_lock` would give. The session
    compiles the source itself and does not contact the server. Compare the two
    locks to find the stored data that the save would delete. A lock from an
    earlier compiler can number requests, children and other sites by their
    order, as in `/request/0`. The server names those from the installed source
    before it compiles a save. `next_lock` does not have that source and refuses
    such a lock with the status `usage`, although the save can succeed.
  - A line with `"failed":true` reports that the request produced no result. For
    a write, `journaled` says whether the server may have received it. When it is
    `true`, look up the `event` with `outcome` before you retry. When it is
    `false`, nothing was sent. `journal` is `used`, `unknown` or `pending` when
    the journal refused the event ID. `connected` says whether the session
    still has its connection, which means that only this request failed.
  - A `question` has a `kind`, a `challenge` and `terms`. Answer it with
    `{"id":ID,"op":"answer","challenge":"CHALLENGE","confirmed":true}`, using the
    ID of the request. Any other answer declines, and so does closing stdin.
  - `connect` returns the `principal` and `deployment` of the connection, or the
    status `unreachable` once it is lost. A session that cannot connect ends
    without replying, so a reply shows that later requests can be sent. With
    `--recover`, `connect` opens a connection, as described below.
  - Closing stdin or sending a malformed line or invalid request ID ends
    subscriptions and drains outstanding requests before exit.
    If the connection fails, start a new session, reopen views and check
    outstanding event IDs with `outcome` before retrying a write.
  - `cf session --recover` replaces a lost connection instead. It requires a
    pinned deployment. It starts without a connection and writes a line with ID 0
    and the status `ready`. `connect` opens a new connection, and every follow
    is interrupted and continues there. With `"keep":true`, it uses the connection
    that the session has, and opens one only if there is none. Use it to learn
    whom the session acts as. Each connection reads the key and delegation files
    again.
    After a loss, the session makes one attempt to connect if there is a follow
    to reopen or a request to run again. If that fails, or nothing needs the
    connection, it waits for the next request or `connect`. It does not retry on
    a timer.
    A read that was cut off runs once more, and so does a write that was not
    journaled. `call_reviewed`, `read_row` and `replay` do not. A follow sends the status
    `interrupted`, then a new first window when the connection is back. The same
    happens when the host reads so slowly that a follow misses changes, when the
    server is `busy`, and when `cf` cannot decode a window. The `error` of the
    `interrupted` line has `connected`, as a failed line does.
    When a pattern is updated, a follow of its view continues with a new first
    window, whose `plan_hash` is the new plan's. A line with `"failed":true` ends
    the follow. Its `error` says why, for example that the server refuses the view
    or no longer has it.
  - `cf session --relay-review` adds `call_reviewed`, for an action that needs a
    person's decision, such as granting access to a space. It takes the fields of
    `call` and a `surface`, `native` or `terminal`. The session writes a
    `question` whose `terms` are the exact action. Show them to the person
    outside any pattern's web view and answer by `confirm_by_ms`. If confirmed,
    the signed act expires at `expires_at_ms`, one day after `created_at_ms`.
    All three times are Unix milliseconds. The server
    cannot check that a person decided. The evidence it receives states that they
    did, so use this flag only in a program that you trust with the key. One
    review is open at a time, and `call` still declines.
- `call VERB [JSON]` sends an argument record, defaulting to `{}`. Match
  the field names or numeric IDs from `describe`. For example, for a verb
  whose text field has ID 1, use `cf call "$app/add" '{"1":"milk"}'`.
  Names also work inside arrays of records when the installed plan
  describes them. For example, file a topic with
  `cf call "$board/file" '{"rows":[{"author":"Ada","title":"Lunch","body":"Where?","continuation":[]}]}'`.
  Supply each field once. A name and its ID in the same record are
  duplicate arguments. A declared numeric name takes precedence over a
  different field's ID.
  Decimals use `{"coefficient":125,"scale":2}`. On the
  main line, pass a full same-space row address from a view or creation
  receipt for a row reference. This works both for top-level fields and
  for references nested in records and arrays. The directory resolves
  the address against the handler's declared row type. Clients with a previously
  delivered row ID and its numeric relation can also pass an object with
  `relation` and `address`. An instance field takes an address string. Use a full instance
  address on this deployment, a space address for its designated root, or
  a local `cfrow1:` ID or 64 hex digits. For example,
  Loom's `addPanel` takes a `piece` address and a separate `label`. The
  instance can have any exports. The caller must be able to read the piece.
  Each entry in `panels` includes the piece reference. Other viewers need
  their own access to open it, which the `open` field reports. Across spaces,
  an export carries the source space's reader restrictions. A handler that
  branches on a private export cannot write the result to a public row.
  A sender can call an admitted verb using its full instance ID even when
  the target cannot be resolved by name.
  Each call starts with the session defaults. Draft resets stay
  local to that call. The response includes `client_event_id` and `outcome_target`.

## Agent requests

A pattern can ask your harness for a run. The space that asked holds the
prompt, progress and result in its outbox. The request waits up to a day for
your harness. A failed run records its reason.

- `cf agent ls` lists your requests in the spaces of this server that your
  session covers. Each has an `id`, a `queue` (the address of the space
  instance) and a `status` of `pending`, `claimed`, `completed` or `canceled`.
  An expired request counts as canceled. A label can hide the status.
- `cf agent show ID` adds the prompt, claimant, lease, progress and result.
- `cf agent cancel ID` stops a waiting or running request. A worker stops
  when it reads the change. Of a cancellation and an answer, the first to
  commit stands. An ended request refuses cancellation (exit 26).
- `cf agent remove ID` deletes the prompt, progress and result once the pattern
  has received its answer. Cancel an active request first.

Pass `--queue SPACE` to any of them to use a single space, for example when
your session does not cover your home. Both `cancel` and `remove` print the
receipt with a `request` object that gives the status afterwards, `removed`
once the row is gone. An unknown request returns `not-found` (exit 11).

A session acting for you has your requests within the spaces and read bound
of its delegation. It can cancel or remove one if the delegation names
`cancel-request` or `remove-request` respectively. The server gives the same
refusal for a missing verb as for a missing request. Another member, even an
owner of the space, has only their own requests.

## Complete commands in a shell

`cf completion SHELL` prints a script that completes cf's commands and flags,
values from a fixed list such as roles, and file paths. `SHELL` is `bash`,
`zsh`, `fish`, `elvish` or `powershell`. The command needs no key or server.
For zsh, add this line to `~/.zshrc` after the line that runs `compinit`:

```sh
eval "$(cf completion zsh)"
```

For bash, add `eval "$(cf completion bash)"` to `~/.bashrc`. For fish, add
`cf completion fish | source` to `~/.config/fish/config.fish`.

The script lists the commands of the `cf` that printed it. Start a new shell
to pick up later changes. The script does not look up values that a
deployment holds, such as spaces, instances and lineages.

The `bin/cf` wrapper never builds for this command, so that a new shell does
not wait for Cargo. It uses the binary that is already built in the nearest
checkout, even a stale one. If there is none, the installed wrapper uses the
one in its default checkout. If neither checkout has a binary, the command
prints a message to stderr and exits with status 1.

## Recover a lost reply

`--event-id HEX` selects a fresh 32-byte ID for a write. By default the
client generates one. Before sending a mutation the client saves its ID,
target, verb, arguments, timestamp and exact request under `--journal-dir DIR`,
`CF_JOURNAL` or `$HOME/.cf/journal`. Protect this directory. It can
contain source, results, invitation secrets and signed evidence in plaintext.
A receipt is stored separately. On a transport error the client can reconnect
and retry once within the server's retry window. It does so too when the server
announces a restart and states a time to wait, when the session expires, and
when the server refuses the new connection as `unavailable`. It then waits at
least as long as the server asks. It returns the error at once if that wait
would end more than 30 seconds after the write began.

- `journal [--pending]` lists local events and any receipts. Network commands
  warn about entries without receipts.
- `outcome ID` queries a journaled verb as the same principal. Without a local
  entry use `outcome ID --space SPACE --target HEX` with the original
  `outcome_target`. An admitted event can still settle. `not-recorded` may
  mean the server trimmed the record.
- `replay ID` resends the journaled request to the same deployment within
  its retry window. Use this for a lost reply to `create` or to a `save` with
  `--first` too. For any other lost `save` reply repeat the `save` without
  `--event-id`, which also writes the lock.
  A committed call can still return its receipt after you lose access to
  an instance passed as an argument. A new event ID would request a separate
  action.

## History

`history SPACE` reads space history. `branches SPACE` lists branches.
`branch SPACE POSITION` creates one at a numeric history position and
returns its `branch` number. `merge SPACE N` merges it and `discard SPACE N`
drops it. `undo SPACE EVENT_ID [--sender DID]` targets an event.
`recover SPACE POSITION` lets an owner restore state at a history position without a review prompt.
Searches match the restored rows after either command. After `recover`, the
server rebuilds a pattern's search indexes when someone next opens or writes
to it, which takes longer for a large collection.

## Reviewed pattern actions

The protected field names the required action and surface. A verified
template declares the same pair with `data-ui-action` and `data-ui-pattern`
and states the ordered `data-ui-event-integrity`. The shell signs a person's
activation of the matching control directly. The browser cancels a pending
pointer or Space press if the mounted control, owning row, disclosed values,
labels or provenance change. After reconnecting, the browser waits for
the server to confirm the view before accepting a new activation. A fresh
press then works directly. A separate shell decision, such as granting
space access, still requires its own confirmation.

The verified template declares the control and binds its inputs. A signed
gesture gives no space permissions or authority to release private data.

For example, a reviewer can approve a private order for the same team.
Copying it to a public field also requires authority to widen its audience.
See [Review a saved copy](../common/patterns/compiled.md#review-a-saved-copy)
for the authoring limits and the checks to run.

Calling an exported verb with `cf call` cannot supply a mounted control's
gesture. Calls from other instances and rules that run when a member joins
also carry no gesture. The installed plan must admit the caller and the
handler for that event. The runtime checks each write against the field's
policy. A call can take a branch that leaves a protected field alone, but it
cannot supply the press needed to write that field. If a rule for new members
fails, the person still joins and the space records the refused event.

The shell asks for a signed decision on a proposal in Home. The server
recognizes those decisions in each supplied release of the `Proposals`
pattern. A handler and an exported verb can share a number. A review nonce
is valid only for the kind that issued it.

### Surveying trust decisions

Start with the controls under `patterns/` that implement a protected
write. Each row below describes a question for an independent reviewer.
The names are author-chosen and can recur in unrelated plans. Review the
plan hash, template hash, action node, handler and disclosure bindings
together when checking a particular use.

| Controls | Actions | What would an independent verifier need to establish? |
| --- | --- | --- |
| FabriChat room and thread | `Post`, `Edit`, `Delete`, `Obliterate`, `React`, `RenameRoom`, `RenameThread` | Which room, author, message and attachment does the control affect? Does removal keep the byline or clear it? |
| FabriChat manager | `PrepareRoom` | Does the proposal name the intended conversation? Space creation and grants have their own shell decisions. |
| Lobby | `LeaveLobby`, `RemoveParticipant`, `ToggleAdmin`, `SetAdminPolicy`, `ReopenLobby` | Who gains or loses membership or administrative rights? Is the effect on existing members visible? |
| Save, draft, review and publish surfaces, Authorized Save and Staged Publish | `TrustedSaveTitle`, `TrustedSaveDraft`, `TrustedReviewSnapshot`, `TrustedPublishSnapshot` | Is the released snapshot the one reviewed, with evidence for the earlier stages? |
| Audience, conversation, forwarding, recipient and sharing surfaces | `TrustedPrepareAudiencePublish`, `TrustedPublishAudiencePost`, `TrustedConversationSend`, `TrustedPrepareForward`, `TrustedForwardNote`, `TrustedConfirmRecipientRelease`, `TrustedSaveSharePolicy` | Which people can receive which content, and does the recipient see more than the preview? |
| Direct command and long-running job surfaces | `TrustedCaptureDirectCommand`, `TrustedPrepareResearchBrief`, `TrustedAuthorizeResearchSend`, `TrustedAuthorizeLongRunningJob`, `TrustedCancelLongRunningJob` | What work is authorized, for how long, and which gesture permits sending the result? |
| Disclaimer, fact check, provenance, redaction, safe link and song identification surfaces | `TrustedAcknowledgeDisclaimer`, `TrustedApproveFactCheckGate`, `TrustedReviewProvenance`, `TrustedReleaseRedactedContent`, `TrustedPrepareSafeLink`, `TrustedReleaseSafeLink`, `TrustedRecordSongId` | Which displayed material and transformation justify each requested certification? |

For a new survey, follow each `data-ui-action` to its writer contract.
A name on its own can also be ordinary metadata. Home's `SetDefaultProfile`
uses an owner check and has no trusted-action write. Conversely, Authorized
Save's host shortcut binds the protected handler without a declaration.
It cannot supply evidence.

## Membership and sharing

For a reviewed membership action the client displays the principal, target,
exact terms and confirmation deadline. It uses the session's render validity
interval for that deadline. After you type `yes`, the client signs the act
with the same terms, valid for one day from that moment. Standard
input must be a terminal. Use `--confirm-stdin` to confirm there when
standard error is redirected. Piped input, a declined review or an expired
confirmation prevents submission.

- `members SPACE` lists members. `grant SPACE SUBJECT ROLE` and
  `revoke SPACE SUBJECT` require review. A subject is a principal DID or
  `everyone`. Roles are `sender`, `reader`, `writer` and `owner`, subject to
  server policy. `leave SPACE` ends the caller's membership.
- `invite SPACE ROLE --expires MS [--uses N] [--note TEXT] [--space-name TEXT]
  [--inviter-name TEXT] [--addressee DID] [--secret HEX]` requests a reviewed
  invitation. The optional names are your claims, each limited to 200 Unicode
  scalar values. Check both in the review. Use an absolute Unix time
  in milliseconds and a reader, writer, or owner role. The default is one use.
  Prefer an addressee where possible. Command-line secrets can appear in
  shell history. `withdraw SPACE ID` withdraws the invitation.
- `preview SPACE_INSTANCE ID [--secret HEX] [--text | --json]` reads an
  invitation as an authenticated recipient. The default JSON reply includes a
  `preview` object with the issuer DID, role, expiry in Unix milliseconds, note
  and any root lineage. Optional `space_name` and `inviter_name` are the
  issuer's claims. The server never fills them from space data. Use `--text`
  to read the same terms in the terminal.
  `redeem SPACE_INSTANCE ID [--secret HEX]` accepts it. Supply the issuer's
  canonical `space_instance` from `create` and `invitation` from `invite`.
  A recipient may lack permission to resolve `~space`.
- `name SPACE NAME ENTITY` assigns a name to a row address or hex ID.
  `unname SPACE NAME` removes it. `names SPACE` lists names.

## Verify signed records

These commands read standard input and need no key, server or connection. They
print a reply with the status `verified`, or a refusal of class `invalid`. They
do not decide whether to accept what was signed.

- `cf verify description AUTHORITY DEPLOYMENT` reads the JSON that a server
  returns at `/.well-known/cf-server`, up to 1 MiB. It checks that the
  deployment with that DID signed it for that host and port. The reply holds the
  `description` without its signature.
- `cf verify releases` reads a stream of JSON listings. A listing has a `space`,
  a `lineage`, a `publisher`, the hex statement in `release`, and any earlier
  statements in `history`, oldest first.
  Each statement must follow the one before it, and `publisher` must have signed
  the last. The delegations of every statement must hold now. The reply has a
  `listings` entry for each, with its `statements`. Each statement has its
  `delegations`, whose `scope` has the form that `--grant-scope` takes. If one
  listing does not verify, the command returns none.

## Delegation

`delegation issue HOME DID --out FILE [--expires MS] [--acts-for]
[--grant-scope JSON]` signs a link with the principal key and creates a
private binary file before asking the home space to record it. The link
names the server the command is connected to, and no other server accepts it
in a session. Issue one on each server that the key is to use. Expiry is
Unix time in milliseconds. The default kind is `represents` and the default
scope permits all. `--grant-scope` uses the same syntax as `--scope`.

For a new profile, use its key to create its home and run
`delegation issue HOME PERSON_DID --out FILE --no-expiry`. This signs a
profile control statement. The person can act as the profile with owner
scope over every space and verb, including further delegation, until
revocation. The statement names no server and holds on each. Revoke it at
the profile's home on every server that has one. Use the statement first in
the chain. The session acts only as the profile. Verify that the person can
open the profile, then discard the profile key. The command does not delete
your key file.

A device link requires `--expires`. An agent link, which `--acts-for`
selects, asks for 30 days without it. The server checks its lifetime limits
on each finite link, and each limit is 30 days by default. It refuses a link
that lasts longer than its limit. To accommodate clock skew, the command sets
`notBefore` one minute before issuance, rounded down to a whole second. This
margin counts toward the lifetime limit. Expiry must follow issuance.
`--no-expiry` excludes `--expires`, `--acts-for` and `--grant-scope`.

`delegation list HOME` reads up to 100 recorded links, and `more` says
whether there are others: `read HOME/~space/delegations` takes `--count` and
`--after`. `delegation revoke HOME ID_OR_DID`
signs a revocation for a link or delegate. The server then closes the
sessions that use the link and opens no new one with it. Run the command on
the server that the link names. A profile control statement names none, so
revoke it at the profile's home on every server that has one. Release
statements that the delegate signed before the revocation stay valid.

The command signs no link if the home space does not exist. If the home
space refuses to record the link, the command removes the file. If the link
would last too long, the first reply gives `budget` and the maximum lifetime
for that kind of delegation in milliseconds. A retry of the same event returns
`budget` without the limit. Set `--expires` to an earlier time.

If the command ends without an answer, for example because the connection
closed, the file stays. It can still authorize a session, so treat it as an
active delegation.

## Retiring an identity

`identity retire --confirm DID`, also written `id retire`, deletes the
spaces the home space lists that the principal owns and nobody else can
read, then the home space. `DID` must be the
principal's DID, which guards against retiring the wrong identity by
mistake. The command refuses `--scope` and `--delegation`: it runs only on
a session of the principal's own key. The terminal asks you to type `yes` for
each deletion, including that of the home space. Without a terminal the
command cannot confirm a deletion.

The command reads the home space's `spaces` and `profiles` lists, and the
principal's role in each space they name. For each space the principal
owns, the signed `delete` includes `onlyIfUnshared`. At commit the server
checks that no other subject has an entry of any role, that the space has
no publication, and that no invitation is active (SPACE-18). In the home space a `sender` entry does not count, since a
sender there only delivers to the person. The command keeps every other listed space: one shared with
another person, a public profile, a space with a publication, one the
principal does not own, and one on another server. It does not touch a
space the home space does not list.

The reply lists the deleted addresses, the home space last, names each
kept space with its reason, `read-by-others`, `not-owner` or `elsewhere`,
and lists the spaces that read as missing, such as one an earlier run
deleted:

```json
{
  "status": "retired",
  "deleted": ["cf://HOST/SPACE", "cf://HOST/HOME"],
  "kept": [{ "space": "cf://HOST/SHARED", "reason": "read-by-others" }],
  "missing": []
}
```

A run that fails part-way exits with the status of the failure and leaves
the home space, and running it again carries on. A run when the home space
reads as missing deletes nothing, names the home space in `missing`, and
succeeds.

## Exit status

| Code | Meaning |
| --- | --- |
| 0 | Committed, checked, retired, or successful read or local command |
| 1 | Failed pattern test, transport, protocol, closing or local error |
| 2 | Usage error or test compilation failure |
| 3 | Refused without a recognized class |
| 4 | Rejected, including server compilation errors |
| 5 | Undisclosed |
| 6 | Committed with result withheld |
| 7 | Busy, see `retry_after_ms` |
| 8 | Admitted or not recorded |
| 9 | Fault |
| 10 | Plan changed |
| 11 | Target or export not found |
| 12 | No source |
| 13 | Unknowable |
| 14 | Fresh gesture required |
| 15 | Incomplete: `wake-followers` left a follower that is not `current` |
| 16 | Uncertain: the deployment gave an answer that this `cf` does not know, and the event may have taken effect |
| 20–29 | Classified refusal, in order from 20 through 29, `invalid`, `not-found`, `expired`, `dependency`, `handler`, `label`, `guard`, `evidence`, `budget`, `unavailable` |
| 30–32 | Classified refusal, in order from 30 through 32, `role`, `session`, `unsupported`. The `detail` states the needed role, `ended` or `scope`, or what the server cannot do yet |
