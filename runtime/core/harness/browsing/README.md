# Browsing

A profile assigns the role its operations on one page. The parent starts a
browsing task with `delegate`. A task can delegate to roles in its own
`child_profiles`. Give each a ceiling, a result schema in `owes` and
`submit_result` in its loop tools. Each has its own records and connection. A
role under a browsing task can narrow the task's tool list, timeout and
screenshot grant and increase page confidentiality. It keeps the same host,
destination and origin.

An entry in the role's `providers` can give it these tools.

```json
{
  "name": "page",
  "source": {
    "built_in": {
      "provider": "browsing",
      "settings": {
        "host": "127.0.0.1:9200",
        "site": "https://bakery.example.org",
        "timeout_ms": 15000
      }
    }
  },
  "trust": "labeled-by-origin",
  "default_label": { "confidentiality": [], "integrity": [] },
  "destination": { "kind": "site", "site": "https://bakery.example.org" },
  "mediator": "browser-host",
  "required": true,
  "tools": [
    "browser_observe",
    "browser_navigate",
    "browser_reset",
    "browser_click",
    "browser_type"
  ]
}
```

Use an enforcing profile. Give the page a default confidentiality that covers
everything the host can return, with empty integrity. The loop uses that
confidentiality for the description and for the kernel's external ingest receipt
on each page result. A role below that label gets no page tool. The host
enforces the binding and bounds effects as the configured mediator.

Configure the facts the site may receive in the deployment's
`destinations.sites`. For example, this entry admits the baker's label.

```json
{
  "destinations": {
    "sites": {
      "https://bakery.example.org": {
        "confidentiality": [[{ "user": "baker" }]],
        "integrity": []
      }
    }
  }
}
```

The kernel checks the conversation joined with any held value against that label
before transmission. A blind entry above the role's ceiling retires the page and
withholds the outcome even if the operation failed. Use `browser_reset` for a
fresh page. The `open-internet` destination requires a public label. The
`tool-endpoint` destination is limited to offline `.test` pages. Each uses the
corresponding configured destination label.

## Host protocol

Run a trusted host at a dedicated numeric loopback TCP address. Each connection
owns a fresh isolated browser context. Send the ASCII greeting `browser-host`
followed by LF. Load the root of the bound site on the first operation if
needed. On EOF cancel pending work and destroy the context, including its
storage. The harness closes the socket on a failed exchange, cancellation, reset
or shutdown. Operations run serially with the earlier of the call deadline and
`timeout_ms` (1 to 60000, default 15000).

Each request and reply is UTF-8 JSON preceded by a four-byte big-endian unsigned
length. A request has exactly three fields.

```json
{
  "site": "https://bakery.test",
  "pin": null,
  "operation": { "op": "observe", "kind": "text" }
}
```

For a live origin, `pin` is a socket address string selected after checking all
DNS answers for public reachability. The host must use only that address, verify
TLS for the site's DNS name, and enforce that binding on every load, redirect,
frame and subresource, including requests initiated by scripts. Reject other
origins, local files, downloads and access to the owner's browser profile. A
null pin permits only offline fixtures under `.test`. The provider accepts
lowercase HTTPS DNS origins on the default port and checks the exact origin of
every navigation and committed address.

| Tool               | Effect   | Operation                                              |
| ------------------ | -------- | ------------------------------------------------------ |
| `browser_observe`  | read     | `observe` with `kind` of `text`, `dom` or `screenshot` |
| `browser_navigate` | change   | `navigate` with `url` for a same-origin GET            |
| `browser_click`    | external | `click` with a page-local `target`                     |
| `browser_type`     | external | `type` with `target` and `text`                        |
| `browser_reset`    | change   | Close and reconnect locally                            |

Targets are at most 80 ASCII letters, digits, underscores or hyphens. Resolve
them only against elements of this page. The model supplies text or a
`valueHandle` for typing. Only the resolved text reaches the host, at most 4096
bytes. Mask form entries in all observations.

A reply holds the committed `url` and a typed `result`.

```json
{
  "url": "https://bakery.test/loaves",
  "result": { "kind": "text", "title": "Loaves", "text": "Rye" }
}
```

Use `{"kind":"done"}` for navigation and actions. For DOM use `kind` of `dom`
and a `dom` string in place of `text`. The title is at most 1024 bytes, the text
or DOM at most 64 KiB and the whole JSON reply at most 256 KiB. For a screenshot
send `{"kind":"screenshot","bytes":N}` followed outside the JSON frame by
exactly N PNG bytes. The host supplies a valid PNG. The provider checks framing
and dimensions up to 4096 by 4096 and limits the attachment to the smaller of 2
MiB and the profile's `image/png` allowance.
