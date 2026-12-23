# Use and limits

Module 31 of [the runtime](README.md). It specifies what a client is told
when the service does not serve a request because of a limit, how it reads
its own use, and what a client library returns to the program that uses it.
Review it with knowledge of protocol evolution, of the clients that ship,
and of what one person may learn about another.

## Scope

This module describes the interface that the runtime expects to need. It
states no limit and no number, and does not say which limits a deployment
sets. It is written before most of it is used, because the meaning of a part
that clients already read cannot change later, and a new part can be added.

Two layers are apart. The _interface_ is the messages and what a client
library returns to a program. A _program_ is what a person uses: the shell,
the command line, the mount. The interface is complete from the start.
LIMIT-13 says how little of it the programs show for now.

Nothing in this module is built, except `busy`.

## Design

### What to do next

- **LIMIT-1.** When a limit, an operator or a missing decision keeps a
  request or a session from being served, the client is told what to do
  next. There are three answers, and there will be no fourth:

  | Next | Meaning | Carried by |
  | --- | --- | --- |
  | Wait | The same request can be served after a stated time | `busy`, and `refused` with `unavailable` ([CONN-11](17-connection-and-compatibility.md#opening-a-session)) |
  | Stopped | It will not be served, and no time is stated. The client does not try again by itself | `refused` and `closing` with `stopped` ([CONN-27](17-connection-and-compatibility.md#a-client-that-an-operator-stops)) |
  | Decide | It can be served after a person has decided something | `decide` (LIMIT-6) |

  A meaning that is added later is sent as one of these three, with a detail
  that says more.
- **LIMIT-2.** Each part beyond `busy` is a feature of its own
  ([CONN-5](17-connection-and-compatibility.md#features)): `limit-cause`
  (LIMIT-3), `stopped` (CONN-27), `decide` (LIMIT-6), and `own-use`
  (LIMIT-8). A client lists each one that it understands. The server sends a
  part only to a session that listed it
  ([CONN-6](17-connection-and-compatibility.md#features)), and only when it
  has it. A part that is absent says nothing: a `busy` with no cause is not
  a statement that no limit was reached.

### The cause

- **LIMIT-3.** `busy`, and `refused` with `unavailable`, may carry one
  optional field, the _cause_. It holds whose limit was reached and which
  resource it limits. Either may be absent.

  | Whose | The limit is on |
  | --- | --- |
  | `own` | The person that the session acts for, or its signing key |
  | `network` | The network address that the client connects from, which others may share |
  | `space` | The space that the request names |
  | `service` | Everyone together |
  | `payer` | What the party that pays allows. A guess: no part of the runtime knows a payer today |

  | Resource | What is counted |
  | --- | --- |
  | `connections` | New connections |
  | `requests` | Requests and events |
  | `bytes-sent` | Bytes from the client |
  | `bytes-received` | Bytes to the client |
  | `spaces` | Different spaces opened |
  | `model-tokens` | Tokens of language models |
  | `money` | An amount in the payer's currency. A guess, as `payer` is |

  The field is in each message that can carry `busy`: the `refusal` of a
  subscription or a request, the response to an event, and the results of
  creating a space and of saving a source. In the response to an event its
  tag is 4 or higher, because clients in use reject a `busy` there with a
  lower one. The other tags are fixed with the vectors of
  [CONN-2](17-connection-and-compatibility.md#kinds-of-client).
- **LIMIT-4.** When more than one limit is reached, the cause names the one
  whose wait is longest, because it decides the stated time. Among equal
  waits it names the first in the order of the table.
- **LIMIT-5.** A cause is an observation. It states no number and no other
  person. `space` is sent only to a session whose principal the space has
  admitted in some role
  ([SPACE-15](21-spaces-and-membership.md#members-and-roles)). Any other
  session gets the `busy` without a cause, so that somebody who knows only a
  space's address does not learn how much it is used. `network` and
  `service` say that others used much, and not who or how many. `stopped`
  has no cause.

### A decision

- **LIMIT-6.** `decide` is a response to a request or an event that needs a
  decision by a person first. It holds two parts, which are the least that a
  program can act on:

  | Part | Meaning |
  | --- | --- |
  | What | What has to be decided. The one value now is `payment`: who pays, or whether to pay more. It is a guess, since nothing asks for payment today |
  | Where | An address ([ADDR-1](18-addresses.md#the-form)) of a view in this deployment, where a person can decide |

  The address is resolved and opened as any other, under the session's own
  access. It is never a web location, so a deployment cannot send a person
  elsewhere to pay, and a program can say where the view comes from. The
  price, the currency and the choices are in that view, and not in the
  message.
- **LIMIT-7.** A request that gets `decide` is not admitted. As after `busy`
  ([CALL-7](20-invocation-and-outcomes.md#the-states-of-an-event)),
  its client event identifier is unused and nothing is recorded. The client
  keeps the event as unsettled and does not send it again by itself. It
  sends it when the program asks, with the same identifier. A session that
  did not list `decide` receives in its place `rejected` with the class
  `budget` and no detail for an event
  ([CALL-14](20-invocation-and-outcomes.md#what-an-outcome-holds)), and the
  uniform refusal for any other request.

### Reading your own use

- **LIMIT-8.** With `own-use`, a client sends `read-use`, and the server
  responds with `use`: a list with one entry for each resource that it
  counts for the session's person.

  | Part | Meaning |
  | --- | --- |
  | Resource | As in LIMIT-3 |
  | Used | The count so far in the current period |
  | Limit | The largest count allowed. Absent when there is none |
  | Enforced | Whether requests over the limit are refused, or only recorded |
  | Period | When the period began and when the next one begins |
  | Complete | Whether the count covers the whole service. When it does not, it covers only the part that answered, and the true count may be higher |

  A resource that the server does not count is absent, and is not a zero.
- **LIMIT-9.** `use` is about the person of the session and nobody else. It
  names no space, no device, no agent and no other person. A session of an
  agent ([IDENT-13](22-identity-and-delegation.md#acting-for-a-principal))
  gets only what is counted for its own signing key, so that an agent does
  not learn how much its person does elsewhere. An operator reads the use of
  others through the operator's own means, and not through this request.
- **LIMIT-10.** A server that does not count offers no `own-use`. A client
  then sends no `read-use`. Its library returns that the deployment does not
  offer it, which is neither an error of the session nor an empty list.

### What a client library returns

- **LIMIT-11.** A client library returns every part of this module to the
  program, as data and not as text for people. A program can tell the three
  answers of LIMIT-1 apart, and tell each from a lost connection and from a
  refusal of access. It needs no knowledge of the messages.

  In the web client (`runtime/client/src/protocol/session.ts` and what uses
  it):

  ```ts
  // Shown for illustration only.
  type Unserved =
    | { next: "wait"; retryAfterMs: number; cause?: Cause }
    | {
      next: "stopped";
      by: "operator" | "unknown";
      notSaved: PendingEvent[];
      maybeSaved: PendingEvent[];
    }
    | { next: "decide"; what: "payment" | "unknown"; where: string };

  interface Cause {
    whose?: "own" | "network" | "space" | "service" | "payer" | "unknown";
    resource?:
      | "connections"
      | "requests"
      | "bytes-sent"
      | "bytes-received"
      | "spaces"
      | "model-tokens"
      | "money"
      | "unknown";
  }

  type OwnUse = { kind: "not-offered" } | { kind: "use"; entries: Use[] };

  interface Use {
    resource: NonNullable<Cause["resource"]>;
    used: bigint;
    limit?: bigint;
    enforced: boolean;
    periodStartMs: number;
    periodEndMs: number;
    complete: boolean;
  }

  interface PendingEvent {
    clientEventId: string;
    target: string;
  }
  ```

  In the native client (`runtime/core/client`):

  ```rust
  // Shown for illustration only.
  pub enum Unserved {
      Wait { retry_after_ms: u32, cause: Option<Cause> },
      Stopped { by: StoppedBy, not_saved: Vec<Pending>, maybe_saved: Vec<Pending> },
      Decide { what: Decision, at: Address },
  }

  pub struct Cause {
      pub whose: Option<Whose>,
      pub resource: Option<Resource>,
  }

  #[non_exhaustive]
  pub enum StoppedBy { Operator, Unknown }
  #[non_exhaustive]
  pub enum Decision { Payment, Unknown }
  #[non_exhaustive]
  pub enum Whose { Own, Network, Space, Service, Payer, Unknown }
  #[non_exhaustive]
  pub enum Resource {
      Connections, Requests, BytesSent, BytesReceived, Spaces, ModelTokens,
      Money, Unknown,
  }

  impl ClientError {
      /// What to do next, when the service did not serve the request.
      pub fn unserved(&self) -> Option<&Unserved>;
  }
  ```

  `Unserved` has these three cases for good, so a program can handle all of
  them once. A program written before it still works. `ClientError::is_busy`
  and `retry_after_ms` say the same for Wait as they do now, and
  `is_refused` is true for Stopped and Decide. The replies that the command
  line prints as JSON keep their `status`, and gain the new parts as fields
  of their own.
- **LIMIT-12.** A value that a library does not know is `unknown`, beside the
  parts that it does know, and never an error. An unknown cause is a wait
  like any other. An unknown thing to decide is still a decision, at the
  stated address. A `refused` or a `closing` with an unknown reason is Wait
  or Stopped, as
  [CONN-29](17-connection-and-compatibility.md#a-reason-the-client-does-not-know)
  says.

### What the programs show

- **LIMIT-13.** For now the programs show what they show without this
  module. A long wait gets no notice, a cause is not shown, and the changes
  that Stopped returns are not listed on the screen. When stopped, a program
  makes no further attempt and shows the text of an ended session. A program
  that gets Decide shows the text of a refused request. The documentation of
  each client library says that the information is there to show. A program
  can begin to show it with no change to the messages or the library.

  Until a program shows the wait and the changes, a person is not told of
  either. A deployment takes this into account before it enforces a limit
  that makes a person wait for long.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A value that is added later breaks a program in use, or makes it try for ever | LIMIT-1, LIMIT-12, CONN-29 | T-LIMIT-1 | |
| A program shows a text of its own guess, because the library does not say why it waits | LIMIT-3, LIMIT-11 | T-LIMIT-2 | |
| Somebody with no role in a space learns from a refusal how much the space is used | LIMIT-5 | T-LIMIT-3 | |
| A person loses a change because a decision was needed | LIMIT-7 | T-LIMIT-4 | |
| A count of one process is shown as the use of the whole service | LIMIT-8 | T-LIMIT-5 | |
| An agent learns from its limits what its person does elsewhere | LIMIT-9 | T-LIMIT-5 | |

## Tests

- **T-LIMIT-1. Every value, and one more.** Each value of each table of this
  module is encoded and decoded by the Rust and TypeScript libraries, and by
  the Swift decoder in its own repository. A value past the last of each
  table is returned as `unknown`, with the other parts as sent and the right
  answer of LIMIT-1. A program that was compiled against the library before
  a value was added handles it.
- **T-LIMIT-2. The cause.** For each message that can carry `busy`, a session
  that listed `limit-cause` gets the cause, and one that did not gets the
  same bytes as today. With two limits reached, the cause is the one of the
  longer wait.
- **T-LIMIT-3. A space's limit.** A member and a stranger ask for a space
  that is at its limit. The member is told `space`. The bytes that the
  stranger gets are equal to those for a space that is busy for another
  reason, apart from the time.
- **T-LIMIT-4. A decision.** An event gets `decide`. The library returns what
  and where, and the event stays unsettled. No attempt is made until the
  program asks, and the event then settles once under its first identifier.
  A session that did not list `decide` gets `rejected` with `budget`.
- **T-LIMIT-5. Own use.** A person with two devices and an agent uses the
  service from each. Each device reads the same counts. The agent reads only
  its own. A second person's use changes none of them. A server that does
  not offer `own-use` is sent no request, and the library says so.
- **T-LIMIT-6. The programs.** The shell and the command line receive each
  answer. Each shows the text it shows without this module, and makes no
  attempt after Stopped or Decide.

## Interfaces to other modules

- [Connection and compatibility](17-connection-and-compatibility.md) defines
  features, `refused`, `closing`, `stopped`, and what a client does with a
  reason it does not know.
- [Invocation and outcomes](20-invocation-and-outcomes.md) defines `busy`,
  `rejected`, and the states of an event.
- [Client and rendering](09-client-and-rendering.md) says when a client sends
  again after `busy`.
- [Identity and delegation](22-identity-and-delegation.md) defines whom a
  session acts for.

## Open questions

- **Payment.** `payer`, `money` and `payment` are named so that a later
  design has a place. Who pays, and what a person decides, is not designed.
- **An agent and its person's limit.** An agent whose person is at a limit is
  told `own`, which says something about the person. Whether it should get no
  cause is open.
