# Browsing in Weaver sessions

Run `deno run --frozen --cached-only runtime/agent-browsing/main.ts` from the
Labs root with a populated Deno cache. Each process serves one authenticated job
on private pipes. Grant it no filesystem, network or environment permissions.
The job runner holds the TOOL-40 endpoint secrets and the Weaver relay. The
companion holds the consent, role assignments, opaque references and release
decisions in
[the browsing contract](../../docs/specs/agent-browsing-sessions.md). The
[site-bound browser provider](../core/harness/browsing/README.md) serves a
different host protocol.

## Runner interface

Exchange UTF-8 JSON lines, at most 32 MiB each. A request in either direction
has `id` (unique nonempty string), `method` and object `params`. Return
`{"id":"…","result":…}` or `{"id":"…","error":"refused"}`. A notification
`{"withdraw":"…"}` cancels that request in either direction, including a pending
request to the person. Route replies by ID. Keep pumping both pipes during every
callback, including multiple concurrent model runs. Treat a refused frame, lost
pipe or uncertain action as a failure. Never retry an effect on a new process.

The runner opens the job with authenticated inputs. For example, a direct
command for a person whose Weaver supports minted reading scopes opens with

```json
{
  "id": "open",
  "method": "open",
  "params": {
    "job": "j1",
    "taskRole": "direct-command",
    "person": "did:key:example",
    "browsingScope": "want-1",
    "task": "Check the bakery hours",
    "authorizedBy": "intent_0123456789abcdef01234567",
    "browserHost": { "sessions": true, "scopes": true },
    "givenMore": false,
    "search": true,
    "checkerModels": ["model-a", "model-b"]
  }
}
```

- Supply the intent minted over exactly these words, or a live
  `grant:{want,text}` with matching words, or both. Withhold the tool from every
  other job. Set `givenMore` for any instructions, quoted context, prior
  history, file, image, schema or other input beyond the consented words. Supply
  one model per available family, the primary first.
- `open` returns the masked `task`, starter `guidance` and TOOL-40 `tools`. Use
  this task for the starter. Send surrounding text via `mask` with `{words}`
  before attaching it. Neither authorization nor any frame comes from a model.
  Bind the parent's endpoint only to this job. Do not grant alternate network or
  browser tools.
- For a parent's `start_browsing` call, send `start` with its durable call
  identifier, model arguments and trusted observations, for example

```json
{
  "id": "begin",
  "method": "start",
  "params": {
    "call": "call-1",
    "input": { "request": true },
    "observedOutput": false,
    "label": { "confidentiality": [] },
    "labelAssumed": false
  }
}
```

Supply the full browsing-wire label of everything the starter has observed
besides the consented words. The companion adds the prompt and tracks its own
results. Mark `observedOutput` after any tool observation. Reject unknown or
assumed labels. Preserve every clause including caveats and site restrictions. A
Rust owner label alone cannot reconstruct them.

- On delivery of a follow-up, `message` takes `{words,authorizedBy?}`,
  interrupts the active run and returns the masked words for the next starter
  turn. The runner checks command identity and deduplicates deliveries. Send
  `revoke` with `{endScope:false}` on loss of the grant and `{endScope:true}`
  when the want ends. Discard ended scopes. Never reinstate a withdrawn grant in
  this job.
- Wait for `start` to settle before requesting a checkpoint or closing the job.
  A checkpoint requested during a run is null. Closing during a run discards its
  state. Drop the scope when the checkpoint is null.
- `checkpoint` returns private scope state, including open locked sessions,
  their labels and the latest main history. `close` retires the job and returns
  that state. Supply it as `open.params.checkpoint` on a follow-up only after
  verifying the same person, scope, predecessor and read policy. Serialize
  writers per scope. Drop the scope on uncertain recovery. Detach the host on
  termination and close job-local and orphaned reading sessions. Before close,
  `passages` takes `{answer}` and returns display-only citations for the final
  text. Their addresses have separate confidentiality.

## Unnamed sessions

