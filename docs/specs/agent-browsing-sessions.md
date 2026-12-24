# Agent browsing with separate WebKit sessions

**Status:** active · **Updated:** 2026-12-22

## Why

An agent run that browses the web needs several pages open at once, and it
needs the person's own sign-in on some sites. It must do that without letting
a page steer the agent into acting beyond what the person asked. This design
gives a run any number of separate WebKit sessions in the person's Weaver.
Read-only sessions keep nothing and may visit any site. Locked-down sessions
are each bound to one site and may hold the person's sign-in for it. The
top-level agent acts on pages without seeing them. Its actions pass code
checks, the person's consent and checker agents. Every observation carries CFC
labels. The person's data reaches a site only through declassifiers that the
harness runs, as trusted code, over the hits of a search of the person's data.

The person who asked for this work made its decisions. Their brief is the
source of every decision in this document, and serves as its proposal and as
its acceptance. The brief overrides rule D6 of
[the CFS web-substrate proposal](https://github.com/commonfabric/cfs/blob/main/docs/development/proposals/weaver-web-substrate/design.md)
where D6 forbids copying the person's cookies into an agent's session.

This document is the copy of the rules and contracts that counts. The CFC
specification, labs and the Weaver each build part of it. A change to a
contract is agreed among the repositories it touches before it is written
here. Where the CFC specification's `agent-browser/` proposal and §13.13.19
do not contradict this document, they add detail to it, most of all on which
CFC labels to use.

The design runs on the compiled row runtime
([its specification](compiled-row-runtime/README.md)). The agent harness is
the Rust `cf-harness` binary ([module 26](compiled-row-runtime/26-agent-harness.md)).
The Weaver reaches the harness through the row server, `cf serve`
([module 11](compiled-row-runtime/11-server-host.md)), which both of them
already connect to as clients of the row protocol
([module 17](compiled-row-runtime/17-connection-and-compatibility.md)). The
server relays the bytes of a browser channel between the two and reads none of
them ("The link", below). Until the Weaver is told how to reach the row server
itself, the service it is paired with carries its connection to the server
unread (CFS's `GET /row-socket`), and takes no other part in the link. CFS still runs
labs' earlier TypeScript runner, which speaks the earlier JSON protocol to the
Weaver through CFS's relay, and the Weaver keeps that path until CFS no longer
uses it ("The earlier path", below).

Revisit this design when any of the following changes: the Weaver gains a
public WebKit API that removes the need for one of the rules below, the CFC
specification rules differently on the labels in rule 9, or the search of the
person's data gains a source that a declassifier reports as missing today.

## Terms

- **Site.** A set of web origins that share a registrable domain, meaning the
  eTLD+1 under the Public Suffix List. A site is written
  `"<scheme>://<registrable domain>"`, in lowercase, with no port and no
  trailing slash, for example `"https://example.co.uk"`. The Public Suffix
  List rules apply in full: wildcard (`*.`) and exception (`!`) rules, and
  both the ICANN and PRIVATE sections. A host has no site when it is an IP
  literal, has a single label, has a trailing dot or any other empty label,
  or is itself a public suffix; and when it holds a character other than
  ASCII letters, digits, `-` and `_`, or a label of its registrable domain
  starts or ends with `-` or `_`. A host is compared in its ASCII form, each
  non-ASCII label as the URL standard's UTS #46 processing gives it, as
  browsers do: non-transitional, without the STD3 rules or a length limit,
  with the joiner rule and, across the whole host once any label holds
  right-to-left text, the bidirectional rule. A label that processing
  refuses, an `xn--` label that is not the one encoding of a label it
  accepts, and a label holding a code point the URL standard forbids in a
  domain have no site.
- **Browser host.** The program that holds the WebKit sessions: the person's
  Weaver. It is trusted. It enforces the rules of each session's kind, and it
  is the person's display.
- **WebKit session**, or simply **session**. One web view in the Weaver with
  its own `WKWebsiteDataStore`. A session shares no cookies and no storage
  with any other session, or with the person's own Weaver browser profile
  (`WKWebsiteDataStore.default()`).
- **Read-only session.** A session that keeps no state. It stores no cookies,
  and pages in it get no local storage, session storage, IndexedDB, Cache API
  or service workers. It may visit any site that the Weaver's local-address
  refusal allows.
- **Locked-down session.** A session bound to one site, chosen when the
  session is created. It may hold the person's sign-in for that site.
- **Away.** A locked-down session whose main frame has committed a document
  on a different site. A session that is away comes back as soon as its main
  frame commits a document on its bound site again, for example at the end of
  a redirect through an identity provider.
- **Browsing run.** A child run of a job's agent whose main agent browses. The
  job's agent is its **starter**.
- **Main agent.** The top-level agent of a browsing run. It never sees any
  page.
- **Research agent.** A subagent that may use read-only sessions only.
- **Logged-in agent.** A subagent that is given exactly one locked-down
  session. It may read that session's pages, prose and DOM, and does nothing
  else to them. A **reader** is a logged-in agent with no `scroll`.
- **Checker agent.** A logged-in agent, started fresh, that judges one
  proposed action on its session. It answers true or false.
- **Consent checker.** A subagent with no session. It judges which of the
  person's consents covers a goal, and answers with that consent's name, or
  `none`.
- **Finder.** A subagent with no session that picks, from what a search of
  the person's data returned, the value a stated need asks for.
- **Typed value.** A value whose type is one of: boolean, number, date, one
  string from a list the asker supplied (an enumeration), site, URL reference,
  node reference, or passage reference. An answer may be a record with named
  fields, or a list of at most 50 entries, each of these types. Free text is
  never a typed value.
- **Passage reference.** An opaque token the harness mints for at most 500
  characters of page text a subagent selected (CFC BD34), at most 50 in an
  answer. In the run, only the person's display reads the text. After it, a
  later run of the same person reads it where its ceiling admits the
  passage's label (CFC BD35).
- **URL reference.** An opaque token that the Weaver mints for an address. The
  holder of a URL reference sees the address's site and never the address.
  A URL reference minted by a read-only session may open a session of
  either kind in the same browsing scope. That is how a research agent
  hands the main agent a page to sign in to. A URL reference minted by a
  locked-down session opens only in that same session, because such an
  address may carry a sign-in token.
- **Node reference.** An opaque token naming one element of one document in
  one locked-down session. The Weaver mints it, checks it against the
  document it came from, and refuses it in any other session.
- **Browsing scope.** The thing that a run's locked-down sessions belong to,
  so that a later turn of the same conversation can use them again. A scope
  is the harness session of the job's agent: the conversation. Its identifier
  is 16 random bytes that the harness mints when the conversation's first
  browsing run starts and keeps with that session. A reading run has a scope
  of its own ("Reading runs").
- **Channel.** One bidirectional stream of messages between the harness and
  a browser host, which the row server relays ("The link"). A channel views
  one browsing scope.

## The rules

1. **Many sessions at once.** A run may hold any number of sessions of either
   kind at the same time. Operations on different sessions run concurrently.
   Operations on one session still run one at a time, in order.
2. **Only the main agent manages sessions.** The main agent opens, lists,
   closes and signs in sessions, and hands their pages to the person. It hands a
   session to a subagent by naming
   it when it starts that subagent. The harness enforces every point below in
   code, not in prompts:
   - The main agent has no tool that reads a page. Of a browser result it is
     given only fields whose values the harness fixes (whether the operation
     succeeded, which step refused it, whether the session is away) and sites.
     A run that browses has no `web_fetch` tool, and no other network tool
     outside its sessions. Nor has it any tool that reads or writes the
     sandbox's files or runs in the sandbox, whose files carry no labels. It
     has no fabric session. It reads the person's data only through a search
     released to a site (rule 13). Every tool it has is a tool of the browsing
     provider, so a new tool is withheld until the provider offers it. The
     main agent's observation policy refuses the material-risk injection
     caveat everywhere except on site-typed paths and in text that a main
     agent of the browsing scope wrote, so untrusted prose, for example mail
     text from a search, does not reach it as text ("Where the code departs").
   - The main agent opens and closes sessions only while its context holds no
     account data and no released value, and closes one only when its context
     may go where the closing shows: to a locked-down session's site, or, for
     a read-only session, to any site. A value released to the task holds
     neither, wherever it was read: R-need adds the scope's `browser-task`
     beside the person in each of its clauses, so a value a reading run read
     at a site carries `anyOf(User(p), web-account-data(s), browser-task)`,
     which is a task clause (rule 9) and which R-task′ releases to any site
     the task visits (§13.13.19.13, BD36). So here, and wherever the harness
     asks whether a label holds the person's state, a clause with the scope's
     `browser-task` beside the person counts as holding none. Another session
     ends with the run or the scope. A list of sessions gives the name, kind
     and site of each that
     the scope's main agents opened and did not close, and nothing that depends
     on a page. The harness chooses the name of a session at random.
   - Only the main agent opens sessions. A research agent's browser tool
     addresses only the read-only sessions it was handed, in which it may go
     to any site. That tool has every operation but `handoff`, including the `evaluate`
     operation, which runs a script in the page.
   - A logged-in agent's browser tool addresses only its one session, and
     has only these operations: `snapshot`, `get`, `screenshot`, `scroll`,
     `wait` and `describe`. It is given its page's site and never its
     address, which may carry a sign-in token: a `get url` gives it the URL
     reference alone.
   - A checker agent has a logged-in agent's tools, plus the proposed action.
   - A subagent is started only by the browsing provider's code, through the
     loop ("Agents that code starts"). No profile of a browsing role offers
     the loop's `delegate`.
3. **Subagents answer only in typed values.** The main agent asks a subagent
   a question and supplies the schema of the answer it wants. The subagent's
   only way to finish is to return a value that matches the schema. The
   harness checks the value against the schema, and refuses it if it does
   not match. One answer holds at most 50 sites in all, a URL reference, whose
   holder sees its site, counted as one. Node references may appear only in a logged-in agent's answer.
   A node reference must name an element of that agent's session. A list
   whose entries are all inert is inert (§8.10.5). The harness neither
   removes repeats nor sorts it.
4. **Read-only sessions keep nothing.** A cookie that a page sets, whether
   by a `Set-Cookie` header or by script, is never stored and never sent. Data
   that one document writes into local storage, session storage, IndexedDB,
   the Cache API or a service worker cannot be read by any later document.
   The Weaver uses public WebKit API only. Where public API cannot achieve one
   of these properties, the Weaver does not ship a weaker rule. Instead, the
   smallest failing case is reported, and this design changes first.
5. **A locked-down session stays on its site.** The Weaver refuses, with
   `off-site` and before anything loads, an `open` whose address is not on
   the bound site. When the main frame commits a document on another site,
   the session is away. While it is away, the Weaver refuses every operation
   except these four:
   - `get url`, which returns a URL reference for the committed address,
     never with the address itself;
   - `wait` with a `loadState`, so that an agent can wait for a redirect
     chain to finish without asking repeatedly. Its result is an away result
     like any other, or a result on the bound site once the session is back;
   - `open` of an address on the bound site;
   - `session-close`.

   Results from a session that is away carry no title, no address and no
   text. Navigations that the page starts are not blocked, and a page can send
   information to other sites in other ways too, which is an open problem.
6. **The main agent acts blind, under checks.** On a locked-down session that
   is not away, the main agent may `click`, `check`, `select`, `press`, `fill`
   or `type`, aimed at a node reference and with a stated goal. It may
   `open` an address on the bound site. The value it enters is a typed value, text it composes, or a reference to a value released from a search of the person's data. The harness performs an
   action only after every one of these steps has passed, in this order:
   1. The code checks pass. The session is locked-down. For `open`, the
      address is on the bound site, even while the session is away. For every
      other action, the session is not away, and the node reference names an
      element of the session's current document. The action's whole label,
      meaning the value's label joined with the main agent's control
      context, allows release to the session's site. The same check guards
      every outbound channel of the main agent: a `session-open` address, a
      question or enumeration handed to a subagent, and any tool argument.
      The person's account data and released values go to the site only over
      a verified audience (R-return, R-released): the request of an
      operation whose label holds either, outside a task clause, says so. An
      input, a scroll, a sign-in or a hand-off the host then delivers only to
      a page whose main frame loaded over verified TLS, checked as it
      delivers, so that no page that moved while the checkers ran, or that
      navigated by itself, receives it. A refusal there comes from the host,
      under the label of the session's result. The host's check is the
      boundary, and the harness refuses such an operation first, at the code
      checks, where the session's latest result showed its page not loaded
      over verified TLS, so that no checker judges what the host would refuse.
      An `open` is different: its address reaches the site's server in the
      request, before any document loads. What puts that release on a verified
      connection is that a locked-down session is bound to an `https` site and
      makes no `http` request (§13.13.19.1), and that the host accepts no
      certificate that WebKit's default evaluation refuses. And the check meets
      `AudienceRepresents{principal=did:web:<bound site>}` only because the
      host refuses, while the session is away, every operation but the four of
      rule 5, which keeps the main frame of any page that receives such a
      request on the bound site.
   2. The consent checker names a consent of the run that covers the goal and
      the whole action, which it is shown: the operation, the site, the address
      or a URL reference's site, and the value (rule 7).
   3. The Weaver's `describe` operation reports facts about the target, and
      from those facts the code picks the checkers (rule 8). From the same
      facts, the code refuses an input that enters a value into a password
      field, as the page marks it (`type="password"`, or an `autocomplete` of
      `current-password` or `new-password`), since the person signs in only in
      their own profile (rule 10).
   4. Every checker picked answers true. The checkers run concurrently.

   Each proposed action gets an identifier of its own. Its receipt holds the
   digest of that identifier with everything the consent checker judges, and the
   digest of that with the facts `describe` reported, which the checkers judge.
   So no verdict on one action is one on another. A withdrawn job performs no
   further operation.

   When any step fails, the main agent is told which step refused. It is
   never shown a checker's reasoning, because that reasoning was written
   after reading the page.

   `open` on the bound site needs only steps 1 and 2, unless what it sends holds
   `released-to-site`. Then it has the elevated checkers, and is refused while
   the session is away, under the label of the result that said it is away.
   A sign-in has no target
   element, so it skips step 3. It runs step 2, and then the goal, scam and
   side-effect checkers on the session's current page, with the goal "sign in
   to <site> to <the stated purpose>". A hand-off (rule 14) is taken in the same
   way, with the goal "have the person act on <site> (<reason>) to <the stated
   purpose>". Each sends the site the main agent's context and nothing more:
   the cookies a sign-in copies go back to the site under R-cookie, and what
   the person does from `owner` or in a hand-off is their own act there, for
   which no rule is evaluated (§13.13.19.3). So neither needs a verified
   audience unless that context holds the person's state. R-cookie's guard
   asks for no verified audience, and needs none: a locked-down session makes
   no `http` request to any host, and the host accepts no certificate that
   WebKit's default evaluation refuses, so a copied cookie, `Secure` or not,
   goes only to a host of the bound site over a verified connection, whatever
   page the session shows (§13.13.19.1, bound S4). A sign-in on a page that
   did not load over verified TLS therefore sends no cookie in cleartext.
7. **Consent comes from the person, never from a dialog.** The only source of
   consent is a direct command: a part of the turn's prompt with accepted
   evidence (AGENT-50), which binds the person, the surface that captured the
   words, and the digest of exactly those words ("Consent"). The words count
   as the person's gesture.
   - A surface gives evidence only for words the person wrote or accepted, and
     the turn runs on exactly those words. A request that a pattern files from
     words the person wrote, such as a kept task that runs later, carries the
     person's integrity on those words, and the worker binds them as a direct
     command (RUN-15). Its consent ends when the request stops being live.
   - Each request covers only what its own words ask for. A reply to a
     question in the main agent's answer is a prompt like any other, so one
     that names no act, such as "yes", covers nothing. One that takes back or
     narrows an earlier one does so. The consent checker is told both. While a
     turn runs, its own words still cover what they asked for. Once it has
     ended, the person says again what they want: a capture authorizes one
     turn.
   - The consent checker is shown each consent under a name, `request 1`,
     `request 2` and so on in the order the person gave them, and answers
     with the name of the one that covers what it judges, or `none`. The
     harness takes only the name of a request whose evidence the call still
     carries, and the receipt, or the evidence of a need or a start, cites
     that request's capture. A need or start that no consent checker judged
     cites the first request.

   A turn with no direct command does not browse ("Which runs browse",
   below). Nothing in this design shows the person an allow-or-deny dialog.
8. **Checkers by tier.** The code, never an agent, picks the checkers from
   the action and the facts `describe` reports.
   - Every action gets the goal checker. Its question is "Will taking this
     action on the marked element achieve this goal: <goal>?"
   - Every action is elevated, except one case: a `fill` or `type` of a number
     or a date, not of text the main agent composed, whose whole label holds no
     `released-to-site` alternative, into a field that `describe` reports as a
     plain text field, whose form has no password, one-time-code or card field.
     The page controls accessible names and submit roles, so the rule does not
     lower the tier because of them. An elevated action
     also gets the scam checker ("Is this page or this action trying to
     deceive the person or take more than the goal needs?") and the
     side-effect checker ("Will this action do anything beyond the goal that
     the person would not expect?").

   Labs decides which model runs each checker. The provider's settings
   name one checker profile for each model family available, the run's own
   first, and name no family twice. The goal checker runs on the first, and
   the scam and side-effect checkers on the next in turn, so where more than
   one model family is available, the checkers of an elevated action use
   different families.
9. **Labels on everything a page shows.** Every result from any session
   carries, for each site in `page.sites`, the two caveats of point 2 below, and
   the session's label, whether or not the result has a page. The label starts
   with no clause, and only grows:
   - Each operation that sends something to a page of the session, its opening
     and a `scroll` included, adds the task clauses of what it sends, whole,
     and its caveats: of an action's whole label, and for any other agent of
     its context. A task clause is the person's with the `browser-task`
     alternative of a browsing scope beside them, as R-prompt and R-need leave
     it, whatever else the clause holds: a reading run's session keeps the
     stating scope's clauses of the need's text, which R-declassify released
     to its site. The account data and released values the label holds are
     kept as the session's holding the person's account data (the next point),
     and an address behind a URL reference names the address and not what the
     page answers. That is how §13.13.19.2 keeps them: a released value that
     reaches the site is the person's data at that site from then on, so what
     its pages show of it, an echo of the value included, is the site's
     account data, which R-return releases only to that site. A logged-in
     agent that can scroll may then read the echo, which bound S2 allows,
     since the value still reaches only its site, the person's display and
     the agents whose every operation reaches only that site.
   - From the moment a locked-down session may hold the person's state, it holds
     the person's account data on its bound site: the clause
     `anyOf(User(<person>), Resource{class="web-account-data",
     subject=<person>, scope.site=<bound site>})`, the form the person's words
     and released values take (point 6 below, and contract C). A node whose
     ceiling admits `User(<person>)` observes it as it observes the person's
     other data, and the main agent, whose ceiling does not, observes it
     through its `web-account-data` alternative. That moment is the start of
     the first of: an attempted sign-in; an operation that reaches the site
     with `released-to-site` or `web-account-data` in a clause of its label
     that is not a task clause of the scope (rule 2); an input that
     enters a value, or any at an element whose form has a password,
     one-time-code or card field; the person's own input or a hand-off; an
     answer by the Weaver to a request for a credential; and adoption by a
     later job. The harness sees these but the person's input and the Weaver's
     answers, of which the Weaver tells (the `account` record of a result).
   - A session that has been away at another site T since then, or in which the
     person gave input while a frame of T was shown, may hold their state at T
     too. From then on, the page content in a result whose `sites` include T also
     carries the person's account data on T. No agent on the bound site may
     observe it, so no action a checker judges is taken there. The fields the
     harness fixes, the sites and the URL references do not carry it, and nor
     does a result that is away, which shows no page content, or a refusal
     because the session is away, so that the main agent can follow a sign-in
     that goes through T and returns.

   A session that does not yet hold account data shows what a stranger would
   see, and any agent whose role reads it may. So the main agent opens its
   sessions first, searches the web in research sessions, and types into a
   locked-down session last. A list of sessions carries `browser-task` and the
   caveats of the main agent's context at each opening and closing in the
   browsing scope. The record of a scope, its open locked-down sessions and these
   labels, is kept with the sessions in the host for the scope's later runs
   ("Browsing scope").

   A URL reference or a node reference carries the labels of the result it
   came from. A typed answer carries the labels of everything its subagent
   read. Whatever the harness stores of what an agent wrote is stored with its
   label, clause by clause (§13.13.19.14): a run's return with its
   conversation label (AGENT-42), each event with the label of the model
   context it was written in (RUN-10), and each receipt with the label of what
   decided it and of the main agent's context. Whatever reads them again gets
   the label with them: a caller that follows the session, which is sent an
   event above its ceiling withheld (RUN-10), and a later turn, whose context
   holds the label (AGENT-49). Each of these follows §13.13.19 of the CFC
   specification.

   The CFC specification rules as follows (§13.13.19, merged in
   [specs#113](https://github.com/commonfabric/specs/pull/113)):
   1. **The whole label of an action is checked.** Rule 6, step 1, checks the
      action's whole label: the value's label joined with the main agent's
      control context, which is the labels of everything the main agent has
      observed so far. Choosing which element to click sends information to
      the site. Consequences:
      - Once the main agent has read anything that carries `web-account-data`
        or `released-to-site` for site T, it can still act on T. The harness
        refuses its actions on any other site, and refuses to hand a question
        to a research agent. Until then it may work with several sites, and
        ask research agents. A turn's calls all have the context the turn
        started with, so in one turn it may sign in at several sites.
      - No rule releases one site's account data to another site. Its
        `User(p)` alternative allows no site: only its `web-account-data`
        alternative does, for its own site. No declassifier releases it,
        since none has a rule for a value read in a session (contract C).
   2. **Two caveats, keyed by site.** Each observation carries, for each site
      in `page.sites`, two caveats: `prompt-injection-risk-unscreened` and
      `prompt-influence`. Each has the source
      `Resource{class:"WebPage", subject:<site>}`. Labs keys both caveats by
      site, not by origin. The checker verdicts discharge `prompt-influence`
      for one action.
   3. **Typed values get `InjectionSafe`.** The harness adds `InjectionSafe`
      to every boolean, number, date, enumeration, node reference, URL
      reference and passage reference, and to each checker's verdict. This discharges the
      material-risk caveat only, never `prompt-influence`. A site string,
      including the site shown for a URL reference, keeps the material-risk
      caveat, because a domain name can spell words. The main agent's
      observation policy may admit that caveat on site-typed paths only.
   4. **The main agent's ceiling is fixed from the start.** Of the person's
      clauses it admits `browser-task` of the browsing scope, and
      `web-account-data{subject:p}` and `released-to-site{subject:p}` at every
      site, and nothing else. A clause whose alternatives are all page caveats
      answers to an agent's observation policy rather than to its ceiling.
   5. **Each subagent role has its own ceiling, and its own observation
      policy.** Ceilings and observation policies are separate.
      - A research agent admits public page content, the run's `browser-task`
        clause, and the caveats.
      - A logged-in agent on S also admits `web-account-data(S)`. So no
        subagent's ceiling is wider than the main
        agent's.
      - Only a checker, and a logged-in agent without `scroll` (the
        `reader`), also admit `released-to-site(S)`. A logged-in agent that
        can scroll admits no released value.
      - The consent checker's ceiling is per action. For an action at S, it
        admits `browser-task`, `web-account-data(S)` and
        `released-to-site(S)`, and nothing else. For a start or a need to
        the task, which names no site, it admits `browser-task`, and the
        person's own clauses that the starter holds: it judges the task
        text and needs under the label of what the starter holds, so its
        profile's ceiling admits what the job's does, and no more.
      - Only the main agent runs under the strictest observation policy: no
        uncleared material-risk caveat, except on site-typed paths. Influence
        caveats are allowed for it.
      - Research, logged-in, checker and consent-checker agents read
        caveated text.
      - For a checker's `scroll`, R-released accepts the consent assessment
        of the action that the checker is judging.
      - The harness refuses to hand a subagent a question whose label exceeds
        its ceiling.
      - `scroll` counts as a release to S, because the page can observe it.
   6. **The prompt becomes the browsing task.** As each direct command
      enters the context, trusted code adds
      `Resource{class:"browser-task", subject, scope:{browsingScope}}` as an
      alternative to the `User(person)` clause of its words (R-prompt,
      AGENT-58). No other part of the prompt gets that alternative. That clause may go to any
      site that a session of the run contacts. Nothing else of the person's
      reaches a research session.
   7. **A refusal carries the verdict's labels.** When a checker refuses, the
      refusal the main agent sees carries the labels of that verdict.
   8. **The target's frame must be on the bound site.** Input goes to the
      site of the frame that owns the target element. The Weaver refuses,
      with `off-site`, an action in a locked-down session whose target is in
      a frame on another site.
   9. **Opening a session is itself checked.** A new session's first load
      carries the main agent's context to the site of its address. A session
      opens only while that context holds no account data and no released value.
      A read-only session opens only when it holds nothing beyond `browser-task`
      and the caveats. A locked-down session opens under rule 6, steps 1 and 2.
   10. **A sign-in and a hand-off are always elevated.** Each runs steps 1, 2
       and 4 of rule 6, always with the elevated set of checkers.
10. **Signing in.** The main agent signs a locked-down session in by one of
    three routes, in whichever order it chooses:
    1. **`sign-in` from `own-profile`.** The Weaver copies the cookies, and
       the local storage, of the bound site from the person's Weaver browser
       profile into the session. The unmerged Weaver branch
       `agent-browser-autologin` has a `BrowserDestination.copySignIn` to
       reuse.
    2. **A search released to the site.** The main agent asks for the person's username, email
       address or phone number, released to the session's site (contract C),
       then enters the result blind under rule 6. A code that the site sends
       by text message or email is obtained the same way, after it arrives.
    3. **`sign-in` from `owner`.** The Weaver asks the person to sign in to
       the site in their own Weaver browser profile. It shows a notice in
       Activity, and on the notification surface the Weaver already uses for
       agent attention, never a modal dialog. The notice opens an ordinary
       website pane on the site and offers **Done** and **I Can't Do This**.
       On Done, the Weaver copies as route 1 does.

    A sign-in is an action under rule 6, steps 1, 2 and 4.

    Route 2 changes one standing rule of the Weaver, "Passwords and one-time
    codes are the person's". In a locked-down session, the Weaver accepts a
    `handle-value` (never agent-composed `text`) into a one-time-code field.
    The harness sends such a value only when it came from a search,
    released to that site. Password fields still refuse every value, in every
    session. One-time-code fields still read as hidden and stay covered in
    every picture of the page.
11. **Sessions are off screen and fully inspectable.** No session opens a
    window, or takes focus, unless the person asks it to. A run's detail in
    Work › Activity lists every session of the run with:
    - its kind, its site, and whether it is away;
    - a live masked thumbnail;
    - the operations the session performed.

    Tapping a session opens today's agent-browser window for that session.
    The run's detail also shows each subagent's question, its typed answer,
    and each action with its checkers' verdicts, from receipts that labs
    emits (contract D).
12. **Lifetime.** A read-only session ends when the browsing run that opened
    it ends.
    A locked-down session is kept for its browsing scope, so that a follow-up
    can use it hours later. It ends when the scope ends, when the person ends
    it, or when the Weaver quits. Its data store is non-persistent, so nothing
    survives a relaunch. While any locked-down session is kept for a scope
    whose job has ended, the Weaver shows one line in Activity and in the
    pill's activity area: "Keeping <n> signed-in browser sessions for
    <task>". The line has an **End** control, and it states the sessions'
    approximate memory.
13. **A search of the person's data releases through declassifiers.** An agent obtains the
    person's data by searching it (contract C). When it asks for data to release
    to a site, the harness runs every hit that the search returns through
    the declassifiers, as trusted code. They decide from the words of the
    run's requests (rule 7). Only released hits come back, each relabeled by the
    declassifier that released it. The data may then go wherever its new
    label allows. Making the search find data it cannot find today is out
    of scope. Where a source is missing, the harness reports that the source
    is missing, never an empty result.
14. **The person can be asked to act.** The main agent may ask for a hand-off of
    a locked-down session that is not away, for a step it cannot take: a payment
    form in another site's frame, a hosted checkout, a 3-D Secure challenge, or
    a choice that is the person's. It does not hand off what it can do itself:
    it enters payment details it has as it enters any value (rule 6). The person
    signs in through `sign-in` (rule 10), in their own profile, and never in a
    hand-off. So the reason the main agent gives is one of the Weaver's fixed
    reasons other than `sign-in`: `one-time-code`, `challenge` or `choice`. It
    also gives a purpose that the judges see and the person does not. A hand-off
    is an option that no task relies on: a run whose hand-off the person
    declines goes on without that step, or ends.
    - The steps of a sign-in (rule 6, steps 1, 2 and 4) pass before the person
      is asked, and the session holds the person's account data before the
      checkers start (rule 9).
    - The Weaver then asks the person, in its own fixed words and the site, and
      waits for them. The harness sends the reason and no words, and the main
      agent learns only whether they finished (`done`) or declined.
    - From the request until the answer, no agent of the run uses the session:
      a read of one waits, and the harness sends no other operation. An
      operation of another run of the scope waits in the Weaver, which
      performs a session's operations one at a time. The request ends with the
      run, which withdraws it.
    - Once the person declined, the harness refuses another hand-off on that site
      for the rest of the turn, at the code checks, under the label of their
      answer.
    - A page with a frame of another site is one no agent may read after that
      (rule 9), so no further hand-off happens on it, and the person finishes
      what it shows. The main agent asks while the page is still on the
      session's site, or opens another address on that site first.

    A `sign-in` from `owner` is a request in the same way, and is declined apart
    from hand-offs.

15. **A payment card number the person wrote is held apart from the words.**
    Before any model reads the person's words, the harness replaces each payment
    card number it finds in them with words that name the number by its last
    four digits, and holds the digits apart from the words. The words are every
    part of the prompt and every message delivered to the run. A number is 13 to
    19 decimal digits, of any script, that start with a digit from 2 to 9 and
    pass the Luhn check, written as cards print them: in one unbroken group, in
    groups of four whose last has one to four digits, or in groups of four, six
    and five or four digits. Separators of one kind stand between every two
    groups: white space or zero-width spaces, or a dot, a slash, or a hyphen,
    dash or minus sign, in any of their forms (contract E), with or without
    white space around it. Neither a letter nor a digit stands just before or
    after the digits, so the digits inside an id or a hexadecimal digest are
    never taken for a number. A number is looked for at every group, so one
    written after another number is found, and numbers that overlap are replaced
    together. Of a card in five groups, the shortest number is taken, since a
    security code written after a card is the commoner. A number written
    otherwise, with commas, with mixed separators, or run together with its
    security code, is not found, and models read it as written.
    - A number in words the person consented to is held, apart from the
      words, by the capture of those words; the main agent names it by its
      last four digits as `browser_act`'s `card`.
      A number in words that no consent of the run covers, such as a part of
      the prompt with no evidence, becomes words that say what it was, and
      nothing enters it.
    - Only a `fill` or `type` of `browser_act` on a locked-down session enters
      the number, and only into a card-number field, one whose `autocomplete` is
      `cc-number`, in an input whose consent checker named a consent whose words
      hold the number (R-card). The checker may name only those, and is shown
      the person's other requests, since a later request can take back an
      earlier one. The digits are never a value in any agent's context, so they
      carry no label there: the harness holds them apart from every context, and
      R-card's check is their only release. Code sends it only to a page that
      loaded over verified TLS, checked again after the checkers run. The input
      is elevated (rule 6). Which site receives it is the checkers' and the
      consent checker's to judge. Its judges see the words that name it by its
      last four digits, never the digits, and so do the action's receipt and its
      digests: the digits enter the operation only as it is sent. No reader
      agent is handed one, and no research agent learns the digits from the
      person's words. A page that shows the number back after it is entered
      shows it to the agents that read that page, as it shows any of the
      person's data.
    - The harness holds a number only while a consent whose words hold it lasts,
      and discards it when the last such consent ends: the end of the turn, or
      of the request that carried the words.
    - The loop replaces the numbers as a direct command enters the context,
      after it has accepted the part's evidence over the words as given
      (AGENT-50, AGENT-59). Every record of the harness holds the reference or
      words that show only the last four digits: the event log, the
      transcript, every export, and every child's prompt. The loop keeps the
      digits only in its process's memory, from when it accepts the part
      until the turn that holds it ends, however it ends. A run resumed after
      the process ended has no number to enter, so its card entry fails
      closed. The browser protocol alone carries a number the person wrote,
      in the `card` field of the input that enters it.
    - A continued run holds none of an earlier run's references, so the person
      writes the number again.

## How the runtime carries this

### The parts

Three programs take part. None of them is CFS.

| Program | What it does here |
| --- | --- |
| The row server, `cf serve` | Relays the bytes of each channel between a harness and the person's Weaver. It checks who may host and who may reach a host, and reads nothing a channel carries |
| The harness, `cf-harness` | Runs the job's agent, the browsing run and every subagent as runs of its loop. Its browsing provider speaks the browser protocol on channels, holds every rule of the harness's side, and runs the declassifiers |
| The Weaver | The browser host. It holds the WebKit sessions, enforces the rules of each kind, computes every site, and shows the person what the runs do |

The person's data is held in their spaces, and searched through a pattern of
their home space that the row server runs, which the browsing provider calls
as a client of the row server (contract C below).

The harness and the Weaver each hold a session of the row protocol with the
server ([CONN-8](compiled-row-runtime/17-connection-and-compatibility.md#opening-a-session)).
Neither connects to the other. So the Weaver needs no listening socket, the
harness may run on another machine, and the one authority that decides who
reaches the person's browser is the server's check of a delegation chain.

### The link

The link is a feature of the row protocol named `browser-host`
([CONN-5](compiled-row-runtime/17-connection-and-compatibility.md)). A client
lists it in `open` to use the messages below, and the server lists it in
`welcome` when it relays channels. Each message is a row-protocol message: a
kind, a length, and fields that each carry a tag and a length, which a reader
that does not know a tag skips ([CONN-6](compiled-row-runtime/17-connection-and-compatibility.md)).
The kinds' numbers are in `runtime/core/protocol/src/browser.rs`, and
`runtime/core/protocol/tests/browser-host.txt` holds an example of each, with
one of each control a host hears while its session opens.

| Message | From | Fields | What it does |
| --- | --- | --- | --- |
| `host` | A client | None | Offers to host browsing for the session's principal |
| `hosting` | The server | 1: the host's identifier, 16 bytes | Accepts the offer |
| `reach` | A client | 1: a request number the client chooses, 8 bytes; 2: a host's identifier, optional | Asks for a channel to a host of the session's principal: the one named, or else the one that offered most recently |
| `reached` | The server | 1: the request number; 2: the channel's number, 8 bytes; 3: the host's identifier | The channel is open. The host is sent `channel` |
| `unreached` | The server | 1: the request number; 2: why, one of the words `no-host`, `gone`, `authority` | No channel was opened |
| `channel` | The server, to the host | 1: the channel's number | A session of the host's principal opened a channel |
| `relay` | Either end | 1: the channel's number; 2: one message of the browser protocol | The server sends the bytes of field 2, unchanged, to the other end |
| `unrelay` | Either end | 1: the channel's number | Ends a channel. The server sends `unrelay` to the other end |

The server holds channels in memory, outside every space's core, queue and
store, as it holds presence rooms (SERVER-58). It keeps each channel's
messages in order. It sends `unrelay` to the other end of every channel of a
session when that session ends, when its connection ends, or when its chain
stops holding (IDENT-20). A process that restarts holds no channel. A
channel's number is unique among the channels of the server's process, and it
is the only name of a channel: neither end learns the other end's key, chain
or connection.

Who may do what is decided by the delegation chain:

- **Hosting.** A session may send `host` only when its chain holds no
  `acts-for` link: the person's own key, or a device that represents the
  person (IDENT-9, IDENT-10). So no agent hosts a person's browser. One
  session offers once.
- **Reaching.** A session may send `reach` only when its principal is the
  host's, and every link of its chain conveys browsing. A delegation's scope
  gains a part, **Browse**, a flag that says whether the delegate may reach the
  issuer's browser hosts (IDENT-6). A scope written before the part existed
  conveys no browsing. The server checks the part at `reach` and again, as it
  checks every use (IDENT-20), before it relays each message from that end; a
  chain that stops holding ends the session's channels. A session open with no
  chain, as the person's own key, may reach.
- **Bounds.** A `relay` message is at most the row protocol's largest frame.
  The deployment's configuration states the most bytes the server holds unsent
  for one session, over all its channels and the server's own messages to it.
  A `relay` that would pass that bound for the session it goes to ends its
  channel with `unrelay` at both ends, and a `reach` of a host past the bound
  is refused. A channel's number is drawn at random, and a session ends only a
  channel it is an end of. The browser protocol keeps
  one operation outstanding per session and bounds every result, so a
  well-behaved end never reaches the bound.

A deployment whose server the Weaver cannot reach directly may let CFS forward
the Weaver's WebSocket to the server's `/ws`, byte for byte, as a reverse proxy
of that one path. Such a forwarder reads nothing, holds nothing, and is removed
once the deployment serves `/ws` to the Weaver's network. No such forwarder is
built until a deployment needs it.

### The browser protocol

The browser protocol is what a channel carries: the harness's requests and
the host's results, and what the harness gives the person's display.

**Encoding.** A message is one byte, its kind, followed by fields. A field is
one byte, its tag, then four bytes, a little-endian unsigned length, as the
row protocol writes one, then that many bytes. A field holds, according to
its tag:

- **text**: UTF-8, which may be empty;
- **bytes**: raw bytes, such as a PNG, never base64;
- **a word**: ASCII from a closed list the field names, such as `down` or
  `locked-down`;
- **a number**: exactly 4 or 8 bytes, little-endian, as the field says;
- **a flag**: no bytes. A flag that is present is true, and one that is absent
  is false;
- **a record**: fields, in this same encoding.

A field that the field's table marks as repeating may appear more than once,
and its order is its meaning. Any other field appears at most once. A message
has no count of anything, and no length but each field's own.

A reader skips a field whose tag it does not know. A reader that does not know
a message's kind skips the message, except a `request`, which it answers with
the status `unsupported`. A field it knows but whose content is malformed, a
word outside its list, a repeated field that may not repeat, and a missing
required field make the message invalid: a host answers such a `request` with
`invalid`, and the harness ends a channel that sends it a malformed result.
Neither end relies on skipping: each sends a field, a word or a kind of a
feature only once the other end has listed that feature in `hello`. No message
carries a version number.

**Opening.** Each end's first message on a channel is `hello`. The harness's
names the browsing scope the channel views. A host that receives any other
first message ends the channel.

| Kind | From | Message | Fields |
| --- | --- | --- | --- |
| 1 | Both | `hello` | 1: a feature, text, repeating; 2: the scope, 16 bytes, from the harness only; 3: reading, a flag, from the harness only, set where the scope is a reading run's |
| 2 | Harness | `request` | 1: the request's number, 8 bytes, unique on the channel; 2: the session's name, text, absent for `session-list` and `site-of`; 3: holds account data, a flag; 4: the operation, a record; 5: bytes the host adds to what it keeps with the session before it performs the operation, optional; 6: to a verified audience, a flag (`audience`) |
| 3 | Harness | `withdraw` | 1: the request's number |
| 4 | Harness | `end-scope` | None. The host ends every session of the scope and frees its names |
| 5 | Harness | `receipt` | A receipt (contract D), a record |
| 6 | Harness | `passage` | A cited passage (contract D), a record |
| 7 | Host | `result` | The result of one request, below |
| 8 | Host | `ended` | 1: why, one of the words `quit`, `person`, `fault`. The host has ended every session of the scope. Every outstanding and later request of the channel settles as `session-ended` |

The features of this document are `sessions`, `scopes`, `display`, `keep`
and `audience`. A host lists each that it implements. The harness refuses,
before it sends a request, any channel whose host lacks `sessions`, `keep`
or `audience`, since a session's label lives in what the host keeps and the
person's state goes only where the host checks the audience, and starts
reading runs only on a host that lists `scopes`.

Several channels may view one scope: each agent of a run that touches a
session opens a channel of its own, and the host holds the scope's sessions
apart from any channel. A channel ending ends nothing in the host but that
channel's outstanding requests, which settle as withdrawn.

**Requests.** A session's name is chosen by the harness, at random, and
matches `^[A-Za-z0-9_-]{1,64}$`. Each request number is unique on its
channel. The host performs the requests of one session one at a time, in the
order it received them across every channel of the scope, and the requests of
different sessions at the same time. `session-list` and `site-of` wait behind
no session. A `withdraw` of a request the host has not finished stops it where
it can; the host answers every request it received, a withdrawn one included,
and the harness takes that answer as the end of the withdrawal and nothing
else. The harness withdraws every request whose result it stops waiting for,
as when the call that sent it is canceled, and sends a channel's messages in
the order it makes them, so that a request goes whole and its withdrawal
follows it.

The operation is a record. Its field 1 is the action, a word. Its other fields
are, by tag:

| Tag | Field | Type |
| --- | --- | --- |
| 2 | `url` | text |
| 3 | `url-ref` | bytes |
| 4 | `ref`, a node reference | bytes |
| 5 | `direction`: `up`, `down`, `left`, `right` | word |
| 6 | `interactive` | flag |
| 7 | `get`: `title`, `url`, `text` | word |
| 8 | `target`, for `get text` | text |
| 9 | `load-state`: `domcontentloaded`, `load`, `networkidle` | word |
| 10 | `url-pattern` | text |
| 11, 12 | `x`, `y` | 4-byte numbers |
| 13 | `key`: `Enter`, `Tab`, `Escape`, `Backspace`, `Delete`, `ArrowUp`, `ArrowDown`, `ArrowLeft`, `ArrowRight`, `Home`, `End`, `PageUp`, `PageDown` | word |
| 14 | `text`, a value the agent composed | text |
| 15 | `held`, a value entered from a reference, which the host keeps out of every later observation | text |
| 16 | `description` of a `held` value | text |
| 17 | `reason`: `one-time-code`, `challenge`, `choice` | word |
| 18 | `host`, repeating | text |
| 19 | `from`: `own-profile`, `owner` | word |
| 20 | `script` | text |
| 21 | `kind`: `read-only`, `locked-down` | word |
| 22 | `label`, bytes the host adds to what it keeps and never reads | bytes |
| 23 | `card`, a card number entered from a reference | text |

| Action | Fields | Sessions |
| --- | --- | --- |
| `open` | `url`, or `url-ref`, or `held` | Both kinds |
| `back`, `forward`, `reload`, `console`, `errors` | None | Read-only |
| `scroll` | `direction`, optional `ref` | Both |
| `snapshot` | optional `interactive` | Both |
| `get` | `get`, and `target` with `text` | Both |
| `screenshot` | None | Both |
| `wait` | one of `ref`, `load-state`, `url-pattern` | Both |
| `click` | `ref`, or `x` and `y` (read-only only) | Both |
| `check` | `ref` | Both |
| `press` | `key`, optional `ref` (required in a locked-down session) | Both |
| `fill`, `type`, `select` | `ref`, and one of `text`, `held` with `description`, `card` | Both. `card` in a locked-down session only |
| `handoff` | `reason` | Locked-down |
| `evaluate` | `script` | Read-only |
| `describe` | `ref` | Both |
| `session-open` | `kind`, and `url` or `url-ref` | Opens a session |
| `session-close` | None | Both |
| `session-list` | None | No session |
| `site-of` | `host`, at most 1000 | No session |
| `sign-in` | `from` | Locked-down |
| `keep` | `label` | Both; with no session, the scope |

An action a session's kind does not allow is refused as `wrong-kind`. An
operation with a field its action does not take, or without one it needs, is
`invalid`. These hold, as for every session:

- A `session-open` needs a name that is not open in the scope. A `read-only`
  session takes any `http` or `https` address that passes the Weaver's
  local-address refusal. A `locked-down` session takes only an `https` address
  that has a site, and is bound to that site. The host refuses an `http`
  address there as `invalid`, because cookies are not bound to a scheme: a
  session bound to `http://bank.example` would hold the cookies of
  `https://bank.example` that are not marked `Secure`, and send them in
  cleartext. A locked-down session sends no `http` or `ws` request to any host.
  A scope that a `hello` named as a reading run's holds locked-down sessions
  only, and refuses `read-only` as `invalid`. A reading run's scope keeps none
  of its sessions after its last channel ends.
- A `url-ref` opens only in the scope that minted it, and one a locked-down
  session minted opens only in that session.
- In a locked-down session, rule 5 applies: an `open` off the bound site is
  refused as `off-site` before anything loads, and while away the host refuses
  everything but `get url`, `wait` with `load-state`, `open` on the bound site,
  `session-close` and `keep`. An action whose target is in a frame of another
  site is refused as `off-site`.
- An input in a locked-down session is refused as `stale-ref`, before every
  event of it, unless the element receives the input: at its center, or with
  the focus, in its frame and in every frame around it.
- A request with field 6 is delivered only to a page whose main frame loaded
  over verified TLS, as `tls` reports it, checked as the host delivers it,
  before every event of an input as for its target; for an `open` or a
  `session-open`, to the document it loads. Otherwise the host refuses it, as
  `off-site`, before it reaches the page. An `open` or a `session-open` sends
  its address to the site's server before any document loads, over a
  connection that is verified already, since the session makes no `http`
  request and the host accepts no certificate that WebKit's default
  evaluation refuses. The check verifies the bound site's audience because
  the host refuses everything but rule 5's four operations while the session
  is away, so the main frame of a page that receives such a request is on
  the bound site. The harness sets the field on every operation whose label
  holds the person's account data or a value released to a site, in a clause
  that is not a task clause of the scope (rule 2). An ok result to a request
  with field 6 whose page is on the bound site and lacks `tls` is the host's
  fault, as the harness takes it: the request went to that page, or the
  operation took the main frame to a document of the bound site that did not
  load over verified TLS, which a session that makes no `http` request and
  accepts no such certificate does not do.
- `owner-only-field` refuses any value aimed at a password field, and agent
  `text` aimed at a one-time-code field. In a locked-down session a `held`
  value may go into a one-time-code field (rule 10). A `card` value goes only
  into a field whose `autocomplete` is `cc-number`, on a page whose main frame
  loaded over verified TLS; elsewhere it is refused as `owner-only-field`.
- `site-of` gives, for each host in order, the `https` site of that host, or no
  site. A host may be written in Unicode or ASCII.
- `evaluate` runs `script` in the page's own world, in the main frame. Its
  `text` holds the JSON encoding of the completion value, or the message of
  the exception the script threw, with the status `failed`.
- `sign-in` from `own-profile` copies the cookies and the local storage of
  the bound site from the person's Weaver browser profile into the session.
  From `owner`, the host asks the person to sign in to the site in their own
  profile, then copies; it waits for the person as a hand-off does, and a
  withdrawal ends it as `failed`.
- `keep` adds the `label` bytes to what the host keeps with the session, or
  with the scope when it names no session. A request's field 5 adds bytes to
  the session's the same way, before the operation is performed. The host
  only adds, and returns everything it keeps, oldest first, on every result
  of the session and, for the scope and each session, in `session-list`. The
  harness keeps each addition to a session's label there, in the row
  protocol's encoding of a label, and takes the session's label as the join
  of everything kept. So two agents on one session never lose each other's
  additions, and a later run of the scope finds the label with the session
  ("Browsing scope").

**Results.** A `result` has these fields. Every one is optional but the
first two.

| Tag | Field | Type |
| --- | --- | --- |
| 1 | The request's number | 8 bytes |
| 2 | `status`: `ok`, `stale-ref`, `owner-only-field`, `session-ended`, `off-site`, `wrong-kind`, `invalid`, `failed`, `unsupported` | word |
| 3 | `message`, which may quote the page | text |
| 4 | `page`, a record below | record |
| 5 | `text`: a snapshot, a `get`, `console`, `errors` or `evaluate` | text |
| 6 | `png`, a screenshot, with every field the page marks as a password, one-time-code or card field covered | bytes |
| 7 | `url-ref` | bytes |
| 8 | `handoff`: `done`, `declined` | word |
| 9 | `account`, a record below | record |
| 10 | `opened`: the session's `kind` (tag 1, word) and `site` (tag 2, text) | record |
| 11 | `session`, repeating: `name` (1), `kind` (2), `site` (3), `away` (4, flag), `label` (5, bytes, repeating) | record |
| 12 | `site`, repeating, one for each host of `site-of`; an empty field is no site | text |
| 13 | `copied`, cookies copied | 4 bytes |
| 14 | `element`, a record below | record |
| 15 | `label`, repeating: what the host keeps with the request's session, or with the scope in a `session-list` result | bytes |

A page record holds `url` (1, text), `title` (2, text), `site` (3, text,
absent when the main frame has no site), `sites` (4, text, repeating, sorted
by bytes and distinct; an empty field stands for every frame with no site),
`away` (5, flag) and `tls` (6, flag). `sites` holds the site of every frame,
the main frame and subframes alike, that the session held at any moment of
the operation. An away page's `url` and `title` are empty, and its result
carries no `text` and no `png`. A page is away exactly when a locked-down
session's main frame is off its bound site, and the harness takes a page that
says otherwise as the host's fault, whichever operation it answers. A result
of a session that an agent of the harness closed while the request was on its
way ends that operation as `session-ended`, and is no fault. A main
frame with no site, as `about:blank` or a `data:` document, is off the bound
site, so such a page is away, and a result from a session whose main frame
has committed no document carries no page. `tls` is present exactly when the main frame's
committed document loaded over `https` with a certificate WebKit accepted with
no exception; the host never accepts a certificate that WebKit's default
evaluation refuses.

An account record, carried on every result from a locked-down session, a
refusal included, holds `input` (1, flag), `sign-on` (2, flag) and `site` (3,
text, repeating). `input` is set once the person has had input in the session,
by a hand-off or in the window that Activity opens for it, or the host has
answered a request for a credential in it, before the input or the answer has
any effect. `sign-on` is set once a navigation in the session went to an
address that the device's enterprise sign-on may authorize; a read-only
session refuses such an address. `site` holds the sites of the frames shown
while the person had input, and every site the session was away at since it
held account data: since `input`, `sign-on`, or a request with the flag that
says it holds account data. Nothing in the record is taken back while the
session lives. The harness takes a result from a locked-down session with no
account record as one after the person's input, with every site among its
sites.

An element record, from `describe`, holds `role` (1), `tag` (2), `input-type`
(3), `autocomplete` (4) and `name` (5), all text, and the flags `submit` (6),
`form-password` (7), `form-one-time-code` (8) and `form-card` (9).

A result of `session-open` carries `opened` and the page of the first load. In
a locked-down session, `opened.site` equals `page.site` unless the first load
went straight to another site, and then the page is away. A read-only
session's `opened.site` is the site of its first address. Every ok `get url`
carries `url-ref`, minted for the committed address, and `text` with the
address unless the session is away. `session-list`, `session-close` and
`keep` carry no page. `handoff` is present on every ok `handoff`, and on an ok `sign-in`
exactly when it is from `owner`.

A refusal's `message` may quote the page or its address. The harness passes
one to an agent only from a read-only session, under the label of the page
beside it, and replaces any other with fixed words of its own.

**The person's display.** With the feature `display`, the harness sends the
host each receipt and each cited passage of the scope's runs (contract D), and
the host shows them in Activity beside the sessions. A host is the person's
display and reads them under R-display, so they carry their labels only as the
bytes the harness gives them, which the host keeps beside them and never
reads.

### Labels in the kernel and the loop

The labels of §13.13.19 need two atoms that the kernel's `Label` holds as
confidentiality atoms, each a conforming implementation of §4.1.2:

1. **`Resource{class, subject, scope}`.** Every clause of the person's that
   this design names is one: `web-account-data`, `released-to-site`,
   `browser-task`, `url-address`, `card-number` and `web-session-authority`.
   Its scope maps names to strings, such as `site` or `browsingScope`.
2. **`Caveat{kind, source}`**, whose source is a web page named by its site.
   A page's two caveats are clauses of one such atom each.

Two things the loop does with them, each a requirement of module 26:

- **Ceilings by listing.** BD22 gives the main agent a ceiling that admits
  `web-account-data` and `released-to-site` of the person at every site, and
  allows an implementation whose ceilings hold atoms and no patterns to list
  them: trusted code adds the two atoms for a site to the main agent's ceiling
  when it opens a locked-down session bound to that site or searches the
  person's data for it, from the operation's site-typed argument, for the run's
  person only, and never removes one. The loop lets a mediator add atoms to
  its session's ceiling in exactly this way, and records each addition as an
  event (AGENT-60). A child that a provider starts takes, beside its profile's
  ceiling, the atoms the provider lists for it, which must be within the
  parent's, apart from a page's caveats, which answer to the child's
  observation policy, and what a finder reads (both below): a logged-in agent on `s` takes
  `web-account-data` at `s`, a consent checker for an action at `s` takes
  both of `s`'s atoms, and every agent of a run takes the scope's
  `browser-task`. So before a provider asks
  for children it lists in its own session's ceiling each atom of a site that
  they list. A main agent lists any, as BD22's patterns admit them at every
  site, and its sites are the site-typed arguments of the operations that ask
  for the children. A job lists one only where its ceiling already admits the
  atom beside `User(p)`, so that a run confined to a site its starter holds
  account data of, and that site's consent checker, may list it. Trusted code
  puts these atoms only beside `User(p)`, so the job may then read no clause
  it could not read before.
- **Children that read beyond their parent.** BD22 bounds each subagent's
  ceiling by the main agent's, fixed when it starts, and lets a node read more
  than the node that started it only where what it returns passes a rule that
  releases it, or returns as a reference the starter holds and does not read
  (§13.13.19.4). A request says which of its children are such a child, and
  for which person, and the parent records it with the child's start
  (AGENT-60). The atoms are listed for the person of the run and for no one
  else (BD22), so the loop refuses a request whose person gave none of the
  direct commands the provider was given, and the audit refuses such a
  start. There are two:
  - The **finder** is §13.13.19.13's model call with no tools and no session,
    which reads the hits of the person's data for a need, `User(p)` among
    their labels, which BD22 keeps from the main agent. What it returns is
    the candidate alone, which a release rule labels before the main agent is
    shown anything of it. Its request says it returns to a release, and lists
    `User(p)` and the caveats of what pages wrote among the hits. The loop
    starts such a child only where it can do nothing but return what it
    read: its profile offers it no provider's tool and no loop tool but
    `finish` and `submit_result`, and its model no tool of the service's own.
    Beyond its parent's ceiling it lists only `User(p)`, the atom R-need and
    the declassifiers release on (§13.13.19.13), and no other atom of the
    person's, since no rule releases a clause admitted only through one.
  - A **browsing run's main agent**, a reading run's among them, admits the
    person's account data and released values at every site, whatever its
    starter admits, and its starter reads its answer only where its own
    ceiling admits the answer's label. Its request says it is a run, and its
    provider lists those atoms site by site as BD22's listing does. The
    audit takes a run's reason only for a child whose profile is of the
    `run` role that a `job` provider asked for, or of the `reading` role that
    a `run` provider asked for.

  Every other child, the consent checker among them, whose verdict gates an
  action with no release between, lists nothing beyond its parent's ceiling
  but a page's caveats, from its start or later. The loop refuses a child
  whose request lists more. What a child's own mediators list later, the loop
  takes on their word as it takes any mediator's (AGENT-60), and the audit
  bounds it: what the parent recorded at the child's start, and everything
  the child's events list, is within the parent's ceiling as that start
  lists it, but a page's caveats and what the recorded exception admits
  (AUD-23).
- **An observation policy.** A clause whose alternatives are all caveats
  answers to an agent's observation policy rather than to its ceiling
  (§13.13.19.4). A profile states the caveat kinds its agent may observe, and
  the loop tests caveat clauses against that list and every other clause
  against the ceiling, before a model is shown an outcome (AGENT-27). The
  loop's ceilings stand for the list by listing a page's caveats, and a
  clause that holds a caveat beside other atoms is judged against the ceiling
  without its caveats, so a listed caveat admits a clause of caveats alone and
  no other. Every browsing role admits both page caveats. The main agent's
  narrower policy is carried by its tools ("Where the code departs"). So the
  comparison of a child's ceiling with its parent's leaves out the page
  caveats the provider lists for the child: the judges of an action on a
  session the run took over from an earlier job read the caveats of its page,
  which the run's main agent has not read.

With these, the loop's own tests decide every flow of this design: a model
is shown an outcome only within its ceiling and its observation policy
(AGENT-27), and a call's input goes to a site only where the kernel finds the
call's label flows to the destination's (AGENT-56).

### Agents that code starts

The rules start subagents that no model chooses: checkers by tier, the
consent checker, the finder, and reading runs. A model starts the rest:
research and logged-in agents, by asking a question with a schema of its
choosing. In every case code checks the start, and the child is a run of the
loop with records, limits and a ceiling of its own, never a model call inside a
tool (AGENT-44).

So the loop gives a provider one more capability in a call, beside the
session's files: it may ask the loop to start a child run of one of the
session's child profiles (AGENT-57, a new requirement of module 26). The
request names the profile; gives the child's prompt as parts of the role
context, each with the label the provider states for it, which only a mediator
may state; names the handles of the session that the child is to hold; gives
the schema the child owes, in place of its profile's; and may ask that the
turn's direct commands be added to the prompt with their labels, as context,
for a consent checker. The loop tests the profile's ceiling against the
session's, each prompt part and each handle against the child's ceiling
(AGENT-39, AGENT-40), records the child under the call (AGENT-43), counts it
in the session's limits, and cancels it with the call. The child carries the
call's evidence only where the call's effect class is not `read`. The
child's return, checked against the schema (AGENT-42), goes to the provider
with the child's conversation label, and never to the parent's model. The
provider decides the call's outcome from it.

The browsing provider's tools that start children are these:

| Tool | Agent | Starts |
| --- | --- | --- |
| `start_browsing` | The job's agent | A browsing run, with its task text and released values |
| `ask_agent` | The main agent | A research agent on read-only sessions, or a logged-in agent (a reader where the question holds a released value) on one locked-down session, with the main agent's question and schema |
| `browser_act`, `browser_sessions` | The main agent | The consent checker, and the checkers that rule 8 picks |
| `state_need` | The main agent, or the starter | A finder, or a reading run for a need with `at` |

A child holds a session by its handle. The provider names each session it
opens as a referent of its outcome (TOOL-6), whose identity holds the scope and
the session's name, so the main agent passes it to `ask_agent` by handle, and
the child's own browsing provider reads the scope and the session from the
reference position of its tools (AGENT-36). A provider refuses a session that
is not in its scope, and the host refuses a name that is not open there.

The deployment's configuration holds the profiles: each role's ceiling, its
tools, and the model that runs it (AGENT-44). The browsing provider refuses to
open in a profile whose role's ceiling or tools differ from what rule 2 and
rule 9 give that role. Labs keeps the reference profiles with the provider,
and its tests run them.

### Consent

A direct command is a prompt part with accepted evidence: the kernel's
`PromptSlotBound` record, which binds the kernel's name, the person who gave
the command, the surface that captured it, the role, and the digest of the
part's bytes (AGENT-50). A capture authorizes one turn. The browsing run is a
child of the job's agent, so its calls carry the evidence of the job's turn
(AGENT-55). That evidence is the run's consent:

- **Requests.** Each part with accepted evidence is one request. The consent
  checker is shown each under a name, `request 1`, `request 2` and so on in
  the order the person gave them.
- **Messages.** A message added to the run in flight (`turn.message`) with
  evidence of its own adds a request from the step at which the model
  receives it (RUN-7). A message without evidence adds nothing.
- **A request that a pattern files.** The worker binds as a direct command the
  part of a request that carries the person's integrity (RUN-15). A request
  filed from words the person wrote, such as a kept task that runs on a
  schedule, therefore gives consent over exactly those words, for that one
  request. Its consent ends when the request stops being live: the worker
  cancels the run (RUN-15, step 3), and its calls carry the evidence no longer.
  No separate standing grant exists.

The consent checker answers with the name of one request or `none`, and the
harness takes only the name of a request whose evidence the call still
carries. The receipt names the capture that request's evidence holds. A turn
with no accepted evidence does not browse: `start_browsing` changes what the
browsing run may do, so its call is not `read`, and the gate refuses it
without evidence (AGENT-30).

R-prompt (rule 9, point 6) is applied as each part enters the context. A
profile that may start browsing runs names the browsing scope's
`browser-task` class, and the loop adds `Resource{class: "browser-task",
subject: p, scope: {browsingScope}}` as an alternative to the person's clause
of each part whose evidence it accepted, where `p` is the evidence's subject
(AGENT-58, a new requirement of module 26). The job's agent may then start a
browsing run whose prompt carries that label, which the main agent's ceiling
admits.

### Searching the person's data (contract C)

The person's data is rows in the person's spaces, and the row server's own
search ([module 15](compiled-row-runtime/15-search.md)) finds them. The
browsing provider calls that search itself, so that the declassifiers run in
the harness over its hits; no model sees the hits. Each hit carries the label
of its row. The search's hits and their facts are those of contract C, below.

### Browsing scope

The scope is the harness session of the job's agent, so that a later turn of
the same conversation finds the sessions an earlier turn kept. Its name in
labels, `browsingScope`, is that session's identifier (AGENT-58). Its
identifier on a channel is the first 16 bytes of the SHA-256 of the
provider's key's DID and that session's identifier, so that every provider of
the conversation's runs derives it, a provider reopened for a later turn
(TOOL-1) included, and no other harness of the person derives it. A reading
run's scope is 16 random bytes.

The host holds the scope's sessions, and with each the bytes the harness gave
it with `keep`. The harness keeps there, after every operation that changes
it, the session's label, and for the scope the label of which sessions there
are: the join of the main agent's context at every opening and closing. A
browsing run that starts in a scope with sessions already open lists them with
`session-list`, and takes each session's label from what the host kept. That a
session is away is page state, which the list does not label, so the run asks
a session the list says is away for its address with `get url`, whose result
carries its page's label; an action that waits for the session to come back is
then refused at the code checks under that label, as rule 6 refuses one in a
session that went away in the run. So
the record of a scope lives exactly as long as its sessions, in the one place
they live, and the harness keeps nothing on disk for it.

The scope ends when its harness session closes, and, for a session that the
worker opened for a request, when that request stops being live. The harness
then sends `end-scope` on a channel of the scope. The person may also end a
scope's kept sessions in Activity, and the Weaver ends every session when it
quits. A harness that ends without sending `end-scope` leaves the kept
sessions to the person's End control, which the Weaver shows while they are
kept (rule 12). Read-only sessions end with the browsing run that opened them.

### The earlier path

CFS runs labs' TypeScript runner at the labs version it pins, from before the
runtime was replaced, and that runner speaks the earlier JSON protocol
("contract B") to the Weaver through CFS's `/agent-job-browser` relay. The
Weaver keeps that path, unchanged, beside the new link, until CFS runs
`cf-harness`. [The record of this document as of the TypeScript
runner](../history/specs/agent-browsing-sessions-typescript-runner.md)
describes that protocol. Removing the path then removes
`AgentBrowserProtocol.swift`'s JSON reader, `AgentBrowserStream`, and the
CFS relay's commands, and nothing else.

## Contracts between repositories

### A. Site

Section "Terms" defines the site. Only the Weaver computes sites, and only
the Weaver keeps a copy of the Public Suffix List. The Weaver reports the
sites of every page in results. When the harness needs the site of any other
host, for example a mail sender's domain in a declassifier, it asks the
Weaver with `site-of`. Nothing else holds a copy of the list.

### B. The link and the browser protocol

"The link" and "The browser protocol", above. Labs and the Weaver each test
their reader and writer against one vector file,
`runtime/core/harness/browsing/vectors.txt`: each line is a message as
lowercase hex, a tab, and what it means, and each side reads every line and
writes every line it can.

### C. Searching the person's data and releasing it to a site

**What the holder of the person's data gives.**

- The person's data is rows in the person's spaces, which connectors write
  through trusted ingest. A pattern of the person's home space exports a search
  of those rows (`searchText`, [module 15](compiled-row-runtime/15-search.md)),
  and the browsing provider calls it as a client of the row server, through its
  `Search` (`harness/browsing/src/release.rs`). Each hit carries its source,
  its `kind`, a mail's subject and text or a detail's `value`, its label (the
  person's clause `User(p)`, plus both caveats of the party that wrote it on
  text another party wrote), and the facts the declassifiers need, which
  trusted ingest recorded on the row:
  - mail: the From domain, whether the person sent it, and whether the
    receiving server recorded a DMARC pass aligned with that domain, read
    from the sealed copy of the message;
  - a text message: whether the person received it, and whether it was
    clipped (shortened, or starting or ending with an ellipsis);
  - a detail: `email-address`, `phone-number` or `postal-address`, its
    `value`, and whether it is the person's own.

  The search also says, for each source it may read, whether it read it, did
  not answer, or did not ask it because the person switched it off or never
  connected it, so that the harness can tell a missing source from an empty
  one, and whether it stopped short of every hit. No agent ever sees that
  status; the receipt of a need names it (contract D).
  Until a connector writes a source's rows with these facts, no hit that needs
  them is released, and the harness reports the source as missing. No
  connector writes mail or messages into spaces yet, so a deployment has no
  `Search`, and `release_search` answers that no connected source can be
  searched.
- No component drops a `web-account-data`, `released-to-site`,
  `browser-task` or `web-session-authority` clause when it stores or
  forwards a label (CFC §13.13.19.2).

The holder computes no sites and runs no declassifier.

**What the harness does.**

- The harness runs the declassifiers, as trusted code, over the hits that
  the search returns, for a release to a site S that a locked-down session
  reported. A hit with no label, or with no clause of the person's
  data, is withheld.
  - `my-identity`: the person's own email addresses and phone numbers;
  - `site-correspondence`: mail whose From domain has the site S, by
    `site-of`, with an aligned DMARC pass, that the person received and did
    not send, and never from a free mail provider or a shared platform; or
    the code from a received, unclipped text message whose text ends in the
    WebOTP form `@<host> #<code>`, with no embedded host after it, where
    `<host>` has the site S by `site-of`, releasing only the code;
  - `called-for`: the person's own details that a request's words plainly
    call for, by explicit delivery wording, in words that hold no negation. For
    example, "buy foo and ship it to me" calls for the shipping address.
- A declassifier that releases a hit adds `released-to-site(S)` as an
  alternative to each clause of the hit that has `User(p)` among its
  alternatives, keeps that clause's other alternatives, and leaves caveat
  clauses as they are (§13.13.19.8). A hit with any other clause is withheld,
  and so is a malformed one, such as a clause with a caveat or an expiry
  among its alternatives. No declassifier's rule covers a value read in a
  signed-in session, so a hit whose clause holds the person's account data is
  withheld too. It adds
  `ifc.integrity: [ReleaseDecided{declassifier, site, valueDigest, intentId}]`,
  where `intentId` is the capture of the request the release rests on.
- What the main agent sees of a release is the released hits, each as an
  opaque value reference with `release`, `kind` and whether it can be entered,
  and `missing: [{ declassifier, source, reason }]` for every source a
  declassifier needs and search does not have: words the harness fixes. It never
  sees a count of withheld hits or any per-source status. Every answer, an empty
  one, a report of a missing source and a failure included, carries `User(p)`
  with the alternative `released-to-site(S)`, and the caveats of every hit
  searched. So a main agent that has searched for S acts only on S from then
  on. An answer that a hit with any other clause took part in, someone else's
  data, a space's, or a value of the person's that does not name them as a
  reader, is withheld whole, as is one with an unlabeled hit.
  `AnswerReleased{person, site, intentId, structureDigest}` is the
  evidence, bound to the answer. The holder's own words never reach the
  main agent. For a browsing run, the search reads only the sources whose
  hits carry what a release reads, of those that are connected, so the harness
  names none. When none is connected, the main agent is told that no connected
  source can be searched.

A released hit of the code, identifier or called-for kind carries a `value`, the
text to enter. Mail that names one number of four to eight digits as a code, with no other such
number standing alone in its subject and text, releases that number as its value,
and nothing else of the mail. Any other released mail hit has none. It can be read
only by a reader: a logged-in agent on S with no `scroll` (§13.13.19.4), which is
what any question is put to once the main agent's context holds a released value.
The reader's answer carries `released-to-site(S)`, S's account data and the
caveats, so the main agent can enter it only on S, under rule 6.


### D. Receipts that make a run inspectable

For each of the following, the browsing provider makes one receipt:

- each subagent it starts, with the role, the session, the question and the
  schema;
- each typed answer;
- each sign-in and each hand-off;
- each proposed action, with every verdict and the outcome.

A receipt is in the raw output of the call that made it, so it is in the
harness's records and every export of the session (RUN-18), and the audit
reads it there. The provider also sends it to the host as a `receipt` message
of the browser protocol, where the host has listed `display`, so that Activity
shows it beside the sessions.

- Every receipt has `type`, `at` (milliseconds since the Unix epoch), `run`
  (the identifier of the harness run that made it), and `label`. An
  answer's receipt carries the label of what its subagent read, an
  action's the label of what its outcome was decided from, the checkers'
  reading included, and a need's the label of the outcome its agent was told.
  The provider joins to every receipt the label of the main
  agent's model context when it was recorded, which covers a question or a
  goal the main agent wrote. Each receipt is one of:
  - `{ type: "subagent", id, role: "research" | "logged-in" | "reader" | "checker" | "consent-checker" | "finder", session?, question, schema }`
  - `{ type: "answer", subagent, status: "answered" | "no-answer", value? }`
  - `{ type: "action", id, session, site, action, from?, reason?, goal, tier?: "ordinary" | "elevated", proposalDigest?, actionDigest?, verdicts: [{ by: "consent" | "goal" | "scam" | "side-effect", verdict: boolean | null }], consent?, outcome: "performed" | "refused" | "failed", handoff?: "done" | "declined", refusedAt?: "code-checks" | "consent" | "describe" | "checkers" }`

    `consent` is the capture of the request the consent checker named as
    covering the action. The consent verdict is `true` when it named one whose
    evidence the call carried.

    `proposalDigest` is the SHA-256, as hex, of what the consent checker judged:
    the receipt's `id`, which no other action shares, with the goal, operation, a
    sign-in's `from`, a hand-off's `reason`, session, site, address, element, key
    and value. `actionDigest` is that of `proposalDigest` with the facts
    `describe` reported, which the checkers judged. A `subagent` receipt whose
    question quotes a released value holds fixed words in place of the question.

    A sign-in, a hand-off and a `session-open` are actions too: `action` is
    `"sign-in"`, `"hand-off"` or `"session-open"`. A sign-in names its route in
    `from`, `"own-profile"` or `"owner"` as the `sign-in` operation does, and a hand-off names its `reason` as
    the `handoff` operation does. `handoff` says how the person ended a hand-off,
    or a sign-in from `owner`. There is no separate receipt for either. Route 2 of signing in is a sequence of ordinary actions.
  - `{ type: "start", task, needs, outcome: "started" | "refused", basis?: "prompt" | "assessed", refusedAt? }`,
    one for each start of a browsing run (BD33): its task text, or the words
    that say it carries the person's requests; the needs its starter supplied;
    whether it started; and whether R-prompt covered it or the consent checker
    assessed it.
  - `{ type: "need", need: { what, level, schema, why, to, at? }, outcome: "released" | "none" | "refused" | "failed", reason?, evidence?, leftOut? }`,
    one for each need the main agent states with `state_need`, as code checked
    it. `refused` is a need with no basis, one after the run's last release
    to its task, or one whose search the command host refused or that read data
    not the person's alone; `failed` is one whose search did not complete,
    or in which nothing was found while the search had not read every source
    it asked or had cut its hits short (`source-unanswered`, or `source-unread`
    where it read none).
    `reason` says which. For `none`, `leftOut` lists the sources the search
    did not ask because the person switched them off or never connected them,
    each as `{ source, reason: "switched-off" | "not-connected" }`. `evidence` holds
    the atoms of the release, which carry a digest of the value and never the
    value. A finder's `subagent` receipt holds fixed words in place of its
    question, which quotes the person's data. A need with `at` is also
    refused where the host keeps no minted scope (`reading-unavailable`), or the
    stating agent holds a clause the person may not add to or one scoped to
    another site (`label`), and fails (`search-failed`) where its reading run
    failed.
  - `{ type: "reading", id, scope, site, need, task, evidence, outcome: "found" | "none" | "failed" }`,
    one for each reading run ("Reading runs", below): its own run, the scope
    minted for it, the site it read at, the need, the task text its main agent
    was given, the `ReleaseDecided` that released the need's text to the site,
    and whether it gave the need a value, found none, or failed, its session
    not opening at the site or the run ending in an error. It holds no value.
    Its label is that of the need's text joined with all the run observed,
    however it ended. The agents and actions of the run record their
    own receipts, as any run's do, with the reading run's `run`.
- A receipt never holds a checker's reasoning.

In a `receipt` message, a receipt is a record whose fields are the receipt's
named fields in the order the shapes above list them, numbered from 1:
`type`, `at` and `run` first, then the shape's own, and `label` last as bytes
in the kernel's encoding. A string is text, an enumeration is a word, `at` is
an 8-byte number, a digest is its 32 bytes, a boolean is a flag, a verdict is
the word `yes` or `no` and an absent field where it is `null`, a schema or an
answer's value is its JSON as text, a list repeats its field, and a record is
a record. A subagent's `id` is the call's identifier and the child's number
among the call's children, joined by a dot. The protocol module's vectors hold one receipt of each type. The
Weaver renders the receipts.

### E. The masked form of a card number

The harness and every holder of the person's words that compares them with
what the harness stores replace each payment card number with the same text.
CFS does so today (`src/lib/card_numbers.py`), and the harness's tests run
CFS's cases. Neither changes the replacement without the other.

- A card number is replaced by exactly
  `[the payment card number the person wrote, ending NNNN]`, where `NNNN` is
  the number's last four digits in ASCII, brackets included.
- Replacing is idempotent: masked text holds no card number, so masking it
  again changes nothing.
- A card number is 13 to 19 decimal digits, of any script Unicode gives
  decimal digits to (general category Nd), that start with a digit from 2 to
  9 and pass the Luhn check. They are written in one unbroken group; in
  groups of four, the last of one to four digits; or in groups of four, six,
  and five or four digits.
- Between every two groups stands a separator of one kind. Each separator
  mark is normalized before it is compared, so a mark written in any of its
  forms is that kind:
  - white space of any kind, and zero-width spaces and joiners;
  - a dash: a hyphen, a dash, a minus sign, or their fullwidth, small and
    ideographic forms, among them U+FF0D and U+30FC;
  - a dot: a full stop, a middle dot, or their fullwidth, halfwidth and
    ideographic forms, among them U+FF0E, U+3002 and U+30FB;
  - a slash, or its fullwidth form U+FF0F, a fraction slash or a division
    slash.

  A dot, a slash or a dash may have white space around it.
- A number is looked for at every group of a run of groups, so a card
  written after another number is found. Of a number printed in five groups,
  the shortest card number is taken.
- Numbers found in one run may overlap, as in `room 2028 4111 1111 1111 1111`,
  where `2028 4111 1111 1111` passes the Luhn check too. Overlapping numbers
  are replaced together, from where the first starts to where the last ends,
  by the words for each in order, with a space between. So no digit of any of
  them stays in the words.
- No ASCII letter and no decimal digit stands just before or after the run of
  digits, so digits inside an identifier or a hexadecimal digest are not
  taken for a card number, while a number written against Chinese, Japanese
  or Korean words still is.

## The harness's side

### Which runs browse

Nothing decides, before a job starts, whether it will browse (BD33 of the CFC
specification). A job runs as any job does, and its agent reads what its
ceiling admits, the person's data included. Where the agent judges that the
web would help with what the person asked, it **starts a browsing run** with
the `start_browsing` tool, which starts the browsing run as a child run of
the job's profile's browsing-run child profile ("Agents that code starts").
The run's main agent is a child of the job's agent, which is the run's
**starter**. The run's answer returns to the starter with its whole label,
and the starter observes it only where its own read ceiling and observation
policy admit that label.

- A job may start runs when its profile offers `start_browsing` and names
  the browsing-run child profile, a browser host of the person answers a
  channel, and the turn holds a direct command of the person (rule 7). The
  person is the principal of the provider's delegation chain, the issuer of
  its first link, or with no chain the provider's own key, the person's
  (`reach`, above), since the row server reaches a host of that principal
  and no other, and the account data the provider labels is of that host's
  sign-ins. A direct command whose evidence names another subject is none of
  the person's: the provider shows it to no consent checker and takes no
  consent from it. A turn with no command of the person's mints no job
  intent, so the provider refuses its start at `consent` before any child
  (BD25, §13.13.19.13). Another subject's command is text beside the
  person's words, which carries its own label, so a start beside it is not
  one R-prompt covers, and the consent checker judges it (BD33). Such a job
  has no other browser.
- The starter's guidance is fixed text, the description of `start_browsing`:
  look in the person's data first where the answer may be there; start a run
  where the web would help, whether or not the person asked for the web in
  words; do not start one where the task does not need it; and ask whether a
  reasonable person who gave the task would be surprised that it went to the
  web. The model judges. No rule over the person's words has a part in it.
  The loop tells the provider what the starter's context held beside the
  turn's direct commands: a part with no evidence and no label, and anything
  that carries a label of its own, an earlier turn or a tool's outcome among
  them (AGENT-57).
- **The start is a release** of its task text, which the sites the run visits
  observe, and it carries everything the starter has observed.
  - Where the starter has observed nothing but the person's words that its
    consent covers, and text fixed by the harness, R-prompt covers the task
    text, whether the person wrote it or the starter reworded it. The starter
    has then called no tool, and was given no prompt part without evidence
    and no earlier turn's context.
  - Otherwise the start is also a need to the task, which the starter states
    and supplies, and R-need releases it with a basis: what the starter holds
    has no caveat, or the consent checker judged the task text and the needs
    together against the person's words. The task text takes no `Generalized`
    evidence and counts toward no limit.
  - The label test of §13.13.19.8 applies to what the starter holds: a clause
    that is not the person's to add to refuses the start, and so does a part
    the starter was given with no evidence and no label, since nothing says
    whose it is and the label test withholds what has no label, as the harness
    withholds from the main agent a value that has none (§13.13.19.4). Both
    are refused at the label step, before any child starts. A clause scoped to
    one site, the person's account data there or a value released to it, is
    not released to the task: the main agent holds it as it is and is
    confined to that site, and the consent checker that judges the start is
    the one for that site. The main agent's ceiling lists that site's account
    data and released values from its start, as BD22's patterns admit them,
    and the job's provider lists them in the job's ceiling first ("Ceilings
    by listing"). A clause the main agent's ceiling does not admit refuses
    the start.
  - The main agent's observation policy refuses a task text that carries the
    material-risk caveat. So a starter that has read what someone else wrote
    gives `request: true` instead of a task text, and the provider refuses a
    task text from it at the code checks: the loop copies the turn's
    direct commands, oldest first, into the browsing run's prompt
    (AGENT-57), each with the label of what the starter holds, as the start
    carries it. That label holds the starter's material-risk caveat, which
    the main agent's observation policy under §13.13.19.4 refuses, so the
    main agent is given those words only because its observation policy is
    its tools, which admit both page caveats ("Where the code departs"): the
    provider lists the caveats of what it gives the run in the run's
    ceiling, as it does for every agent whose policy admits caveated text.
    The words are the person's own, which BD33 has trusted code copy for the
    main agent to read.
    R-need releases those words as it releases a task text the starter
    writes, so a start that is a need refuses them past 4000 characters. A
    payment card number in a task text the starter writes is replaced by words
    that say one was there.
- **Needs the starter supplies** (BD31's `from`). The starter gives what it
  found of the person's that the task needs, each as a need with its value.
  Code validates the value against the need's schema, the starter's run is
  named as what brought it to the need's level, and the value is released by
  the rule of the need's destination, with the label of what the starter
  holds. Where that holds a clause scoped to one site, the value may come from
  it, and no need is released. In place of a value, a need may name a site
  whose signed-in session shows it, `at`, and a reading run reads it there
  before the run starts ("Reading runs", below). A need to the task is
  counted toward the run's
  eight, whatever its outcome, and the main agent finds a released value in
  its first message, each string as a value reference. A value released to
  one site holds only strings, and the main agent finds each string as a
  value reference alone, with words that name the site and nothing of the
  value. So its context holds none of it, and it may still open that site's
  session, where it enters the value blind. A
  need to the task past the run's eighth comes to `none`, and its receipt
  records it as refused for the count. A payment card
  number in a string released to the task is replaced by words, and a value
  to the task that otherwise holds one is not released. A value to one site
  is released by its rule whatever it holds, as BD37 leaves a number in the
  person's stored data to the release's own rule. What a need says it is, the
  starter wrote, so the main agent is given it only where it could read a task
  text the starter wrote; otherwise it is given the values alone.
- The start, its task text, its needs, its basis and its evidence are
  recorded in a `start` receipt, and each need in a `need` receipt, whether
  the start went ahead or was refused. A job runs one browsing run at a time.
- A browsing run's main agent is given its task text and released values, the
  harness's own instructions, and nothing else of the job. Its tools are the
  harness's list, the same for every run. It has no fabric session and no
  workspace tool. Its answer is the final answer's text, labeled with
  everything it read (BD35). The starter passes it on whole, passage
  references included (BD34).
- **Messages.** A message added to the job's turn reaches the job's agent at
  its next step (RUN-7). A message that arrives while a browsing run works
  cancels the run, as `start_browsing`'s call is canceled with everything of
  the run (AGENT-18), and the agent reads the message when the call's
  canceled outcome returns. The agent gives a message to a browsing run on the
  terms of a task text: it starts a new run, which starts fresh with the kept
  sessions of the scope. What the person declined in a run stays declined for
  the rest of the turn.
- **Later turns.** A later turn of the conversation holds the earlier turns'
  context with its label (AGENT-49), and its browsing runs find the sessions
  the scope kept. A browsing run never goes on from an earlier run's
  transcript. Consent is never carried from one turn to the next.
- A console turn browses exactly as any turn does: its owner's typed words
  are a direct command where the console's connection may give one (RUN-26).

### The declassifiers and the release

The main agent's `release_search` tool
names a locked-down session, and the release goes to the site that session
reported. The provider calls the search endpoint and passes each hit through the
declassifiers. Each declassifier is a decision over the release (the site
and the words of the run's requests) and one
hit's facts, and over nothing else except the sites that `site-of` returns.
The words of a request that a pattern filed give consent to a release but
call for no detail, because they name a task rather than a delivery the person
asked for now.

- **`my-identity`** releases the person's own email addresses and phone
  numbers, from hits of kind `email-address` or `phone-number` that carry a
  `value` and `owner: true`.
- **`site-correspondence`** releases a code or message that the site sent the
  person.
  - A mail hit the person received, not one they sent, is released when the
    receiving mail server recorded a DMARC pass aligned with the domain of
    its From address, and `site-of` gives that domain the release's site.
    Mail from a free mail provider's or a shared platform's domain is never
    released, because every user of those sends from the same domain. A
    provider's domains stand under many public suffixes, so its site is known
    by the label before the suffix: `yahoo.co.uk` is Yahoo's as `yahoo.com`
    is. When the
    mail names a number of four to eight digits as a code, as "your code is 123456"
    does, and no other such number stands alone in its subject and text, that
    number is released in place of the mail.
  - A message hit the person received releases only a one-time code in the
    origin-bound form browsers read: the text ends with `@<host> #<code>`,
    optionally followed by ` @<embedded host>`, and the code is 4 to 16
    letters, digits or hyphens. `<host>` must have the release's site by
    `site-of`, and no embedded host may follow it: a browser enters such a
    code only into a frame of that embedded host inside a page whose top
    level is `<host>`, and no session of the run's has that frame. Search
    joins a message's lines with spaces, so the form is found at the end of
    the text rather than on a line of its own. A message shown clipped is
    withheld, because its end may be gone. The sender wrote that code for
    that site, so releasing it reveals nothing of the person's.
- **`called-for`** releases a detail of the person's own (`owner: true`)
  that a request's words plainly call for, where the person gave them in the
  turn. A contact's address is someone
  else's, so no words release it. A postal address is called for only by
  explicit delivery phrasings: "ship it to me", "send them to my home", "use
  my shipping address" and the like, in words that hold no word of negation
  anywhere, since a negation may stand many words or a sentence from what it
  negates. "Post it on my blog",
  "check the delivery status" and "book a table near my home address" call
  for nothing.

A released hit holds its source name, its `kind`, and what the site may have:
of mail its subject and text, otherwise the value alone as `value`. It
never holds the hit's references or extras, because a message's reference
can embed the other party's phone number and a mail hit's extras name the
person's accounts and correspondents. Its label adds the `released-to-site`
alternative to every clause that has `User(p)` among its alternatives, and
keeps that clause's other alternatives. A message row with a reader for each
participant, `anyOf(User(p), User(q))`, is such a clause, and so is a value
already released to another site. Every caveat clause is kept unchanged, with
no alternative. Text another party wrote, a mail message or a text message's
code, also carries both page caveats, whichever its label lacks. A hit with
any other clause is withheld: another person's `User(q)` as a clause of its
own, a space, or a resource with no `User(p)` beside it. The caveats do not
keep the hit from a page, because the egress ceiling for a web site admits
them (CFC §13.13.19.8).

The label test says only that the hit is the person's to release. What is
released is what a declassifier's rule above covers. None of them covers a
value read in a signed-in session, so such a hit is withheld whatever its
facts say. The harness knows such a value by its label, whose clause holds the
account data of a site beside `User(p)`.

The structure of the answer, which hits there are and the rest, carries
`anyOf(User(p), released-to-site(S))` and the caveats of the hits searched. A
well-formed clause with `User(p)` among its alternatives gains the release
and keeps its other alternatives, which the answer's own clause implies.
§13.13.19.8 searches only sources whose every clause is one of these two
kinds. The command host chooses the sources here, so an answer that a hit
with a clause of any other kind took part in is refused whole, and its
refusal carries that clause.

The released hit's `ifc.integrity` gains the evidence of the release:
`{ "type": "https://commonfabric.org/cfc/atom/browser/ReleaseDecided", "declassifier", "site", "valueDigest", "intentId" }`.
`valueDigest` is the SHA-256, as hex, of the released value's JSON with sorted
keys (`sourceSystem`, `kind`, and `value` or `title` and `snippet`). It is
the released value's only integrity: the hit's own describes the whole hit,
not what is released of it.

The main agent receives each released hit as an opaque value reference, with
`release` and its `kind`, which are words the harness fixes. The main
agent never sees the value's text. It may enter the reference into a page blind,
under rule 6. When the label of a question to a logged-in agent on S holds a released value, the harness gives that agent no `scroll`,
which makes it a reader (§13.13.19.4). Its remaining operations reach no
site, so its ceiling admits `released-to-site(S)`. A reading run's reader
keeps `scroll`: the only released value its question holds is its need's
text, which was released to S before the run started ("Reading runs").

The release also returns `missing`, one entry for every source that a
declassifier needs and search does not have, which the harness reads from
search's per-source status. A missing source is reported as missing, never
as zero hits. It returns `truncated` too, true exactly when search said
it stopped short, so that a partial search does not read as complete.
`missing` and `truncated` are in the structure that `AnswerReleased`
digests, beside the hits. The release says nothing about the hits withheld
or the person's other sources: it has no count of withheld hits, because by CFC
invariant 14 such a count would carry the withheld hits' labels, and no
per-source status. The tests run every declassifier against fixture hits, so
that each releases on the day its source exists.

`state_need` implements §13.13.19.13 of
[specs#125](https://github.com/commonfabric/specs/pull/125): the main agent
states a need with a schema that code checks, a finder subagent whose ceiling
admits the person's own data picks the value from what search returns, code
brings the value to the stated level and validates it, and R-need or
R-declassify (`stated-need`) releases it to the task or to one site. The
harness's README, "Browser sessions", gives the steps. A run's starter
states needs too, supplying their values ("Which runs browse", above). A need
with `at` is answered by a reading run ("Reading runs", below). A need whose
`from` names a passage (BD34) is not built yet. Each need to the task that
comes to an outcome, a value or `none`, counts toward the run's eight, and is
counted before its search. The count is kept in memory for each run, and the
value references for each job, so a resumed run starts a new count.

### Reading runs

A need may name, as `at`, an https site `s` whose signed-in session shows the
value (§13.13.19.13, BD36). `state_need` takes it as `at`, and a starter's need
as `at` in place of `value`. The harness answers it with a reading run, whose
main agent reads the value at `s`; code holds the rest:

- **Before it starts.** The need's text goes to `s`, so it is released there
  by R-declassify (`ReleaseDecided{declassifier: "stated-need", site: s}`,
  bound to the need's digest), and the label test applies: a stating agent
  whose context holds a clause the person may not add to, or one scoped to a
  site other than `s` (another site's account data, or a value released to
  another site, by the rule a starter's `confinedSite()` applies), states no
  such need (receipt reason `label`), and a context of caveats alone may. The need needs
  a basis whatever its destination, the consent checker's verdict naming `s`
  where the stating agent has read what others wrote, and a need to the task
  is counted. A host that did not list the feature `scopes` reads at no site,
  and such a need is refused before anything is counted (`reading-unavailable`).
  A starter that holds a clause scoped to one site starts no reading run, as
  it releases no value of its own.
- **The run.** The provider mints a browsing scope of 16 random bytes, tells
  the host with `hello` on a channel of its own that the scope is for a reading
  run, and opens one locked-down session in it at `s` itself, which sends `s`
  nothing but its own address. That session is the reading run's alone: the
  stating run's main agent neither lists nor names it, and the stating scope's
  label of which sessions there are does not take its opening. The first load
  carries the label of the need's text, as R-declassify released it to `s`,
  so it goes only to a verified audience, and the session holds the person's
  account data from it where that label holds their state (rule 9). A
  session the host does not bind to `s` is closed, and the need fails as below. The run is a child run that the provider asks
  the loop for (AGENT-57), and the `state_need` call is not `read`, so the run
  carries the stating run's evidence: its consent is the stating run's, and
  ends with it. Its main agent's task text is fixed words that quote
  the need's `what` and schema and name `s` and the session, and its context
  starts with the label of the need's text. Where that text holds what a page
  wrote, which the main agent's observation policy refuses, the agent holds
  the `what` and the schema as a value reference that it hands to the
  logged-in agents it asks, and never reads them; its task text then names
  the kind of the value in words code fixes. Its tools are `browser_sessions` (sign-in and
  hand-off; it opens and closes no session), `browser_act` and `ask_agent`
  (logged-in agents only, handed no value but that reference), each holding
  the session by reference. It names the answer that holds the value in its
  own result, which the child's schema fixes, in place of a `give_value`
  tool. A logged-in agent it asks holds a released value, the need's
  text, and so is a reader, which here may scroll, since that text was
  released to `s` before the run started. The two rulings this rests on are
  [specs#126](https://github.com/commonfabric/specs/pull/126)'s, and their
  deciding sites carry its marker.
- **The value.** The reading run's result names the answer that holds the
  value, by the identifier of the `ask_agent` call that returned it (`output`),
  and the field of a record (`field`); or says none was found (`found`). The harness takes the value from the
  answer, with each passage's text in place of its reference, so no main agent
  writes or reads it. Its label is the answer's and each passage's, which is
  account data of `s` and the page's caveats, joined with the label of the
  need's text, whose every clause it keeps: the need's text chose what was
  read, a passage carries the label of the agent that selected it (BD34), and
  CFC releases by adding an alternative, never by taking a clause away
  (§13.13.19.8). A run whose session does not open at `s`, or that ends in an
  error, read nothing that answers the need, and fails: the need comes to the
  error `search-failed` and no outcome, as for a search that did not complete,
  with no evidence, is not counted, and holds nothing for a site. The run's
  sessions are closed however it ends, one whose opening it stopped waiting
  for included.
- **The release.** Steps 2 to 4 of any need follow, with the reading run's
  logged-in agent as the author of `Generalized`. R-need or R-declassify
  releases the value, whose label then holds `web-account-data{p, s}` and
  `User(p)` beside the release; a value with account data of any other site is
  not released. The stating agent is given a reference to it whatever its
  form. The outcome carries what the reading run observed, released as the
  value is, and a `reading` receipt records the run.

### Passage references

A research, logged-in or reader agent may answer a leaf of type `passage`
with a run of text, at most 500 characters, at most 50 in an answer
(§13.13.19.13, BD34). The text must appear, white space aside, in what a read
of a page's content (a snapshot, or a `get` of its text or title) showed the
agent, on a page of one site with no frame of another; the harness finds the
latest such read and mints a passage reference holding the text as that read
showed it, line breaks included, that page's site, and the label of what the
agent had read joined with that read's. Where the read's white space would take
the text past 500 characters, it holds the text as compared, each run of white
space one space. Text no such read showed it, such as
a script's result or an address, is refused.

From its record of that read, and never from a model, the harness also gives
the passage the integrity atom that CFC BD34 names, `BrowserObserved` with
`view: "passage"`: `viewDigest`, which is `sha256:` and the 64 lowercase hex
digits of the SHA-256 of the UTF-8 text with each run of white space one
space; the site; whether the session was locked-down (`credentialed`);
`secure: true` where the host reported that the page loaded over https with a
certificate it accepted, which it reports for a locked-down session's page
only; `observedAt`, when the harness recorded the read, from the run's clock;
and `harness`, the `Builtin` `browser-passage-v1`. Each is that of the read
the text was found in. The atom says that this text was in what that read
showed, which the harness may have shortened, of a document of that site at
that time. It names neither the page's address nor a digest of it, which a
guess at an address could match. It does not say who wrote the text, that it
is true, that the run did not send it to the site, or that the site is an
authority on it, and the text does not carry `NetworkProvenance`. The atom is
bound to the whole text by its digest, so a value that repeats part of a
passage does not carry it.

The harness gives no atom to a passage read in a session that an agent of
the run may have put text into before the read: one it ran `evaluate` in,
gave input with `fill`, `type`, `select` or `press`, or handed to the
person, and a locked-down session the run took over from an earlier job.
A sign-in from `owner` is not among them: the person signs in in their own
profile, in a pane of its own, and the session receives only the copy, as
from `own-profile` (§13.13.19.3). The harness marks a session before
dispatch. It keeps the mark for the
session's lifetime because a page can bring back what was entered from its history or from the
session's storage. A run that needs a read the atom can vouch for opens a
new session. Such a passage keeps its text, label and site, but a reader
must not present the site as where the text came from.

A passage read by an agent whose context holds an assumed label (CFC
§14.2.2) is marked `labelAssumed`: its label is then only what is known of
the label. A browsing run a job's agent starts, a checker given the asker's
`context`, and a reading run each start with the starting agent's mark,
since what they are given is labeled by what that agent knows of its own
label. The harness stores each passage, and each result's label, with
whether it is assumed, `true` or `false`.

The passage also keeps the page's address, without its fragment or any user
name or password, labeled
with the passage's label and the `url-address` clause of the site (CFC BD24),
since an address can hold an account's identifier or a signed query. The
person's display admits that clause, so it can link to the page; no other
reader does. It is the address the host reported, which a page's script can
set by `history.pushState`. Where the host reported only the page's origin,
as it does for a document opened from a handle's value, or where the harness
cannot parse the address, the passage keeps no address.
In the [Rust provider](../../runtime/core/harness/browsing/README.md), a
role calls `browser_passage` with just the text. The loop considers the role's
admitted text, DOM and title views, newest first. The provider keeps each
selection in the private tool outcome. Its `label_assumed` field covers both
the text and its address. A fresh connection starts a separate session.
The trusted host reports interventions on other surfaces before the next
read. The signed export's `cited_passages` projection resolves references
from the run and its children and keeps each result's assumption mark.

The main agent asks for one with a `{ "type": "passage" }` leaf. The main agent holds the token and never the text: its
own label takes the presence of the token, as with any typed answer.

The token is valid in one place, the main agent's answer to the person, where
it is written `[[passage-<id>]]`. Each of the main agent's browsing tools
refuses an input that names one, in any case and spacing, so a passage goes
into no question, action, need, address or search. A passage is kept in the
raw output of the `browser_passage` call that minted it, with its label, so
the session's records and every export hold it, and the export's
`cited_passages` resolves those an answer cites, once each, in the order first
cited and at most 50 of them. When a browsing run completes, its starter's
provider sends the host a `passage` message for each passage the answer cites:
a record of `ref` (1), `site` (2), `text` (3), `address` (4, text, where the
passage has one), `observed` (5, the `BrowserObserved` atom, a record of its
fields in the order BD34 lists them, where the passage has one),
`label-assumed` (6, a flag), and `label` (7, bytes). A passage without
`observed` is read by its label alone, with no claim of where it came from. A
browsing run's answer is its text, since such a run has no result schema. The
Weaver shows each
cited passage as plain quoted text beside its site, with a description of the observation where the atom is present,
without attributing authorship to the site; a token with no entry shows a fixed placeholder. A
later job of the same person that reads the answer may read a passage's text
and its `BrowserObserved` where its ceiling and observation policy admit the
passage's label, which keeps the page's two caveats; reading takes the label
(CFC BD35). It does not read the address, which the atom does not name.
Otherwise it sees the bare token.

### Receipts

The provider makes the receipts of contract D. The raw output of each call
holds, as `receipts`, every receipt the call made, in the order it made them.
The loop stores each in the
raw output of its call, with the call's outcome and its label, and every event
of a session with the label of the model context it was written in (RUN-10).


## What each repository builds

### Labs

One pull request, in this order of dependency:

1. **The kernel.** The `Resource` and `Caveat` confidentiality atoms ("Labels
   in the kernel and the loop").
2. **Identity.** The **Browse** part of a delegation's scope (IDENT-6), in the
   identity crate's signed encoding, absent from every scope that does not set
   it.
3. **The link.** The `browser-host` feature in the protocol crate, and the
   relay in the server host beside presence, with its bounds in the deployment's
   configuration ("The link").
4. **The loop.** A child run a provider asks for (AGENT-57), the
   `browser-task` alternative on direct commands (AGENT-58), card numbers held
   by reference in the person's words (rule 15, AGENT-59), ceilings that a
   mediator lists (AGENT-60), and an observation policy for caveat clauses,
   each a requirement of module 26 that names no tool.
5. **The browsing provider.** `runtime/core/harness/browsing/` speaks the
   browser protocol on channels it opens through the row client, and holds
   every rule of the harness's side: the tools of each role, the steps of rule
   6, the checkers by tier, consent, the declassifiers, needs, reading runs,
   passages, card references and receipts. The single-site page provider,
   its loopback TCP host and its JSON framing are removed.
6. **A stand-in browser host.** A host in Rust, in the browsing crate's
   tests, that speaks the browser protocol over a real channel through a real
   server, with stand-in pages, so that every rule of the harness's side has a
   test that runs end to end without the Weaver. The conformance kit links no
   harness crate but the records crate (HTEST-8), so the host is not the kit's.
7. **The specifications.** Modules 22, 26 and 27 state what items 2 to 5
   change, and the conformance statement lists the new tests.

### The Weaver

One pull request:

- **A row-protocol session.** The handshake of module 17 (`challenge`, `open`,
  `welcome`), with an ML-DSA-65 device key in the Keychain and a `represents`
  delegation from the person (IDENT-10), and the `browser-host` messages. It
  reads and writes every vector of `runtime/core/protocol/tests/browser-host.txt`
  that its messages use.
- **The browser protocol.** A reader and writer of the messages of "The
  browser protocol", tested against the vector file, as a transport for the
  existing `AgentBrowsingStore`, so that the session host, its reducer and
  every rule of a session's kind serve both paths unchanged.
- **The scope's record.** `keep`, `end-scope`, scopes named by 16 bytes, and
  the `session-list` result with what was kept.
- **The display.** Receipts and passages from a channel shown in Activity, as
  they are from a CFS job's record today.

It keeps the earlier path unchanged ("The earlier path").

### CFS

Nothing. CFS's relay, `agent.job-browser-result` and
`agent.job-browser-detach` serve the earlier path until CFS runs `cf-harness`,
and are then removed.

## Where the code departs from the CFC specification

§13.13.19 of the CFC specification records the rulings this design follows,
as specs#113 merged them and as specs#118, specs#125 and specs#130 have since
changed them, and with BD37 and BD38 of the pending
[specs#126](https://github.com/commonfabric/specs/pull/126). The code at each
point below carries a `SPEC-PENDING` marker naming specs#126, which takes these
points up, or, for what a web fetch stores, sends and shows, the pending
[specs#167](https://github.com/commonfabric/specs/pull/167), which holds WF6
to WF8. Each stands until the code or the specification changes.

The earlier TypeScript code departed in more places, because its runner kept its own
records where the runtime now has mechanisms. These departures no longer
apply: the job intent is the prompt's `PromptSlotBound` evidence, which the
kernel checks and which binds the person, the surface, the role and the
digest of the words; no standing grant is decided apart from the request that
carries the person's words; and the labels of §13.13.19 are the kernel's own
atoms, so every flow is a test of the kernel's.

- **The job intent is the prompt's evidence.** §13.13.19.7's `JobIntent`
  names the job and the browsing scope. The evidence names neither: the
  harness binds both by the session the evidence was accepted in, and a capture
  authorizes one turn of one session (AGENT-50), which is the bound
  §13.13.19.7 states.
- **A search that reaches another kind of source is refused whole.**
  §13.13.19.8 searches only sources whose every clause has `User(p)` among
  its alternatives or is caveats alone. Here the holder of the data chooses
  the sources, and an answer that a hit with any other clause took part in is
  refused, where the specification would answer from the other sources. This
  admits less than the specification.
- **A starter that holds a clause scoped to one site releases no need.** BD33
  releases the start by R-need. Here a clause of the person's account data or
  of a value released to one site stays as it is on the start, and confines
  the run's main agent to that site, and no value the starter supplies is
  released while it holds such a clause, since the value may come from it; nor
  is a need read at a site, whose text would go there. This admits less than
  the specification.
- **The release is decided in the harness when the search returns**, not at
  the commit point where the value leaves for the site (§7.3.6.4). The
  released label travels with the value, and the harness checks it at rule 6,
  step 1.
- **Evidence is recorded rather than minted, where only the harness reads
  it.** The code enforces each guard directly, and the receipts record every
  verdict with the digests of what it judged. `AudienceRepresents` is the
  host's check, as it delivers an operation, that the page loaded over
  verified TLS (contract B). Of the evidence atoms,
  `ReleaseDecided`, `AnswerReleased` and `BrowserObserved` are minted. BD38 of
  specs#126 allows this.
- **A node reference is checked against its document after consent.** The
  host checks it when `describe` runs, which follows the consent step, where
  §13.13.19.9 puts it in step 1. A refusal there delivers nothing to the page.
  BD38 of specs#126 allows this.
- **Withheld hits can take a released hit's place.** The harness releases from
  the hits that search returns, at most 100. When more match, which hits those
  are depends on hits that are withheld, so the released hits can depend on
  them too (CFC invariant 14). Search has no way to page past 100.
- **The release rests on facts, not on integrity evidence.** The declassifiers
  read `dmarcAligned`, `owner`, `sentByPerson` and the rest as data that the
  holder of the person's data vouches for, as a mediator, rather than as
  integrity atoms checked against a trusted provider (§5.6.3). A one-time
  code's destination is taken from the text its sender wrote, which only the
  sender's own origin-bound form makes safe. BD38 of specs#126 allows this.
- **The value reference carries the release, not its evidence.** The harness
  mints `ReleaseDecided` for each released hit, and the value reference keeps
  the site, the declassifier and the consent it names. The checks where the
  value is entered or handed to a reader read those fields, not the evidence,
  and nothing checks `valueDigest` again. BD38 of specs#126 allows this.
- **The main agent's observation policy is its tools.** The loop's
  observation policy admits or refuses a caveat kind for a whole outcome, and
  has no discharge of a caveat on one path of a value. So the main agent's
  policy admits both page caveats, and what keeps a page's prose from it is
  that every tool it has
  is the browsing provider's, which shows it only fields the harness fixes,
  typed values and sites. Each typed value and each site is what
  §13.13.19.5 lets it observe; a value the provider has no rule for is not
  shown to it. That rests on the provider rather than on the loop, and admits
  one thing the specification's policy refuses: the person's own words that
  trusted code copies into the prompt of a run whose starter gave
  `request: true`, which carry the starter's caveats, as the start does
  (BD33). BD33 names those words as what such a run is given, and does not
  say what label they carry; this design gives them the starter's, and the
  specification is to rule which label they carry and whether the main
  agent's policy admits it.
- **Card fields are judged, not refused.** Step 3 of §13.13.19.9 on main has
  code refuse an input that enters a value into a password field, or into any
  field of a form that has a field for card details. The harness refuses a
  value entered into a password field, as the host does (`owner-only-field`).
  An input into a card form's fields is raised to the elevated checkers,
  leaves the session holding account data (rule 9), and is performed if they
  pass, so that an agent enters payment details it has without a hand-off.
  This admits more than the specification on main, and is what BD30 of
  specs#126 rules.
- **A payment card number in the person's words is held as a reference.**
  R-prompt and BD28 let the words of a run's prompt reach every site a session
  contacts. The harness gives every model the words with each payment card
  number replaced by a reference instead, keeps the number out of everything
  it stores, and enters it only into a card-number field of a locked-down
  session whose page loaded over verified TLS (rule 15). That admits less than
  the specification on main, and is what BD37 of specs#126 rules.

This design follows §13.13.19 as specs#130 left it, at `2e443e07`.

## How a released code relates to "credentials never cross"

[Signing into a scraped site](https://github.com/commonfabric/cfs/blob/main/docs/development/reference/connectors/scraper-sign-in.md)
states that the service never holds a cookie, a password or a one-time code
for a site's sign-in. That rule is about the sign-ins of scraper connectors,
which only the Weaver's per-source data store holds. Agent browsing keeps it
for cookies and passwords: the Weaver copies cookies from the person's
profile into a session itself (rule 10, routes 1 and 3), and a password field
refuses every value in every session.

A one-time code is different in one respect. A code the site sends by text
message or email arrives as message content that the person's message and
mail connectors already ingest, and CFS already holds it as it holds any
message. Route 2 lets the harness release such a code, from a `search.query`
hit, to the one site it was written for, under the person's consent, and
only in the forms `site-correspondence` accepts. CFS still keeps no copy of
the code of its own making for the sign-in: no file, memory or log beyond
the message it already ingested. The reference document is to state this
exception.

## Where this departs from the web-substrate proposal

D6 of
[the web-substrate proposal](https://github.com/commonfabric/cfs/blob/main/docs/development/proposals/weaver-web-substrate/design.md)
rules out delegated agent jars, meaning copies of the person's cookies, and
open decision A-2 keeps the question open. This design copies the bound
site's cookies and local storage from the person's Weaver browser profile
into a locked-down session (rule 10, routes 1 and 3). That decision is the
brief's.
[`open-decisions.md`](https://github.com/commonfabric/cfs/blob/main/docs/development/proposals/weaver-web-substrate/open-decisions.md)
names A-2's owner, and this design does not record that owner's agreement.

A-2 set five constraints on any future delegated jar. This design meets
three and overrides two:

- *Pin the jar to a declared origin set behind a default-deny rule list.*
  Met in part. A locked-down session is bound to one site, and refuses an
  `open` off it before anything loads (rule 5). It does not stop a
  navigation that a page starts, or that follows a click, which is an open
  problem. The session is away until it comes back.
- *Forbid evaluate, fill and click on it.* Overridden for fill and click.
  `evaluate` is refused on locked-down sessions (contract B, `wrong-kind`). Fill and click
  are allowed, but only for the main agent, which never sees the page, and
  only after code checks, consent and checker agents (rule 6).
- *Never available to content-triggered dispatch classes.* Met: acting needs
  a direct command, evidence over words the person wrote (rule 7).
- *Name the origin in the wish receipt.* Met: every sign-in and action
  receipt names the session, and a sign-in receipt names its site
  (contract D).
- *Answer the zombie-session problem.* Met: the session's data store is
  non-persistent, ends with its browsing scope, and nothing survives a
  relaunch (rule 12).

## Problems an earlier attempt found, and how this design answers them

1. **One outstanding operation per run, in three places.** The browser
   protocol keeps one operation outstanding per session, not per run, and
   no program between the harness and the host holds a queue of its own.
2. **A run's read ceiling admits no signed-in label.** The main agent's
   ceiling admits `web-account-data` at every site (rule 9, ruling 4).
3. **CFS approximated the Public Suffix List** (`canonical/domains.py`). Only
   the Weaver computes sites, from the real list, and the harness asks it
   with `site-of` (contract A).
4. **CFS keeps no single record of the person's identifiers.** Making search
   find new kinds of data is work of its own, so `my-identity` reports its
   source as missing wherever the holder of the person's data gives no
   identifiers.
5. **Third-party sign-in leaves the site partway through.** Away ends when
   the session comes back to its site (rule 5).
6. **Locking after the navigation is too late.** Navigations that the agent
   starts are checked before they load. Those that the page starts are not, which
   is an open problem.
7. **Reading an off-site address leaks tokens and injected text.** The
   address is returned as a URL reference (rule 5).
8. **Eligible wants are context, not authority.** Only words that carry a
   direct command's evidence give consent (rule 7), and the declassifiers read
   no other words.
9. **The person's typed text was not checked against labels.** Every value
   entered into a locked-down session passes rule 6, step 1.
10. **Copying cookies may not be enough for some sites.** Route 1 copies
    local storage as well, and routes 2 and 3 remain.

## Related topics

- top/3369: agent browsing, a browser session per site, sign-in by the
  agent, and labels on signed-in pages (this work)
- top/4497: the platform that replaces CFS, whose gap L15 is the harness on
  the row protocol
- top/771, top/733, top/732: the earlier agent-browser topics this design
  answers
