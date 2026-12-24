# Browsing

The built-in `browsing` provider runs agent browsing in separate web sessions
that a browser host of the person holds, as
[agent browsing](../../../../docs/specs/agent-browsing-sessions.md) specifies.
Each profile of a browsing run names one role in its entry's settings, and the
provider offers that role's tools and no other:

| Role        | Tools                                                                          | Who                                                              |
| ----------- | ------------------------------------------------------------------------------ | ---------------------------------------------------------------- |
| `job`       | `start_browsing`                                                               | The job's agent, which starts browsing runs                      |
| `run`       | `browser_sessions`, `browser_act`, `ask_agent`, `release_search`, `state_need` | A browsing run's main agent, which never sees a page             |
| `research`  | `browse`, `browser_passage`                                                    | A research agent, on read-only sessions                          |
| `logged-in` | `page`, `browser_passage`                                                      | A logged-in agent, on one locked-down session                    |
| `reader`    | `page` without `scroll`, `browser_passage`                                     | A logged-in agent whose question holds a released value          |
| `checker`   | `page`, `browser_passage`                                                      | A checker of one proposed action                                 |
| `consent`   | none                                                                           | The consent checker, which answers with `submit_result`          |
| `reading`   | `browser_sessions`, `browser_act`, `ask_agent`                                 | A reading run's main agent, on one session it holds by reference |

```json
{
  "name": "browser",
  "source": {
    "built_in": {
      "provider": "browsing",
      "settings": {
        "role": "run",
        "connect": {
          "server": "wss://row.example",
          "deployment": "did:peer:3…",
          "identity": "/home/harness/agent.key",
          "delegation": ["/home/harness/person-to-agent.link"],
          "journal": "/home/harness/journal"
        },
        "children": {
          "research": "research",
          "logged-in": "logged-in",
          "checkers": ["checker", "second-checker"],
          "consent": "consent",
          "finder": "finder",
          "reading": "reading",
          "reader": "reader"
        }
      }
    }
  },
  "trust": "mediator",
  "mediator": "browser-host",
  "required": true,
  "tools": [
    "browser_sessions",
    "browser_act",
    "ask_agent",
    "release_search",
    "state_need"
  ]
}
```

The entry's trust is `mediator`: the provider labels every outcome, and lists in
its session's ceiling the atoms of the sites it opens and reads, and of those
its children list before it asks for them: a run's main agent any site's, a job
only an atom its ceiling admits beside the person (AGENT-60). The delegation is
the person's `acts-for` link to the provider's key, with the **Browse** part of
its scope set (IDENT-6), or no link where the key is the person's own. The
`children` name the child profiles the provider asks the loop to start
(AGENT-57): a `job` names `run`, and a `run` names the others. The `checkers`
are one profile for each model family available, the run's own first: an
action's goal checker runs on the first, and its scam and side-effect checkers
on the next in turn, so they use as many families as there are (rule 8). A
profile named twice there refuses the settings.

A run's answer carries the caveats of the pages its sites and passages came
from. A `job` entry's `observes` lists the caveat kinds of a web page its agent
may observe, its observation policy, which is fixed as the job starts:
`https://commonfabric.org/cfc/concepts/prompt-injection-risk-unscreened` and
`https://commonfabric.org/cfc/concepts/prompt-influence`. Where it admits each
caveat an answer carries, the provider lists them in the job's ceiling as the
answer returns, and the job's model is shown the answer to pass on whole.
Otherwise, and with no `observes`, the strictest policy, the job holds the
answer by reference (CFC BD35). Only a `job` entry states `observes`.

## The person's data

`release_search` and `state_need` read the person's data through the provider's
`Search` (`src/release.rs`), the row server's search of the rows the person's
spaces hold, with the facts trusted ingest recorded on them. A provider made
without one has nothing to search, and says so.

- **`release_search`** names a locked-down session. On the request the consent
  checker names, it searches and passes every hit through the declassifiers
  (`my-identity`, `site-correspondence`, `called-for`), relabels each released
  hit for the session's site with `ReleaseDecided`, and gives the main agent
  each as a referent it may enter with `browser_act` at `/value`, or hand to a
  reader of that site with `ask_agent`'s `values`. It never gives the value's
  text.
- **`state_need`** states what the task needs, in the need's own schema, which
  code checks. Then:
  1. The consent checker judges the need and names the request it rests on.
  2. The `finder`, a child whose profile and model offer no tool, picks the
     value from the search's hits. It lists the person's clause, which the main
     agent may not read, as a child that returns only to a release may
     (AGENT-60).
  3. Code releases the value to the task (R-need, `NeedReleased`, at most eight
     a run) or to the site of a locked-down session (R-declassify,
     `ReleaseDecided{stated-need}`). Either way it carries `Generalized` at the
     need's level.
  4. The main agent reads the value's closed forms. Its other strings come as
     referents.

  A need read at a site (`at`) is answered by a reading run (BD36):
  1. The provider mints a scope, which its channel's `hello` marks as a reading
     run's, and opens a locked-down session at the site in it. That session is
     none of the stating scope's: its main agent neither lists nor names it, and
     the stating scope's label of which sessions there are does not change.
  2. It starts the `reading` child. The child's main agent holds that session by
     reference and asks logged-in agents.
  3. The child submits the output and field of the answer that holds the value.
  4. The provider takes the value from that answer, each passage's text in place
     of its reference, and ends the scope.

  The answers and passages pass through a `Readings` that every browsing
  provider of the harness shares. A host that keeps no scope of its own answers
  such a need `reading-unavailable`.