For a console turn or a host without session support, the runner may grant one
isolated browser child the unnamed page. Open a separate process with
`openConsole` and `{person}`. Use the returned `browser` descriptor only in that
child. Never use this route as a fallback for a denied sessions job.

Send `browser` with `{input,label,labelAssumed:false}`. For `urlHandle` or
`valueHandle` add `referent:{handle,text,label,labelAssumed:false}` resolved by
the trusted runner from that child's return handles. Match the sole TOOL-40
`values` entry by pointer (`/urlHandle` or `/valueHandle`), use the resolved
`held:<call>` identity from `input` and require one string with a verified
label. Reject missing, structured or ambiguous values. Only public inputs with
at most web caveats qualify. The callback has no session name. After handoff,
the child no longer observes the page, even if the handoff fails, because the
owner may have acted before that. Only a handoff that the host refuses as
`invalid` or `wrong-kind` leaves the page readable. End with `close`. There is
no checkpoint or named session access in this mode.

## Callbacks to the runner

- `receipt` carries one labeled receipt. Durably apply it and return `true`. A
  started receipt sets the job's `browses` flag when the runner accepts the
  start. The flag can be true even if a message interrupts the run or a grant
  ends before the first model call. Preserve the record's label on status,
  events and replay.
- `browser` carries a contract B request without its transport ID. Relay it to
  the job's Weaver under that ID and return its result object. Keep per-session
  ordering and honor withdrawals. The host owns WebKit isolation, site identity,
  secure loads, owner interaction and session lifetime.
- `search` carries arguments for contract C's `search.query`. Return the command
  body with labeled hits and source status. Only enable this callback with
  `search:true` at open. Never give raw search output to a main agent.
- `run` carries
  `{run,role,system,task,tools,label,model?,history?,maxModelTurns?}`. Start a
  fresh isolated Rust harness session with that model and exactly this prompt,
  allowed history and TOOL-40 catalog. Each run gets a private endpoint bound to
  its run ID. Use enforcing mode, the owner's private ceiling and prompt
  declaration, and the verified command evidence for external tools. Provide no
  file, shell, native, network, delegation or ambient capabilities. Keep the
  private label and job limits on all reads and writes. For every admitted call,
  send `tool` with `{run,tool,input,labelAssumed:false,responsePosition?}` and a
  unique frame ID derived from the durable call. Take the run ID from the
  authenticated endpoint binding. Use the position of the Rust `model-message`
  event containing that call for `responsePosition`. Calls in one response share
  its starting context. Positions must increase between responses. Omit the
  field when the event cannot be verified. Each such call then observes all
  earlier results. Verify the session and complete label before dispatch. A
  completed run returns `{status:"completed",labelAssumed:false,answer?}`. For a
  confirmed model failure return `{status:"failed",labelAssumed:false}`. A
  failed reading model records an unsuccessful need. A broken transport or
  unverified label ends the job. Apply the lower of the job budget and
  `maxModelTurns` when present. Only the main run returns prose. Finish
  subagents when a validated answer returns `done:true`. Discard all other
  subagent prose.

Both `start` and `tool` return `{outcome,label,labelAssumed:false,done}`. Only
`outcome` goes back over TOOL-40. Its owner-private envelope confines it to the
isolated session. Keep the full contract D label beside it for all subsequent
policy decisions, including before showing a result to the starter. The `start`
reply also includes `checkpoint`. An image travels as an attachment. Grant PNG
support up to 2 MiB. The runner owns durable deduplication, command evidence,
budgets, cancellation and the grant delivery barrier on restart. Never log raw
frames or send checkpoints, receipts, credentials or private passage data to a
model.

## Verification

Run `deno task test` in this directory. The tests use a scripted browser host
and isolated model callbacks. From `runtime/core/`, run
`cargo test --locked --workspace --test browsing weaver_job -- --ignored` with
Deno on PATH and the dependencies cached. This exercises the Rust starter and
isolated main agent through separate TOOL-40 endpoints with a scripted gateway
and browser. Verify the connected runner separately with the target Weaver and
its signed-in and read-only host policies.
