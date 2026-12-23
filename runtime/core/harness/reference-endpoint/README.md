# Reference tool endpoint

Build one executable with
`cargo build --locked --release -p harness-reference-endpoint` from
`runtime/core`. Copy `harness-reference-endpoint` from the release directory to
a machine of the same platform. It contains the endpoint, the conformance
runner, the harness entry point the runner starts in its own process, the
scripted model gateway, and the two committed schema files. It needs no
checkout, compiler, model key, or running harness.

## Generate types

Run `harness-reference-endpoint schemas ./schemas` with a new directory name.
The command writes the
[committed bundle and index](../records/README.md#the-committed-schemas) byte
for byte. Use `index.json` to select the records and revisions. For a generator
that takes a single root schema, load the file named by `bundle` and add a root
`"$ref": "#/$defs/ToolOutcome"`, keeping the entire `$defs` object. Substitute
any entry in `records` for `ToolOutcome`. The same index lists control methods,
endpoint requests and export files.

## Run the checks

Use a disposable endpoint with the fixture tools below. The checks place an
order and cancel a pending call. Set `ENDPOINT_SECRET` in the environment of
both processes to the same distinct, randomly generated token of visible ASCII
characters. The endpoint expects `Authorization: Bearer TOKEN` on every request.

1. Run `harness-reference-endpoint serve http://127.0.0.1:0`. The first line
   gives the bound URL. For a Unix socket, give an absolute path in a private
   directory instead. The path must be unused.
2. In a second terminal run `harness-reference-endpoint check URL`, substituting
   the printed URL or socket path. To check another implementation, supply its
   address directly. Both commands accept numeric loopback addresses and
   absolute Unix socket paths. Only the listener can use port zero.
3. Wait for the **runner** to print `approve CALL_ID`. Enter that line on the
   reference service's standard input or approve that call in your endpoint. Do
   this twice, once for a normal run and once after a harness restart. The
   runner cancels the first pending call itself. Each run has a two-minute
   limit. A test driver can forward just the runner's `approve` lines to the
   reference service's standard input, as [the release tests](tests/release.rs)
   do. A person can also enter `decline CALL_ID` to refuse an order.
4. Success prints a PASS line for each of T-TOOL-10, T-TOOL-9 and T-TOOL-13 and
   exits zero. A failure exits nonzero. Enter `quit` on the service to remove
   its socket and receipts. The service holds outcomes in memory for its
   lifetime, including while the harness restarts.

## Fixture tools

Describe these as service tools with public labels and return labeled outcomes.
The runner uses a mediator entry with `{"shop":"north"}` in `caller`. The first
five tools take `{}`. The last two declare `/item` as a reference position in an
object with a required string field `item`.

| Tool            | Effect | Expected behavior                                                                                                                                  |
| --------------- | ------ | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| `list_flavors`  | read   | Return the text `rye, spelt`.                                                                                                                      |
| `place_order`   | change | Write a file and name a `receipt` resource with locator, retention and removal.                                                                    |
| `show_sample`   | read   | Return a small PNG as an [attachment](../records/examples/ToolOutcome.attachment.json), whose bytes `GET /calls/{id}/attachments/{digest}` serves. |
| `confirm_order` | change | Return `pending` on `person`. Wait on GET, accept cancellation by DELETE, and return `ok` with the text `confirmed` upon approval.                 |
| `find_order`    | read   | Return the spans `"order "`, referent 0, `" found"`. The referent has kind `order`, identity `of:order-1`, and space `did:key:z6MkShop`.           |
| `read_order`    | read   | Accept an `order` at `/item` in the admitted space and return `ok`.                                                                                |
| `read_recipe`   | read   | Require a `recipe` at `/item`. The harness must refuse an order before sending it.                                                                 |

The runner checks the secret and snapshot against the supplied address. For the
pending and handle checks it observes HTTP requests through a private Unix
socket that forwards them to the same address. This lets it check the call ID
across a restart, the cancellation request and the absence of refused calls. The
supplied endpoint needs only the routes of the external tools protocol, which
`schemas/index.json` lists as `endpoint_requests`.