## Typed answers and references

A subagent answers in a typed value (rule 3), of a JSON Schema the asker writes:
booleans, numbers, enumerations, strings whose `format` is `date`, `site`,
`passage`, `url-ref` or, from a logged-in agent alone, `node-ref`, closed
records of these, and lists of at most 50. An answer holds at most 50 sites, a
URL reference counted as one, 50 passages and 50 elements. A reading run's main
agent, which never sees an answer, asks for no reference. Any other main agent
holds what a page names by reference alone (BD24):

- **A node reference.** A logged-in agent answers with the host's ref of an
  element, as its snapshot showed it. The provider describes the element in that
  agent's session, and the main agent holds it as a handle of kind
  `browser-node`, which `browser_act` takes at `/node` on that session alone.
- **A URL reference.** Each `get url` mints a token, which the result's
  `url_ref` holds in place of an address for the agent to answer with. An agent
  on a locked-down session is given the reference alone, and its reads give the
  page's site and not its address. The main agent holds it as a handle of kind
  `browser-url`, under the `url-address` clause of its site, which
  `browser_sessions` and `browser_act` take at `/url_ref` in place of `url`. One
  a read-only session minted opens a session of either kind on its site; one a
  locked-down session minted opens only in that session. What a session keeps,
  and what the judges of the action are shown, holds the site and not the
  address.
- **A value of the person's.** `ask_agent` gives the agent the values its
  `values` name: values released to the task to a research agent, and values
  that may go to the site of a logged-in agent's session, a mail a search
  released there among them, to a reader of that site.

A passage reference is valid only in the answer to the person, so every tool of
the main agent, and `start_browsing`, refuses an input that names one. A passage
is selected only from a page that held no frame of another site, and keeps the
page's address without its fragment or user information, or none where the host
reported the page by its origin alone (BD34). When a browsing run completes, the
starter's provider sends the person's display each passage the run's answer
cites, once each, in the order first cited, and at most 50.

## What the agents share of a session

The `Readings` also holds what the agents of the harness know of each session a
provider opened or took up from the host, so that what one agent does there
counts for every other (rule 9, BD34): the site a locked-down session is bound
to, whether it holds the person's account data, whether an agent may have put
text into it, whether its latest page was away or, for a locked-down session,
did not load over verified TLS, each with that result's label, and the turn
whose run opened it or took it over. A run takes over a session from an earlier
job, which is any but one a run of its own turn opened in this harness, and asks
one the host lists as away where its page is. The provider sends each agent's
operation on a session through `Browsing::on_session`, which keeps the task
clauses, of any scope, and the caveats of what the operation sends with the
session, says whether the session holds account data, marks the request for a
verified audience where what it sends holds the person's state, and labels the
result. The host then delivers that operation only to a page that loaded over
verified TLS. The harness refuses such an operation at the code checks where it
last saw the page not loaded over verified TLS, before any checker judges it. An
answer that does not fit its session is the host's fault, whichever operation it
answers, an ok answer to a request for a verified audience whose page is on the
bound site and did not load over verified TLS among them. A session that closed
while an operation on it was on its way ends that operation, as no fault. A
child's handle to a session no provider took up is refused. The `Readings` holds
the node and URL references minted in each scope too, since the provider of the
agent that reads a URL is not the main agent's.

## Runs and receipts

- A message to the job's turn cancels the browsing run that its `start_browsing`
  call works in: the provider says the tool yields to messages, and the loop
  cancels the call's child and asks the provider again, so the job's agent reads
  the message with the call's canceled outcome (AGENT-57).
- What the person declined, a hand-off or a sign-in from `owner`, the `Readings`
  keep by the job's turn and the site, so that every run of the turn, its
  reading runs included, refuses another there at the code checks, under the
  label of their answer (rule 14).
- `browser_sessions` `locate` waits for a load where it names a `load_state`,
  and says whether the session is away and the site it is at (rule 5).
- Every receipt a call makes is in its outcome's raw output as `receipts`, in
  the order it was made, with the main agent's context joined to its label. A
  receipt sent to the display is the same list of fields, numbered from 1
  (contract D).

## How it reaches the host

[`channel.rs`](src/channel.rs) opens a row-protocol session with the provider's
key and chain, sends `reach` for the person's host, and says `hello` for one
browsing scope on the channel the server relays. The person is the chain's
principal, the issuer of its first link or, with no chain, the key's own DID,
whose host the server reaches. A direct command whose evidence names another
subject is no consent of theirs, and a start beside one is not under R-prompt.
It sends no request to a host that does not list `sessions`, `keep` and
`audience`. One task of each channel sends its messages in order, so a request
goes whole and its withdrawal, where its caller stops waiting for the result,
follows it; a caller may stop waiting outside any runtime. The messages of the
browser protocol are in [`message.rs`](src/message.rs), on the field encoding of
[`wire.rs`](src/wire.rs), and [`vectors.txt`](vectors.txt) holds one encoding of
each, which the Weaver's tests read too. Run
`BROWSER_VECTORS_WRITE=1 cargo test -p harness-browsing --test vectors` after a
change to a message, and commit the file.

## Tests

The tests run the provider against a stand-in host in
[`tests/support/host.rs`](tests/support/host.rs), on an in-memory link: it
answers from a fixed web of pages and applies each session kind's rules as the
Weaver does, in miniature. A test answers each child the provider asks for, as
the loop would run it. The row server's relay is tested in the server crate
(`tests/browser_host.rs`, `tests/client_browser.rs`).
