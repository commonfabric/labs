# Agent browsing with separate WebKit sessions

**Status:** active · **Updated:** 2026-11-30

## Why

An agent run in the Weaver that does not browse in sessions browses through one web
view, with one operation outstanding at a time, and it cannot sign in to
anything. Research
wants several pages open at once. Work on the person's behalf wants the
person's own sign-in on one site, with no way for a page to steer the agent
into acting beyond what the person asked. This design gives a run any number
of separate WebKit sessions. Read-only sessions keep nothing and may visit any
site. Locked-down sessions are each bound to one site and may hold the
person's sign-in for it. The top-level agent acts on pages without seeing
them. Its actions pass code checks, the person's consent and checker agents.
Every observation carries CFC labels. The person's data reaches a site only
through declassifiers that the harness runs, as trusted code, over the hits
of `loom search`.

The person who asked for this work made its decisions. Their brief is the
source of every decision in this document, and serves as its proposal and as
its acceptance. The brief overrides rule D6 of
[the CFS web-substrate proposal](https://github.com/commonfabric/cfs/blob/main/docs/development/proposals/weaver-web-substrate/design.md)
where D6 forbids copying the person's cookies into an agent's session. CFS
keeps a note at D6 and at its open decision A-2 saying that this design
overrides them, and pointing here.

The CFC specifications, CFS, labs and the Weaver each build part of the
design. This document is the copy of the rules and contracts that counts. A
change to a contract is agreed among the repositories it touches before it is
written here. CFS is to be retired, so CFS keeps only what has to sit beside
the person's data and the relay. Labs and the Weaver hold everything else.
Where the CFC specification's `agent-browser/` proposal and §13.13 do not
contradict this document, they add detail to it, most of all on which CFC
labels to use.

A job browses in sessions only when its host declares that it keeps them, CFS
names the person, and the runner that added it read the person's consent (one
that predates sessions never did). The Weaver sends `"browserHost": {"sessions": true}` with the
conversation's first job, and CFS sends `context.person`. Any other job with a
browser host browses as it would without this design, through a `browser` child on the
unnamed session, and so does every console turn. The runner chooses once, as the
job starts, between sessions and that child. So no combination of an older or
newer Weaver, CFS and runner loses what works today. With all three new, a job
whose words the person consented to may start browsing runs, and its own agent
judges whether to ("Which runs browse", below); a job without consent has no
browser. A need read at a site works only where the Weaver also sends
`"scopes": true`, which says it keeps the browsing scopes the harness mints
for reading runs (contract B, "Minted scopes"). The child's path is deleted when no supported Weaver lacks sessions and console
turns browse in sessions too.

Revisit this design when any of the following changes: the Weaver gains a
public WebKit API that removes the need for one of the rules below, the CFC
specification rules differently on the labels in rule 9, or `loom search`
gains a source that a declassifier reports as missing today.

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
- **WebKit session**, or simply **session**. One web view in the Weaver with
  its own `WKWebsiteDataStore`. A session shares no cookies and no storage
  with any other session, or with the person's own Weaver browser profile
  (`WKWebsiteDataStore.default()`).
- **Read-only session.** A session that keeps no state. It stores no cookies,
  and pages in it get no local storage, session storage, IndexedDB, Cache API
  or service workers. It may visit any site that today's local-address
  refusal allows.
- **Locked-down session.** A session bound to one site, chosen when the
  session is created. It may hold the person's sign-in for that site.
- **Away.** A locked-down session whose main frame has committed a document
  on a different site. A session that is away comes back as soon as its main
  frame commits a document on its bound site again, for example at the end of
  a redirect through an identity provider.
- **Main agent.** The top-level agent of a run. It never sees any page.
- **Research agent.** A subagent that may use read-only sessions only.
- **Logged-in agent.** A subagent that is given exactly one locked-down
  session. It may read that session's pages, prose and DOM, and does nothing
  else to them.
- **Checker agent.** A logged-in agent, started fresh, that judges one
  proposed action on its session. It answers true or false.
- **Consent checker.** A subagent with no session. It judges which of the
  person's consents covers a goal, and answers with that consent's name, or
  `none`.
- **Typed value.** A value whose type is one of: boolean, number, date, one
  string from a list the asker supplied (an enumeration), site, URL reference,
  node reference, or passage reference. An answer may be a record with named
  fields, or a list of at most 50 entries, each of these types. Free text is
  never a typed value.
- **Passage reference.** An opaque token the harness mints for at most 500
  characters of page text a subagent selected (CFC BD34), at most 50 in an
  answer. In the run, only the person's display reads the text. After it, a
  later job of the same person reads it where its ceiling admits the
  passage's label (CFC BD35).
- **URL reference.** An opaque token that the Weaver mints for an address. The
  holder of a URL reference sees the address's site and never the address.
  A URL reference minted by a read-only session may open a session of
  either kind in the same browsing scope. That is how a research agent
  hands the main agent a page to sign in to. A URL reference minted by a
  locked-down session opens only in that same session, because such an
  address may carry a sign-in token.
- **Node reference.** An opaque token naming one element of one document in
  one locked-down session. The Weaver's existing refs, which are checked
  against the document they came from, become node references once the
  harness binds each one to its session.
- **Browsing scope.** The thing that a run's locked-down sessions belong to,
  so that a follow-up in the same conversation can use them again.
  - For an ask's job, the scope is its conversation, which the command host
    names as `context.browsingScope` (see "Browsing scope"), or else the want
    that the job runs: the job's `context.wants == [want_id]`.
  - The scope ends when the want of the conversation's latest job leaves
    status `live`. The Weaver learns this
    from the wants list it already reads (`GET /wants-engine/wants`), whose
    generation changes when a want's status changes.
  - For a `/cf-harness` console turn, the scope is the turn.
  - Chat jobs get no browser host today.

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
     sandbox's files or runs in the sandbox, because CFS's data broker is a
     queue of files mounted there, which a sandbox with no network reaches and
     whose answers carry no labels. It reads the person's data only through
     `loom search` released to a site (rule 13). The harness permits only the
     tools it lists, so a new tool is withheld until it is listed. The main
     agent's observation policy refuses the material-risk injection caveat
     everywhere except on site-typed paths and in text that a main agent of
     the browsing scope wrote, so untrusted prose, for example mail text from
     `search.query` or `source.read`, does not reach it as text.
   - The main agent opens and closes sessions only while its context holds no
     account data and no released value, and closes one only when its context
     may go where the closing shows: to a locked-down session's site, or, for
     a read-only session, to any site. Another session ends with the job or
     the scope. A list of sessions gives the name, kind and site of each that
     the scope's main agents opened and did not close, and nothing that depends
     on a page. The harness chooses the name of a session at random.
- Only the main agent opens sessions. A research agent's browser tool
     addresses only the read-only sessions it was handed, in which it may go
     to any site. That tool has every operation but `handoff`, including the `evaluate`
     operation, which runs a script in the page.
   - A logged-in agent's browser tool addresses only its one session, and
     has only these operations: `snapshot`, `get`, `screenshot`, `scroll`,
     `wait` and `describe`.
   - A checker agent has a logged-in agent's tools, plus the proposed action.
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
   `open` an address on the bound site. The value it enters is a typed value, text it composes, or a reference to a value from `loom search`. The harness performs an
   action only after every one of these steps has passed, in this order:
   1. The code checks pass. The session is locked-down. For `open`, the
      address is on the bound site, even while the session is away. For every
      other action, the session is not away, and the node reference names an
      element of the session's current document. The action's whole label,
      meaning the value's label joined with the main agent's control
      context, allows release to the session's site. The same check guards
      every outbound channel of the main agent: a `session-open` address, a
      question or enumeration handed to a subagent, and any tool argument.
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
   the session is away. A sign-in has no target
   element, so it skips step 3. It runs step 2, and then the goal, scam and
   side-effect checkers on the session's current page, with the goal "sign in
   to <site> to <the stated purpose>". A hand-off (rule 14) is taken in the same
   way, with the goal "have the person act on <site> (<reason>) to <the stated
   purpose>".
7. **Consent comes from the person, never from a dialog.** There are two
   sources of consent:
   - The run's `authorizedBy` intent, which the labs runner mints from the
     person's prompt when CFS marks the job's `task` as exactly the person's
     words (`context.directCommand`). The prompt counts as the person's
     gesture.
   - A standing grant. A job has at most one: the want that the job runs,
     provided all of these hold:
     - the want is `explicit`;
     - the person's own gesture set its stance, for its current words, to
       `carry`;
     - CFS recorded the stance with that gesture's provenance (specs
       §13.13.19.7).

     CFS applies these conditions more narrowly, and the narrowing fails
     closed. A want gives a grant only when the engine classified its aspect
     as `standing`. A one-off or unclassified want gives none, because CFS
     cannot see the harness's acts to hold the grant to one use. A one-off
     want that the person starts gets an `authorizedBy` intent instead. A
     `guard` stance gives no grant. The origin must be `explicit`, even where
     the ledger records a delegation. The grant also has to pass CFS's existing authority test, `wants_ledger.authority.authorizes`. That
     test refuses a want filed from words the person only said in chat (cfs
     #10884). It applies only while `standing_authorization_enabled` is on,
     which it is not today. While that setting is off, no job has a standing
     grant, and only `authorizedBy` gives consent. CFS decides the grant when
     it starts the job, and passes it in `context.standingGrants`. This also
     gives consent to jobs that CFS starts with no prompt, such as a want the
     background worker resumes. The consent checker judges each goal against
     the want's text, and a want that names no act covers no goal. The grant
     ends when the person retires the want or withdraws its stance, and CFS
     tells the runner then, while the job runs ("Hearing that a want
     changed").
   - CFS sets `context.directCommand` only for words the person wrote or
     accepted: a want said now, or a kept want the person starts with
     `wants.start`. The text must be exactly what the surface showed, and the
     job runs on exactly that text. CFS sets none for a job the background
     worker starts, for a card's `pattern-build`, or for code started on a
     schedule. Such jobs may still hold a standing grant. Chat has no browser
     host, so CFS sets nothing for chat.
   - Each request covers only what its own words ask for. A reply to a
     question in the main agent's answer is a prompt like any other, so one
     that names no act, such as "yes", covers nothing. One that takes back or
     narrows an earlier one does so. The consent checker is told both. While a
     job runs, its own words still cover what they asked for. Once it has
     ended, the person says again what they want.
   - The consent checker is shown each consent under a name, `request 1`,
     `request 2` and so on in the order the person sent them, then
     `standing grant 1`, and answers with the name of the one that covers what
     it judges, a request where a request and the grant both do, or `none`.
     The harness takes only a name of a consent the run still holds, and the
     receipt, or the evidence of a need or a start, cites that consent. So an
     action, need or start that only the standing grant covers ends with the
     grant, its question to the person or its reading run included, and one
     that a request covers does not. A need or start that no consent checker
     judged cites the standing grant while the run holds one, and otherwise an
     intent.

   A run with neither source does not browse ("Which runs browse",
   below). Nothing in this design shows the person an
   allow-or-deny dialog.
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

   Labs decides which model runs each checker. Where more than one model
   family is available, the checkers of an elevated action use different
   families.
9. **Labels on everything a page shows.** Every result from any session
   carries, for each site in `page.sites`, the two caveats of point 2 below, and
   the session's label, whether or not the result has a page. The label starts
   with no clause, and only grows:
   - Each operation that sends something to a page of the session, its opening
     and a `scroll` included, adds `browser-task` and the caveats of what it
     sends: an action's whole label, and for any other agent its context.
   - From the moment a locked-down session may hold the person's state, it holds
     the person's account data on its bound site: the clause
     `anyOf(User(<person>), Resource{class="web-account-data",
     subject=<person>, scope.site=<bound site>})`, the form the person's words
     and released values take (point 6 below, and contract C). A node whose
     ceiling admits `User(<person>)` observes it as it observes the person's
     other data, and the main agent, whose ceiling does not, observes it
     through its `web-account-data` alternative. That moment is the start of
     the first of: an attempted sign-in; an operation that reaches the site
     with `released-to-site` or `web-account-data` in its label; an input that
     enters a value, or any at an element whose form has a password,
     one-time-code or card field; the person's own input or a hand-off; an
     answer by the Weaver to a request for a credential; and adoption by a
     later job. The harness sees these but the person's input and the Weaver's
     answers, of which the Weaver tells (contract B, `account`).
   - A session that has been away at another site T since then, or in which the
     person gave input while a frame of T was shown, may hold their state at T
     too. From then on, the page content in a result whose `sites` include T also
     carries the person's account data on T. No agent on the bound site may
     observe it, so no action a checker judges is taken there. The fields the
     harness fixes, the sites and the URL references do not carry it.

   A session that does not yet hold account data shows what a stranger would
   see, and any agent whose role reads it may. So the main agent opens its
   sessions first, searches the web in research sessions, and types into a
   locked-down session last. A list of sessions carries `browser-task` and the
   caveats of the main agent's context at each opening and closing in the
   browsing scope. The record of a scope, its open locked-down sessions and these
   labels, is kept with the runner for the scope's later jobs.

   A URL reference or a node reference carries the labels of the result it
   came from. A typed answer carries the labels of everything its subagent
   read. Whatever the runner stores of what an agent wrote is stored with its
   label, clause by clause (§13.13.19.14): a job's result with the label of all
   the run read (`report.resultLabel`, and `report.resultLabelAssumed`), the text and the tool steps of each
   turn with the label of the model context they were written in, and each receipt with the label of
   what decided it and of the main agent's context. Whatever reads them again
   gets the label with them: the job API's views and events, and a follow-up
   job, which goes on from the run only where its read ceiling admits the label.
   Each of these follows §13.13.19 of the CFC specification.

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
        `released-to-site(S)`, and nothing else. Eligible
        wants that are not standing grants never reach it.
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
   6. **The prompt becomes the browsing task.** At job start, trusted code
      adds `Resource{class:"browser-task", subject, scope:{browsingScope}}`
      as an alternative to the `User(person)` clause of the direct-command
      prompt text (R-prompt). Of the wants, only the want the job runs,
      which CFS chooses, gets that alternative. That clause may go to any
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
    1. **`sign-in` from `weaver-profile`.** The Weaver copies the cookies, and
       the local storage, of the bound site from the person's Weaver browser
       profile into the session. The unmerged Weaver branch
       `agent-browser-autologin` has a `BrowserDestination.copySignIn` to
       reuse.
    2. **`loom search`.** The main agent asks for the person's username, email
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
    The harness sends such a value only when it came from `loom search`,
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
12. **Lifetime.** A read-only session ends when the job that opened it ends.
    A locked-down session is kept for its browsing scope, so that a follow-up
    can use it hours later. It ends when the scope ends, when the person ends
    it, or when the Weaver quits. Its data store is non-persistent, so nothing
    survives a relaunch. While any locked-down session is kept for a scope
    whose job has ended, the Weaver shows one line in Activity and in the
    pill's activity area: "Keeping <n> signed-in browser sessions for
    <task>". The line has an **End** control, and it states the sessions'
    approximate memory.
13. **`loom search` releases through declassifiers.** An agent obtains the
    person's data by calling `loom search`. When it asks for data to release
    to a site, the harness runs every hit that `search.query` returns through
    the declassifiers, as trusted code. They decide from the run's
    `authorizedBy` intent, its follow-ups' intents and its standing grant
    (rule 7). Only released hits come back, each relabeled by the
    declassifier that released it. The data may then go wherever its new
    label allows. Making `loom search` find data it cannot find today is out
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
    also gives a purpose that the judges see and the person does not. The
    `browser` child of the older path keeps all four reasons.
    - The steps of a sign-in (rule 6, steps 1, 2 and 4) pass before the person
      is asked, and the session holds the person's account data before the
      checkers start (rule 9).
    - The Weaver then asks the person, in its own fixed words and the site, and
      waits for them. The harness sends the reason and no words, and the main
      agent learns only whether they finished (`done`) or declined.
    - From the request until the answer, no agent of the run uses the session:
      a read of one waits, and the harness sends no other operation. An
      operation of another job of the scope waits in the Weaver, which
      performs a session's operations one at a time. The request ends with the
      job, which withdraws it.
    - Once the person declined, the harness refuses another hand-off on that site
      for the rest of the job, at the code checks, under the label of their
      answer.
    - A page with a frame of another site is one no agent may read after that
      (rule 9), so no further hand-off happens on it, and the person finishes
      what it shows. The main agent asks while the page is still on the
      session's site, or opens another address on that site first.

    A `sign-in` from `owner` is a request in the same way, and is declined apart
    from hand-offs.

15. **A payment card number the person wrote is held as a reference.** Before
    any model reads the person's words, the harness replaces each payment card
    number it finds in them with a reference that names the number by its last
    four digits. The words are the prompt, the standing grant's words, each
    message delivered to the run, the earlier prompts its instructions quote,
    and the prompt a continued run is given. A number is 13 to 19 ASCII or
    fullwidth digits that start with a digit from 2 to 9 and pass the Luhn
    check, written as cards print them: in one unbroken group, in groups of
    four whose last has one to four digits, or in groups of four, six and five
    or four digits. Separators of one kind stand between every two groups:
    white space or zero-width spaces, or a dot, a slash, or a hyphen, dash or
    minus sign, with or without white space around it. Neither a letter nor a
    digit stands just before or after the digits, so the digits inside an id
    or a hexadecimal digest are never taken for a number. Of a card in five
    groups, the shortest number is taken, since a security code written after
    a card is the commoner. A number written otherwise, with commas, with mixed
    separators, in other scripts' digits, or run together with its security
    code, is not found, and models read it as written.
    - A number in words the person consented to is held under its reference.
      A number in words that no consent of the run covers, such as an earlier
      job's prompt or what the person's screen showed (a job's
      `quotedContext`), becomes words that say what it was, and nothing enters
      it.
    - Only a `fill` or `type` of `browser_act` on a locked-down session enters
      the number, and only into a card-number field, one whose `autocomplete`
      is `cc-number`, in an input whose consent checker named a consent whose
      words hold the number (R-card). The checker may name only those, and is
      shown the person's other requests and grants, since a later request can
      take back an earlier one. The number is labeled
      `anyOf(User(p), card-number{p, intentId})`, with an alternative for each
      consent whose words hold it, which no agent's ceiling admits and only
      that check releases. Code sends it only to a page that loaded over
      verified TLS, checked again after the checkers run. The input is
      elevated (rule 6). Which site receives it is the checkers' and the
      consent checker's to judge. Its judges see the reference's description
      and token, never the digits. No reader agent is handed one, and no
      research agent learns the digits from the person's words. A page that
      shows the number back after it is entered shows it to the agents that
      read that page, as it shows any of the person's data.
    - The harness holds a number only while a consent whose words hold it
      lasts, and discards it, with its reference, when the last such consent
      ends: the standing grant's end, or the run's.
    - Every copy of the person's words that the harness or the runner stores
      holds the reference, or words that show only the last four digits. The
      files a run writes of itself under its run root, its transcript and run
      state among them, and a task given to the model by file hold what its
      models were given with each other number so described, though a model of a
      job that does not browse reads the words as written; a run continued or
      resumed from those files reads the descriptions. Those files keep as they
      are the fields that name an identifier, such as a run's id, a tool call's
      id, a digest or a path (`holdsIdentifier()` in `card-numbers.ts`), at any
      depth, or, in a tool's output, among its own fields alone. A job's
      structured result is its model's own output, which reaches the job's
      caller as the model gave it: the harness writes it to a file in the
      conversation's workspace, and the runner removes that file as the job's
      run ends, once it has read it, so no later job's model reads it. The
      runner describes each number so in every string it writes to its database,
      as it writes it: a job's request, its `context` included, each message and
      its attachments, each want's grant words, the text, outputs, errors and
      receipts of every event, their evidence included, and a job's result and
      report. It writes as they are only the fields that hold ids, tokens,
      digests, codes or labels, which its store names in one place, with the
      same `holdsIdentifier()` for the fields of an event or a report, which
      goes by a field's name and, where only the end of the name says so, takes
      a value with white space in it for words: a request's inputs, the routes
      of its spaces, its mounts, its image bytes and the command host's ids in
      its `context`; and of an event or a report,
      the ids of runs, subagents, sessions, commands, messages, jobs, passages
      and scopes, a site, the consent an action rested on, error codes, labels,
      digests, and where a run's artifacts are. A number in a field's name is
      described as one in a string is, with a number after it where the record
      already has a field of that name. The first time it opens a database,
      which it records there, it so describes each number that a row an older
      runner wrote holds, and retakes the digest of each intent that runner
      minted over the words as they then hold them. So a number that a page
      showed back is described in a receipt or a passage too. The runner keeps
      as written, only in its process's memory, the person's words that a
      consent can hold, a job's task and standing grant's words and a message's
      words, and the instructions given with a job or a message, which no
      consent covers, from when it accepts them until the job that holds them
      ends, however it ends, since the harness is given the number through them.
      It keeps no screen, attachment, model output or result so. Of a want's
      latest grant words it keeps, while the want is live, only an HMAC under a
      key it generates when it starts and holds only in memory. A follow-up is
      given the earlier job's request as the database holds it, whenever it
      opens, since no consent of the follow-up covers those words. A job that
      outlives the process, queued or running across a restart, runs with no
      number to enter, so its card entry fails closed. An intent's digest is of
      the words with each number so described. A request or message sent again
      is compared with the first as described, and, since two numbers can end in
      the same digits, by the HMAC under the same key of the whole of what was
      sent. The runner keeps that HMAC in memory for the latest thousand
      requests and messages that held a number, after their jobs end too. Where
      it has none, as after a restart, or where what is sent again holds its
      numbers only as described, the first comparison decides. A job's standing
      grant is compared with the want's latest grant by their HMAC while the
      runner holds both so, and as described otherwise. A listing of jobs by a
      value of their `context` matches the value as given or as described, so
      two values shaped like card numbers that end in the same four digits match
      the same jobs: the runner describes a `context`, which models are shown as
      the person's screen, but for the command host's ids. The job API hands out
      jobs, messages and events as the database holds them, so it hands out no
      number. The browser host's stream alone carries a number the person wrote,
      into the field it is entered in.
    - A continued run holds none of an earlier run's references, so the person
      writes the number again.

## Contracts between repositories

### A. Site

Section "Terms" defines the site. Only the Weaver computes sites, and only
the Weaver keeps a copy of the Public Suffix List (weaver #2627, with its
weekly refresh workflow). The Weaver reports the sites of every page in
results. When the harness needs the site of any other host, for example a
mail sender's domain in a declassifier, it asks the Weaver with `site-of`
(contract B). CFS computes no sites. Nothing else holds a copy of the list.

### B. The wire between the browser host and the harness

The files are labs
[`runtime/cf-harness/src/contracts/browser-host.ts`](../../runtime/cf-harness/src/contracts/browser-host.ts)
and the Weaver's `apple/PillCore/AgentBrowserProtocol.swift`, together with
the channels that carry the wire: labs
[`runtime/agent-runner/src/local-jobs/browser-host.ts`](../../runtime/agent-runner/src/local-jobs/browser-host.ts)
and
[`runtime/cf-harness/console/browser-host.ts`](../../runtime/cf-harness/console/browser-host.ts),
the CFS relay (`src/lib/agent_jobs.py`, `/agent-job-browser`), and the
Weaver's `AgentBrowserPump`.

**Requests.**
`{ "id": string, "scope"?: string, "session"?: string, "holdsAccount"?: true, "operation": Operation }`.
The harness chooses the `session` name, which must match
`^[A-Za-z0-9_-]{1,64}$`. A request with no `session` addresses the run's
unnamed session. The unnamed session behaves exactly as today's single
session does, so an older harness keeps working. The harness always names
a session. Each `id` is unique across all sessions of a run. A malformed
`session` makes the request unreadable as an operation, and the Weaver
refuses it as `invalid`. `withdraw` keeps its shape.

**Minted scopes.** A request with no `scope` is in the job's own browsing
scope, the one CFS reports as `context.browsingScope`, else the job's want. A
request may name a scope the harness minted for a reading run ("Reading runs",
BD36), which matches `^reading-[A-Za-z0-9_-]{1,56}$` and so never equals a
scope CFS names. A minted scope is a namespace of its own: its session names,
its `session-list` and the URL references its sessions mint are its own, and a
`UrlRef` minted in one scope does not open in another. `site-of` ignores
`scope`. The harness opens only `locked-down` sessions in a minted scope and
never sends `read-only` there, which the Weaver may refuse as `invalid`. A
minted scope's sessions are not kept: the harness closes them when the
reading run ends, and the Weaver ends any that remain when the job that
opened them ends, as it ends read-only sessions. `sign-in` works there as in
any locked-down session, by both routes. Activity lists them with the run's
other sessions; the `reading` receipt (contract D) says which reading run
they belonged to. A Weaver older than minted scopes ignores `scope`, so the
harness starts a reading run only for a host that declares
`"browserHost": {"sessions": true, "scopes": true}`, and refuses a need with
`at` otherwise. The CFS relay passes `scope` through unchanged, as it passes
`session`.

**Session operations.**

- `{ "action": "session-open", "kind": "read-only" | "locked-down", "url": string | UrlRef }`
  - It needs a `session` name that is not yet open in the browsing scope.
  - A `read-only` session takes any http or https address that passes
    today's local-address refusal.
  - A `locked-down` session takes only an `https` address that has a site,
    and is bound to that site. The Weaver refuses an `http` address as
    `invalid`, because cookies are not bound to a scheme: a session bound to
    `http://bank.example` would hold the cookies of `https://bank.example`
    that are not marked `Secure`, and send them in cleartext.
  - Account data, released values and addresses never go to a host with no
    site. The prompt text and the caveats may.
  - A `UrlRef` (`{ "kind": "url-ref", "ref": string }`) works only when the
    Weaver minted it in the same browsing scope.
  - It returns the result of the first load, and adds
    `"session": { "kind", "site" }`. For a read-only session, `site` is the
    site of the first address.
- `{ "action": "site-of", "hosts": [string] }` is sent with no `session`,
  like `session-list`. The host responds to it at once, outside every
  per-session queue, with `"sites": [string | null]`, in the same order.
  Each entry is the `https` site of that host, or `null` when the host has
  no site. A host may be written in Unicode or ASCII. A request holds at
  most 1000 hosts, and a longer one is refused as `invalid`. This is the
  harness's only way to compute a site, so that the Weaver's copy of the
  Public Suffix List is the only one.
- `{ "action": "session-close" }` ends the session and frees its name.
- `{ "action": "session-list" }` is sent with no `session`. It is a request
  about the scope, not about the unnamed session. The host responds to it
  at once, and never queues it behind any session's outstanding operation. It
  returns `"sessions": [{ "name", "kind", "site", "away" }]` for every open
  session in the browsing scope. The harness does not send it: what it would
  learn depends on pages (rule 2), so it keeps its own list.
- `{ "action": "sign-in", "from": "weaver-profile" | "owner" }` works on
  locked-down sessions only. It returns `ok` with
  `"signIn": { "copied": <number of cookies> }`, plus
  `"handoff": "done" | "declined"` when `from` is `owner`. The `owner` route
  waits for the person in the same way a hand-off waits today. A withdrawal
  ends it as `failed` with the message `withdrawn`.
- `{ "action": "evaluate", "script": string }` works on read-only sessions
  only. It runs `script` in the page's own world, in the main frame. It
  returns `text`, which holds the JSON encoding of the completion value, or
  the message of the exception the script threw, with `status` `failed`. A
  `failed` result always carries its `page`, because the message is the
  page's text and the page's sites label it.
- `{ "action": "describe", "ref": string }` returns
  `"element": { "role", "tag", "inputType"?, "autocomplete"?, "name", "isSubmit", "formHas": { "password", "oneTimeCode", "card" } }`.

**Page operations in sessions.**

- In a locked-down session, rule 5 applies.
- Every ok `get url` in a named session carries `"urlRef": UrlRef`, minted
  for the committed address. Its `text` carries the address too, except
  while the session is away. This is how a research agent's answer gets a
  URL reference for the page it found, for example a product page that the
  main agent then opens as a locked-down session. A reference that a
  locked-down session minted while away is off its bound site, so it can
  never be opened. It tells the holder only the site.
- Every result that carries a page has three fields in its page:
  `"site": string | null`, `"sites": string[]` and `"away"?: true`. The
  `sites` list holds the sorted, distinct sites of every frame, the main
  frame and subframes alike, that the session held at any moment of the
  operation.
- Every result of an operation in a locked-down session, a refusal included,
  carries `"account": { "input": boolean, "signOn": boolean, "sites": string[] }`,
  beside `status`. Nothing in it is ever taken back while the session lives.
  - `input` is `true` once the person has had input in the session, by a
    hand-off or in the window that Activity opens for it, or the Weaver has
    answered a request for a credential in it. The Weaver sets it before the
    input or the answer has any effect.
  - `signOn` is `true` once a navigation in the session went to an address that
    the device's enterprise sign-on may authorize. A read-only session refuses
    such an address.
  - `sites` holds, as `page.sites` does, the sites of the frames shown while the
    person had input or a hand-off, and every site the session was away at since
    it held account data: since `input`, `signOn`, or a request marked
    `"holdsAccount": true`.

  The harness sets `holdsAccount`, beside `session`, on every request to a
  locked-down session that holds account data by its own rules. It takes a result
  with no `account` as one after the person's input, with every site among its
  `sites`.
- Every page of a locked-down session carries `"tls": boolean`. It is `true`
  exactly when the main frame's committed document loaded over `https`, and
  WebKit accepted the server's certificate with no exception. The Weaver
  never accepts a certificate that WebKit's default evaluation refuses. It is
  the fact that `AudienceRepresents{principal: did:web:S}` stands for, which
  R-return and R-released require.
- The refusals include `"off-site"` and `"wrong-kind"`. The Weaver returns
  `wrong-kind` for an operation that the session's kind does not allow. In a
  locked-down session, those include `click` by coordinates, `press` without
  a `ref`, `back`, `forward`, `reload`, `console` and `errors`, which rule 6
  does not allow. The harness offers none of them there.
- A refusal's `message` may quote the page or its address. The harness passes
  one to an agent only from a read-only session, under the label of the page
  beside it. It replaces any other with fixed words of its own for the
  refusal, since a locked-down session's address goes to no agent.
- `handoff` keeps working in locked-down sessions. A read-only session refuses
  it as `wrong-kind`. The harness sends it for the main agent alone, under
  rule 14, and reports `"handoff": "done" | "declined"` to it.
- A locked-down session sends no `http` or `ws` request to any host.
- An input in a locked-down session is refused as `stale-ref`, before every event
  of it, unless the element receives the input: at its center, or with the focus,
  in its frame and in every frame around it.
- Element references and URL references are random and opaque.
- `open` within a session also accepts a `UrlRef`, under the rules in
  "Terms", URL reference.
- `press` takes an optional `ref`: `{ "action": "press", "key", "ref"? }`.
  With a `ref`, the Weaver focuses that element, after checking the ref
  against its document as for every ref, and then presses the key. The main
  agent's `press` always carries a `ref`, so that the key goes to the element
  the checkers judged.
- In a locked-down session, `fill` and `type` accept a `handle-value` into a
  one-time-code field (rule 10). `owner-only-field` is still the refusal of agent
  `text` aimed at a one-time-code field, and any value aimed at a password
  field.
- The contract fixes these shapes:
  - a page in an away session keeps `url` and `title` as empty strings, and
    the result carries no text and no image;
  - `urlRef` appears on every ok `get url` of a named session, and on no
    other result;
  - results to `session-list` and `session-close` carry no page;
  - every page of a named session has `site` and `sites`, where `sites` is
    strictly ascending and contains `site` when `site` is not null;
  - `sites` contains the string `"null"` whenever any of those frames has no
    site (the CFC specifications). The
    harness then attaches the caveat pair with the source
    `Resource{class:"WebPage", subject:"null"}`. `page.site` stays `null`
    when the main frame has no site.
  - `handoff` is present on every ok `handoff`, and on an ok `sign-in` exactly when
    it is `from: "owner"`.

  The Weaver checks a session name against the pattern anchored with `\z`,
  because ICU's `$` also matches before a final line feed.
- The contract also fixes these:
  - A `session-close` with no `session` is refused as `invalid`, so the
    unnamed session cannot be closed.
  - In a `session-open` or `session-list` result, a locked-down session's
    site is an `https` site.
  - A site's label may hold `_`, but starts and ends with a letter or digit.
    Its last label is not a number, which would end an IPv4 address.
  - In a `session-open` result for a locked-down session, `session.site`
    equals `page.site`, unless the first load went straight to another site
    and the page is away.
- A Weaver older than sessions ignores the `session` field. It refuses
  `session-open` and `session-list` as `invalid`, so no named session ever
  exists there. The harness therefore addresses only sessions it opened, or
  found through `session-list`.

**Detach.** A host that ends a job's browser on its own, for example after a
line it cannot read, tells the runner so. The Weaver sends the CFS command
`agent.job-browser-detach` with `{ jobId }`. CFS relays it to the runner's
`POST /jobs/<id>/browser/detach`. The runner then ends every outstanding
operation of every session of that job as `session-ended`, and ends
every later operation the same way at once, as the console does when its
stream ends. A detach for a job that has no browser, or that has already
been detached, succeeds and changes nothing.

**Channels.** Every channel allows one operation outstanding per session,
where the unnamed session counts as one session. A resumed stream sends again
every operation that is still outstanding in every session. The harness
interface is `perform(request: { scope?: string; session?: string; operation }, signal)`.
Each session of each minted scope is a queue of its own, apart from the
session of the same name in the job's own scope.

### C. `loom search` released to a site

CFS is to be retired, so CFS keeps only what has to sit beside the data and
the relay, and every decision is made in labs.

**What CFS does.**

- `search.query` is the job's search command, with no `releaseTo`. The
  harness calls it with `peek: true`, so that a message's `snippet` holds
  its text flattened to one line, up to 240 characters, and `limit: 100`.
  Each hit carries `sourceSystem`, `collectionId`, `title` and `snippet` as
  today, its label in `ifc` (the person's clause `User{subject}`, plus the
  connector's material-risk caveat clause on text that another party
  wrote), and the facts the declassifiers need, as data in `facts`:
  - mail: `{ "kind": "mail", "fromDomain", "sentByPerson", "dmarcAligned"? }`,
    where `dmarcAligned` is true only when the receiving server recorded a
    DMARC pass aligned with `fromDomain`;
  - a text message: `{ "kind": "message", "receivedByPerson", "clipped" }`,
    where `clipped` is true when the text was shortened, starts or ends with
    an ellipsis, or the connector marked it clipped;
  - a detail: `{ "kind", "value", "owner"? }`, where `kind` is
    `email-address`, `phone-number` or `postal-address`, and `owner` is true
    only for the person's own detail.

  No connector records a DMARC verdict or gives the person's details as
  hits, so CFS sends no `dmarcAligned` and no detail facts, and will add
  none before it is retired. Until a later source provides them, under the
  field names and status keys here, no mail hit and no detail hit is
  released, and the harness reports their sources as missing. Only sources
  that record who sent a message carry `facts`; Apple Mail and Google
  Messages hits carry none, so nothing from them is released. A search from an agent run while the person's DID
  is unknown is refused with `unavailable`, so every hit the harness sees is
  labeled.

  The result keeps its per-source status in `outputs.source_status`, keyed
  by source name, so that the harness can tell a missing source from an
  empty one. A source answered when its status is `ok` or starts with
  `warning`. Three names in it stand for what the declassifiers read:
  `authenticated-senders` answers once mail hits carry `dmarcAligned`,
  `loom.owner-identifiers` once hits carry the person's email addresses and
  phone numbers, and `loom.postal-addresses` once they carry postal
  addresses. No agent ever sees that status.
- At job start, CFS sets `context.directCommand: { "person": <DID> }` only
  when the job's `task` is exactly words the person typed or accepted, under
  the conditions of rule 7. It also passes `context.standingGrants` (rule 7,
  at most one entry), and `context.person`.
- `agent.job-message` relays a follow-up the person types into a running ask
  to the runner's `POST /jobs/<id>/messages`. It carries
  `context.directCommand` under the same conditions.
- A caller's own context may not name any of these keys. CFS refuses such a
  start with `bad-args`.
- No component drops a `web-account-data`, `released-to-site`,
  `browser-task` or `web-session-authority` clause when it stores or
  forwards a label (CFC §13.13.19.2). CFS's retirement drop in
  `is_retired_clause` retires only connector classes, so it never drops
  these.

CFS mints no intent, keeps no intent records, computes no sites, and runs no
declassifier.

**What labs does.**

- The runner mints the intent. When a job or a follow-up message carries
  `context.directCommand`, the runner records an intent
  `{ id, person, promptDigest, mintedAt }`, where `promptDigest` is the
  SHA-256 of exactly that text. It gives the harness the intent's id as the
  run's `authorizedBy`, or adds it to the run's consent from the turn the
  message is delivered. A follow-up job takes its opening message's intent.
  A message without `context.directCommand` adds nothing. The runner
  refuses any other `context` key on a message.
- The harness runs the declassifiers, as trusted code, over the hits that
  `search.query` returns, for a release to a site S that a locked-down
  session reported. A hit with no label, or with no clause of the person's
  data, is withheld.
  - `my-identity`: the person's own email addresses and phone numbers;
  - `site-correspondence`: mail whose From domain has the site S, by
    `site-of`, with an aligned DMARC pass, that the person did not send,
    and never from a free mail provider or a shared platform; or the code
    from a received, unclipped text message whose text ends in the WebOTP
    form `@<host> #<code>`, optionally followed by ` @<embedded host>`,
    where the site of the embedded host when there is one, and otherwise of
    `<host>`, is S by `site-of`, releasing only the code;
  - `called-for`: the person's own details that an intent's words plainly
    call for, by explicit delivery wording, never negated wording. For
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
  where `intentId` is the run's intent, or `want:<id>` for a standing grant.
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
  evidence, bound to the answer. The command host's own words never reach the
  main agent. For a browsing run, CFS searches only the sources whose hits carry
  what a release reads, Gmail, iMessage, Signal Desktop, Telegram and WhatsApp,
  of those that are connected, whatever the call names. So the harness names
  none. When none is connected, CFS refuses the search with
  `no-releasable-source`, and the main agent is told that no connected source
  can be searched.

A released hit of the code, identifier or called-for kind carries a `value`, the
text to enter. Mail that names one number of four to eight digits as a code, with no other such
number standing alone in its subject and text, releases that number as its value,
and nothing else of the mail. Any other released mail hit has none. It can be read
only by a reader: a logged-in agent on S with no `scroll` (§13.13.19.4), which is
what any question is put to once the main agent's context holds a released value.
The reader's answer carries `released-to-site(S)`, S's account data and the
caveats, so the main agent can enter it only on S, under rule 6.

**Relay.** `/agent-job-browser` passes the runner's frames through byte for
byte. `agent.job-browser-result` takes exactly `{ jobId, id, result }`, and
forwards `result` untouched. The Weaver must not post `session` beside `id`,
and has no need to, because operation ids are unique across sessions.

### D. Receipts that make a run inspectable

For each of the following, labs records one receipt in the job's record,
which the Weaver reads through `agent.job-status`:

- each subagent it starts, with the role, the session, the question and the
  schema;
- each typed answer;
- each sign-in and each hand-off;
- each proposed action, with every verdict and the outcome.

The definition that counts is labs
[`runtime/cf-harness/src/contracts/browsing-receipt.ts`](../../runtime/cf-harness/src/contracts/browsing-receipt.ts).
Labs and CFS agree on this shape:

- A job event kind `receipt`, sent one frame per receipt. The runner's job
  record holds `receipts: Receipt[]`. CFS's `agent.job-status` passes that
  list through unchanged, for running and ended jobs alike, and keeps it out
  of the command ledger. Each receipt moves the job's `seq`, so the Weaver's
  change feed tells it to read the status again. Receipts do not travel on
  the `/agent-job-browser` relay.
- Every receipt has `type`, `at` (an ISO time), `run` (the id of the
  harness run that emitted it), and, once the runner stores it, `label`. An
  answer's receipt carries the label of what its subagent read, an
  action's the label of what its outcome was decided from, the checkers'
  reading included, and a need's the label of the outcome its agent was told. The runner joins to every receipt the label of the main
  agent's model context when it was recorded, which covers a question or a
  goal the main agent wrote. Each receipt is one of:
  - `{ type: "subagent", id, role: "research" | "logged-in" | "reader" | "checker" | "consent-checker" | "finder", session?, question, schema }`
  - `{ type: "answer", subagent, status: "answered" | "no-answer", value? }`
  - `{ type: "action", id, session, site, action, from?, reason?, goal, tier?: "ordinary" | "elevated", proposalDigest?, actionDigest?, verdicts: [{ by: "consent" | "goal" | "scam" | "side-effect", verdict: boolean | null }], consent?, outcome: "performed" | "refused" | "failed", handoff?: "done" | "declined", refusedAt?: "code-checks" | "consent" | "describe" | "checkers" }`

    `consent` is the consent the consent checker named as covering the action:
    an intent's id, or `want:<id>` for a standing grant. The consent verdict is
    `true` when it named one the run held.

    `proposalDigest` is the SHA-256, as hex, of what the consent checker judged:
    the receipt's `id`, which no other action shares, with the goal, operation, a
    sign-in's `from`, a hand-off's `reason`, session, site, address, element, key
    and value. `actionDigest` is that of `proposalDigest` with the facts
    `describe` reported, which the checkers judged. A `subagent` receipt whose
    question quotes a released value holds fixed words in place of the question.

    A sign-in, a hand-off and a `session-open` are actions too: `action` is
    `"sign-in"`, `"hand-off"` or `"session-open"`. A sign-in names its route in
    `from`, `"weaver-profile"` or `"owner"`, and a hand-off names its `reason` as
    the `handoff` operation does. `handoff` says how the person ended a hand-off,
    or a sign-in from `owner`. There is no separate receipt for either. Route 2 of signing in is a sequence of ordinary actions.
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

The Weaver renders the receipts.

### E. The masked form of a card number

Labs and CFS each store copies of the person's words with every payment card
number in them replaced by the same text, and CFS compares its masked copy of
a want's words with the masked `request.task` the runner hands back. The
replacement is therefore part of the contract between the two, and neither
changes it without the other. The files are labs
[`runtime/cf-harness/src/browsing/card-numbers.ts`](../../runtime/cf-harness/src/browsing/card-numbers.ts)
(`describeCardNumbers`) and CFS's `src/lib/card_numbers.py`, which is tested
against the same cases.

- A card number is replaced by exactly
  `[the payment card number the person wrote, ending NNNN]`, where `NNNN` is
  the number's last four digits in ASCII, brackets included.
- Replacing is idempotent: masked text holds no card number, so masking it
  again changes nothing.
- A card number is 13 to 19 digits, in ASCII or fullwidth form, that start
  with a digit from 2 to 9 and pass the Luhn check. They are written in one
  unbroken group; in groups of four, the last of one to four digits; or in
  groups of four, six, and five or four digits. Between every two groups
  stands a separator of one kind: white space (zero-width spaces and joiners
  included), a dot, a slash, or a hyphen, dash or minus sign, with or without
  white space around it. Of a number printed in five groups, the shortest
  card number is taken.
- No ASCII letter, ASCII digit or fullwidth digit stands just before or after
  the run of digits, so digits inside an identifier or a hexadecimal digest
  are not taken for a card number, while a number written against Chinese,
  Japanese or Korean words still is.

## What each repository builds

### CFS

CFS keeps what has to sit beside the person's data and the relay. It decides
nothing about a release.

- **Facts and labels on hits.** `search.query` gives each hit its label in
  `ifc` and the facts of contract C, as data. Every labeled hit carries the
  person's clause and the unscreened caveat. A label a hit already has is
  joined with these, never replaced. Facts appear only on hits whose source
  records who sent the message: Gmail for mail, and iMessage, Signal
  Desktop, Telegram and WhatsApp for text messages. Any other hit, such as
  one from the search index alone, carries none. While the person's DID is
  unknown, a search answers 503 `unavailable` to an agent run, and to every
  caller whose actor is not the user. The result
  keeps its per-source status for the harness.
- **The direct-command flag.** CFS sets `context.directCommand: { person }`
  on the job of an explicit want said now (`wants.file` with `now`) whose
  filing cites no other source, and on the job of an explicit kept want the
  person starts (`wants.start`) whose words are the person's own: not a
  proposal, and filed with no citation. A want the engine derived from a
  need's condition or inferred gets none, and neither does a want whose
  history cannot be read. The person must also have filed the want through
  the wants list (its `hints.source` is `wants-list`, or it has none), so a
  starting want Loom files (`onboarding`, which Loom may later reword) or a
  want a steer from the host files gets none. Nor does a want an agent filed
  from a pill or chat submission, since `wants_ledger.authority.instructs`
  must read the filing as the owner instructing. In both cases the job's task must be exactly the
  want's words, so a want filed with attachments and no words, whose task is
  CFS's stand-in "Review the attached material.", gets none. The
  background worker's resumes (`src/lib/wants/resuming.py`), `pattern-build`
  jobs and chat jobs get none. A follow-up the person sends a job with
  `agent.job-message` carries the flag over its own words.
- **Standing grants.** `context.standingGrants` is
  `[{ "want": "want_<12 hex>", "text": "<the want's words>" }]`, with at most
  one entry: the want the job runs, when four things hold. The person's
  agent settings turn standing authorization on
  (`standing_authorization_enabled`, off by default, which the person
  switches with `wants.standing-authority`). The want is explicit and its
  stored aspect is `standing`. `wants.confirm-stance` recorded the person's
  `carry` for those words. The want passes the wants loop's authority test
  (`wants_ledger.authority.authorizes_row`: not narrated from chat, and its
  words name an act). Otherwise the list is empty, so today, with the
  setting off, only an intent gives consent. A want whose aspect the engine
  has not read is treated as one-off, as `wants_ledger.authority.used`
  treats it.
- **A want's changes.** Whenever a want that has had a job changes status or
  confirmed stance, CFS sends the runner the want's whole state with
  `POST /wants/<want id>/changed`:
  `{ "person": "<DID>", "live": <boolean>, "grant": "<words>" | null }`.
  `live` says whether the want is still `live`. `grant` is the `text` that
  CFS would put in the want's jobs' `standingGrants` now, or null when it
  would give them no grant. The call is the only way
  the runner learns that a grant has ended or a scope has ended ("Hearing
  that a want changed"), so CFS sends the calls for one want in the order of
  its changes, and a call the runner has not answered with 200 is still owed:
  CFS sends the want's latest state before its next request to the runner.
  The runner renames a new token file, `<socket>.token`, into place each time
  it starts. CFS launches the runner with `--host-sends-wants`. CFS watches
  the runner's directory, and when that file appears,
  sends what it owes, in order, and then `POST /wants/delivered` with the body
  `{}`, whether or not it owed anything. It does the same when it starts and
  finds the file there, since a runner that started while CFS was down waits
  for it too. The runner writes the file only once its socket listens.
- **The person.** `context.person` is the person's DID, the owner of the want
  store. The `subject` of `web-account-data` and `released-to-site` is that
  DID.
- **The relay.** `/agent-job-browser` and `agent.job-browser-result` carry
  contract B unchanged, and `agent.job-browser-detach` relays a detach.
  `agent.job-status` passes the runner's `receipts` and `passages` through
  unchanged (`src/lib/agent_jobs.py`, `SNAPSHOT_FIELDS`), and keeps them out
  of the command ledger, as it already keeps `browser`.
- **Labels kept whole.** The retirement drop in `is_retired_clause` retires
  only a `Resource` clause of exactly the shape `{ type, class, subject }`
  whose class is in the connector builders' closed vocabulary: email,
  message, call, calendar, contact, finance, document, activity, location
  and health. It never drops any other class, including `web-account-data`,
  `released-to-site`, `browser-task`, `web-session-authority` and
  `credential`, nor a `Resource` with further keys, such as a site scope.
- **A note at D6 and A-2** of the web-substrate proposal, pointing here.

### Labs

#### Intents in the runner

The runner mints each intent over exactly the words that
`context.directCommand` marks
([`runtime/agent-runner/src/local-jobs/store.ts`](../../runtime/agent-runner/src/local-jobs/store.ts)).
An intent's id is `intent_` followed by 24 hex digits, and its record is
`{ "id", "person", "promptDigest", "mintedAt" }`. `person` is the DID that
`context.directCommand.person` names.

- **A job's intent.** When a job's request carries `context.directCommand`,
  the runner mints an intent over the job's `task` and gives its id to the
  harness as the run's `authorizedBy`.
- **A follow-up's intent.** A follow-up reaches the runner as
  `POST /jobs/<id>/messages`. When its `context` holds
  `directCommand: { person }`, the runner mints an intent over exactly the
  message's text. The runner keeps the intent on the message's record as
  `authorizedBy`, beside `key` (the message's `idempotencyKey`), `target`,
  `message`, `delivery` and `jobId`, in the job's `messages[]`, and in
  `openedBy` for the message that opened a follow-up job. The intent counts
  toward the run's consent from the turn the message is delivered at. A
  follow-up job takes its opening message's intent as its own
  `authorizedBy`. A replay of a key with another `context.directCommand` is
  the runner's `idempotency_conflict`. A message's `context` may hold
  nothing but `directCommand`.

The harness gives the consent checker the prompt text from `task`, the
follow-ups' words, and the standing grant's words. Consent counts only in a
run that knows the person's DID, and a run without it does not browse.

The harness labels the prompt, and each message delivered to the run, before the
model reads it, in the run's model context, which every other label is joined
with: `User(p)` with the `browser-task` alternative (rule 9, point 6). Only words
the person consented with reach a run that browses: a prompt or message that an
intent was minted over, or a prompt that is exactly the text of the standing
grant's want. Every agent's ceiling admits the run's `browser-task`.

#### Hearing that a want changed

CFS tells the runner of each change to a want that has had a job with
`POST /wants/<want id>/changed`, on the runner's socket and with its token,
as every other request is
([`runtime/agent-runner/src/local-jobs/api.ts`](../../runtime/agent-runner/src/local-jobs/api.ts)).
The body is exactly `{ person, live, grant }`, and the runner refuses any
other shape with 400 `invalid_request`. Each call is the want's whole state, so
a repeated call changes nothing. The runner answers 200 whether or not it holds
a job of the want.

- **The grant ends.** The want's standing grant holds only while the want is
  live, and only for the words `grant` names. Once it no longer holds for the
  words in a running job's `context.standingGrants`, for the same person, that
  job's grant ends for good. The harness withdraws each request to the person
  that the run made under the grant, one whose consent checker named it, and
  that the person has not answered, and does not send an action whose consent
  checker named it. An operation already sent otherwise completes, since every
  check it rests on was made while the grant held. From then on the grant is
  in none of the run's consent: no check accepts it, the consent checker is
  not shown its words, a value released under it and a card number that only
  its words hold are not entered, and a need or start that rests on it releases
  nothing (`consent-ended`). A run left with no
  consent sends the host nothing more. A later call that gives the grant again
  does not give it back to that run. The runner keeps each want's latest
  call, and a job starts with its grant only when that call gives it for the
  job's words, or when no call has come for the want. CFS launches the runner
  with `--host-sends-wants`, which declares that it sends these calls after
  every start. With it, when the runner starts, the queued jobs that read the
  person's consent wait until CFS sends `POST /wants/delivered`, which it
  sends once it has sent every call it owed; the runner takes both while it
  is still starting, and if `delivered` comes before its recovery, nothing
  waits. A runner launched without it holds nothing.
- **The scope ends.** When `live` is false, each of the person's browsing
  scopes whose latest job runs the want has ended. A job's scope is the one
  its context names, or else its one want. The runner drops its record of
  each such scope's sessions, and a later job of the scope starts with no
  session. A job of the scope that is still running lists, finds, reaches
  and opens none of its locked-down sessions from then on, and keeps nothing
  in the record. Its read-only sessions end with the job, as ever.

#### Which runs browse

Nothing decides, before a job starts, whether it will browse (BD33 of the CFC
specification). A job runs as any job does, and its agent reads what its
ceiling admits, the person's data included. Where the agent judges that the
web would help with what the person asked, it **starts a browsing run** with
the `start_browsing` tool
([`runtime/cf-harness/src/tools/start-browsing.ts`](../../runtime/cf-harness/src/tools/start-browsing.ts),
[`runtime/cf-harness/src/browsing/starter.ts`](../../runtime/cf-harness/src/browsing/starter.ts)).
The run's main agent is a child of the job's agent, which is the run's
**starter**. The run's answer returns to the starter with its whole label,
and the starter observes it only where its own read ceiling and observation
policy admit that label.

- A job may start runs when its host keeps sessions, the runner read the
  person's consent as it added the job, its profile's task role is
  `direct-command`, and CFS names the person. The person must have consented to
  the job's words: an intent was minted over them, or they are the text of the
  want its standing grant names. Such a job has the `start_browsing` tool
  beside its profile's tools, and no other browser. Any other job in sessions
  has no browser at all.
- The starter's guidance is fixed text: look in the person's data first where
  the answer may be there; start a run where the web would help, whether or
  not the person asked for the web in words; do not start one where the task
  does not need it; and ask whether a reasonable person who gave the task
  would be surprised that it went to the web. The model judges. No rule over
  the person's words has a part in it.
- **The start is a release** of its task text, which the sites the run visits
  observe, and it carries everything the starter has observed.
  - Where the starter has observed nothing but the person's words that its
    consent covers, and text fixed by the harness, R-prompt covers the task
    text, whether the person wrote it or the starter reworded it. The starter
    has then called no tool, and was given no `instructions`, `context`,
    attachment, image, input, result schema, preloaded skill, earlier
    transcript, or message without an intent.
  - Otherwise the start is also a need to the task, which the starter states
    and supplies, and R-need releases it with a basis: what the starter holds
    has no caveat, or the consent checker judged the task text and the needs
    together against the person's words. Anything the starter was given beyond
    the person's consented words carries no label, so the harness counts it as
    the person's data with both caveats of text someone else wrote. The task
    text takes no `Generalized` evidence and counts toward no limit.
  - The label test of §13.13.19.8 applies to what the starter holds: a clause
    that is not the person's to add to refuses the start. A clause scoped to
    one site, the person's account data there or a value released to it, is
    not released to the task: the main agent holds it as it is and is
    confined to that site, and the consent checker that judges the start is
    the one for that site. A clause the main agent's ceiling does not admit
    refuses the start.
  - The main agent's observation policy refuses a task text that carries the
    material-risk caveat. So a starter that has read what someone else wrote
    gives `request: true` instead of a task text: trusted code copies the
    person's words that an intent covers, the job's prompt and each later
    message, oldest first, or the latest alone for a run it goes on from.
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
  one site is held until the main agent has a locked-down session bound to
  that site, and comes with the result of the `browser_sessions` call that
  opens it, or in the first message where the scope's earlier jobs left one
  open, since a main agent that holds a released value opens no session. A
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
- The job's record says `browses: true` from the first `start` receipt of a
  run that went ahead, before anything the run did reaches the record, and
  that never changes. A job's receipts are listed whenever it has any.
- **Messages.** Every message to a job that may start runs reaches its agent,
  with the intent the runner minted over it. A message that arrives while a
  run works stops the run, and the agent reads it at its next turn. A run
  started on the agent's last turn takes no message, since no turn is left to
  read it, and the message stays with the runner, as one does that arrives
  as a job ends. The agent
  gives a message to a browsing run on the terms of a task text: it starts the
  run again, with `continues: true`, to go on from the run it started last,
  which keeps that run's count of needs. What the person declined in a run
  stays declined for the rest of the job.
- **Follow-ups.** A follow-up job goes on from its predecessor's run, as any
  follow-up does, with the labels of what that run's agent read, and only
  where its own read ceiling and observation policy admit them: the harness
  refuses to go on otherwise, and the job fails. `continues:
  true` goes on from the latest browsing run of the conversation, which the
  run that started it records, when that run browsed for the same person in
  the same browsing scope and its whole transcript is labeled. The main
  agent's context then starts as the label of that transcript. Consent is
  never continued. A follow-up never goes on from a run that browsed in
  sessions as its job's own main agent, as runs of a runner that decided
  before a job started did: it goes on from the run of the nearest job before
  it whose run did not, and the harness refuses to continue or resume such a
  run as a job.
- A console turn has no consent, so it never browses in sessions.

#### The declassifiers and the release

The main agent's `loom search` tool
([`runtime/cf-harness/src/tools/loom-search-released.ts`](../../runtime/cf-harness/src/tools/loom-search-released.ts))
names a locked-down session, and the release goes to the site that session
reported. The harness calls `search.query` and passes each hit through the
declassifiers. Each declassifier is a decision over the release (the site
and the words of the run's intents) and one
hit's facts, and over nothing else except the sites that `site-of` returns.
A standing grant gives consent to a release but calls for no detail, because
its words name a want rather than a delivery the person asked for now.

- **`my-identity`** releases the person's own email addresses and phone
  numbers, from hits of kind `email-address` or `phone-number` that carry a
  `value` and `owner: true`.
- **`site-correspondence`** releases a code or message that the site sent the
  person.
  - A mail hit the person received, not one they sent, is released when the
    receiving mail server recorded a DMARC pass aligned with the domain of
    its From address, and `site-of` gives that domain the release's site.
    Mail from a free mail provider's or a shared platform's domain is never
    released, because every user of those sends from the same domain. When the
    mail names a number of four to eight digits as a code, as "your code is 123456"
    does, and no other such number stands alone in its subject and text, that
    number is released in place of the mail.
  - A message hit the person received releases only a one-time code in the
    origin-bound form browsers read: the text ends with `@<host> #<code>`,
    optionally followed by ` @<embedded host>`, and the code is 4 to 16
    letters, digits or hyphens. The host the code was written for must have
    the release's site by `site-of`: `<embedded host>` when there is one,
    because a code written for an embedded page is that page's, and
    otherwise `<host>`, and `<host>` must have a site of its own. Search
    joins a message's lines with spaces, so the form is found at the end of
    the text rather than on a line of its own. A message shown clipped is
    withheld, because its end may be gone. The sender wrote that code for
    that site, so releasing it reveals nothing of the person's.
- **`called-for`** releases a detail of the person's own (`owner: true`)
  that an intent's words plainly call for. A contact's address is someone
  else's, so no words release it. A postal address is called for only by
  explicit delivery phrasings: "ship it to me", "send them to my home", "use
  my shipping address" and the like, never negated. "Post it on my blog",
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

#### Reading runs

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
  is counted. A host that did not declare `"scopes": true` reads at no site,
  and such a need is refused before anything is counted (`reading-unavailable`).
  A starter that holds a clause scoped to one site starts no reading run, as
  it releases no value of its own.
- **The run.** The harness mints a browsing scope, `reading-<uuid>`, and opens
  one locked-down session in it at `s` itself, which sends `s` nothing but its
  own address. The run's consent is the stating run's, and so are its standing
  grant and scope ends. Where the need rests on the standing grant, all the
  run's consent ends with the grant, its requests included. Where the consent
  checker found that a request covers the need, the grant's end takes only the
  grant from the run. Its main agent's task text is fixed words that quote
  the need's `what` and schema and name `s` and the session, and its context
  starts with the label of the need's text. Where that text holds what a page
  wrote, which the main agent's observation policy refuses, the agent holds
  the `what` and the schema as a value reference that it hands to the
  logged-in agents it asks, and never reads them; its task text then names
  the kind of the value in words code fixes. Its tools are `browser_sessions` (sign-in and
  hand-off; it opens and closes no session), `browser_act`, `ask_agent`
  (logged-in agents only, handed no value but that reference) and
  `give_value`. A logged-in agent it asks holds a released value, the need's
  text, and so is a reader, which here may scroll, since that text was
  released to `s` before the run started. The two rulings this rests on are
  [specs#126](https://github.com/commonfabric/specs/pull/126)'s, and their
  deciding sites carry its marker.
- **The value.** `give_value` names the answer that holds the value, by the
  `outputId` of the `ask_agent` call that returned it, and the field of a
  record; or says none was found. The harness takes the value from the
  answer, with each passage's text in place of its reference, so no main agent
  writes or reads it. Its label is the answer's and each passage's, which is
  account data of `s` and the page's caveats, less the clauses of the need's
  text. A run whose session does not open at `s`, or that ends in an error,
  read nothing that answers the need, and fails: the need comes to the error
  `search-failed` and no outcome, as for a search that did not complete, with
  no evidence, is not counted, and holds nothing for a site. The run's
  sessions are closed however it ends, one whose opening it stopped waiting
  for included.
- **The release.** Steps 2 to 4 of any need follow, with the reading run's
  logged-in agent as the author of `Generalized`. R-need or R-declassify
  releases the value, whose label then holds `web-account-data{p, s}` and
  `User(p)` beside the release; a value with account data of any other site is
  not released. The stating agent is given a reference to it whatever its
  form. The outcome carries what the reading run observed, released as the
  value is, and a `reading` receipt records the run.

#### Passage references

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
`BrowsingSessions` records these per session, before it sends the
operation, and a session stays recorded for the rest of its life, since a
page can bring back what was entered from its history or from the
session's storage. A run that needs a read the atom can vouch for opens a
new session. Such a passage keeps its text, label and site, but a reader
must not present the site as where the text came from.

A passage read by an agent whose context holds an assumed label (CFC
§14.2.2) is marked `labelAssumed`: its label is then only what is known of
the label. A browsing run a job's agent starts, a checker given the asker's
`context`, and a reading run each start with the starting agent's mark,
since what they are given is labelled by what that agent knows of its own
label. The runner stores each passage, and each result's label, with
whether it is assumed, `true` or `false`; a record without the field was
stored before it, when nothing marked an assumed label, and a reader takes
its label as assumed.

The passage also keeps the page's address, without its fragment or any user
name or password, labeled
with the passage's label and the `url-address` clause of the site (CFC BD24),
since an address can hold an account's identifier or a signed query. The
person's display admits that clause, so it can link to the page; no other
reader does. It is the address the host reported, which a page's script can
set by `history.pushState`. Where the host reported only the page's origin,
as it does for a document opened from a handle's value, or where the harness
cannot parse the address, the passage keeps no address.
The main agent asks for one with a `{ "type": "passage" }` leaf. The main agent holds the token and never the text: its
own label takes the presence of the token, as with any typed answer.

The token is valid in one place, the main agent's answer to the person, where
it is written `[[passage-<id>]]`. Each of the main agent's browsing tools
refuses an input that names one, in any case and spacing, so a passage goes
into no question, action, need, address or search. When the run completes,
the runner keeps the passages the answer cites, once each, in the order first
cited and at most 50 of them, as `passage` events
`{ ref, site, text, label, address }`, where `label.integrity` holds the
`BrowserObserved` atom where the passage has one and `address` is
`{ url, label }` where it has one, and the job's record lists them as
`passages`, so the address is kept at rest with the job's record under its
label. Nothing in this runtime reads a stored passage in a later job yet. A passage without `label.integrity`, because the run wrote into its
session or because it was stored before passages carried the atom, is read
by its label alone, with no claim of where it came from. A browsing run's answer is its
text, since such a run has no result schema.
CFS's `agent.job-status` passes the list through, and the Weaver shows each
cited passage as plain quoted text beside its site, with fixed words saying
that the page wrote it; a token with no entry shows a fixed placeholder. A
later job of the same person that reads the answer may read a passage's text
and its `BrowserObserved` where its ceiling and observation policy admit the
passage's label, which keeps the page's two caveats; reading takes the label
(CFC BD35). It does not read the address, which the atom does not name.
Otherwise it sees the bare token.

#### Receipts

The harness emits the receipts of contract D, and the runner stores them as
`receipt` events and lists them on the job's record, each with its label.
The runner stores each `text` event, what the model wrote in a turn of the
job's root loop, and each `step` event, the tool a loop's model chose, with
`label`, the label of the model context it was written in: the root loop's,
or a child's for a child's step. A run that tracks no label stores none.

### The Weaver

- **Sessions.** The multi-session host: contract B in the Weaver, both
  session kinds, away, URL references, `evaluate`, `describe`, the sign-in
  routes, sessions off screen, inspection in Activity, and the line that says
  sessions are kept (rules 1, 4, 5, 10, 11 and 12).
- **Passages.** The display of each passage a job's answer cites, as plain
  quoted text beside its site, with fixed words saying that the page wrote
  it, and a fixed placeholder for a token with no entry (CFC BD34).
- **`site-of`.** The response to the harness's request for the site of any
  host (contract B).
- **The Public Suffix List.** The Weaver's shared core holds the list and the
  site rule of "Terms". A scheduled CI workflow fetches the latest list from
  `https://publicsuffix.org/list/public_suffix_list.dat` once a week, and
  opens a pull request when its rules have changed; a publication that
  changes only the list's comment lines proposes nothing. The pull request
  contains the regenerated data and nothing else.

  The site rule is checked against `site_vectors.tsv`, 140 cases: every case
  of the list project's own test file (`tests/test_psl.txt` in the
  `publicsuffix/list` repository), and cases of IP literals in several
  forms, IPv6, empty labels, the PRIVATE section, wildcard and exception
  rules, IDN hosts, symbol domains, the bidirectional and joiner rules,
  punycode that does not decode or is not canonical, forbidden code points,
  and labels that start or end with `-` or `_`. Each row gives a host as
  written, in ASCII, and its registrable domain or none. The Weaver gives no
  site to a host with an `xn--` label over 63 bytes, or to a host over 253
  bytes, although WebKit would; DNS resolves neither, so no page loads from
  such a host.

## Browsing scope

The browsing scope is the conversation, so that the person's reply to a
finished ask finds the sessions the ask kept. The command host names it in
the job request as `context.browsingScope`, a nonempty string of at most 200
characters, and the runner refuses a job whose `browsingScope` is anything
else. CFS sets it to the scope of the job the reply follows, else to the
job's own want, so a conversation's scope is its first want. No model is
shown the key, and no message may name it.

A job whose context names no scope takes the want it runs. In CFS, an ask is
a want said now (`wants.file` with `now`), or a kept want that is started
(`wants.start`, or the background worker's resume). Each start runs one job,
and the job request names its want as `context.wants`, a list holding that
one want id (`src/lib/wants/said_now.py`). So the scope's id is
`context.wants[0]`, of the form `want_<12 hex>`. A later start of the same
want runs a new job with the same want id, and so finds the locked-down
sessions kept for it. A job whose context names neither has the first job of
its conversation as its scope.

The scope ends when the want of the conversation's latest job stops being
`live`. The Weaver knows each job's scope from `agent.job-status`, which
reports it, and so knows which job of a scope is the latest. The want becomes
`landed` when the person marks it done or CFS lands it on evidence that its
work is finished, or `archived` or `retired`. A want stays in `wants.list`
whatever its status, so the end is the change of status, never the want
leaving the list. A want that is not live starts no further job
(`said_now.replay_refusal`), and a reply files a want of its own, which is
then the conversation's latest. A reply to an ask whose want has already
ended finds no sessions. A conversation the person revives has no
sessions.

The record of a scope is its open locked-down sessions, their labels, and the
label of which sessions there are. While jobs hold it, they share it in memory,
with the labels of every session they had. For later jobs, the runner keeps it
on disk as JSON, without the sessions that closed and without read-only
sessions, which end with their job. A session that closed is dropped with its
own label, which labels only that session's results; the openings and closings
stay joined in the label of which sessions there are. A clause takes about 250
bytes and a record in ordinary use a few kilobytes. The record lasts as long as
its scope: CFS tells the runner when the want of the scope's latest job stops
being `live` ("Hearing that a want changed"), and the runner drops the record
then, and at no other time. A scope that no want names, the first job of a
conversation of the runner's own, never ends, and neither does its record. A
later job of a scope that ended starts with no session.
Nothing can address the sessions that the scope had, which end in the Weaver as
any others do.

The Weaver learns of the change from the wants list it already reads
(`GET /wants-engine/wants?if_generation=…`, `src/lib/loom_stated_wants.py`).
The list's generation changes whenever a want's status changes or one of its
jobs ends, so the Weaver's next read shows the new status. CFS sends no
separate notice. The agent job list is not a signal: a job leaves it only by
falling out of its newest-hundred window.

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

## Where the code departs from the CFC specification

§13.13.19 of the CFC specification records the rulings this design follows,
as specs#113 merged them and as specs#118 and specs#125 have since changed
them. The code follows specs#118. The points where the code departs from the
rest follow. The code at each carries a `SPEC-PENDING` marker naming
[specs#126](https://github.com/commonfabric/specs/pull/126), the pending change
to §13.13.19 that takes these points up, and each stands until the code or the
specification changes:

- **A search that reaches another kind of source is refused whole.**
  §13.13.19.8 searches only sources whose every clause has `User(p)` among
  its alternatives or is caveats alone. Here the command host chooses the
  sources, and an answer that a hit with any other clause took part in is
  refused, where the specification would answer from the other sources. This
  admits less than the specification.
- **What a job's agent was given beyond the person's words counts as text
  someone else wrote.** BD33 lets a starter that has read only the person's
  data write its own task text. A job's `instructions`, screen context,
  attachments, inputs, result schema and continued transcript carry no
  label, so the harness gives a start whose agent saw any of them both
  caveats of text someone else wrote: the agent names the person's own words
  with `request: true`, and the consent checker judges the start. This admits
  less than the specification until the command host labels what it gives a
  job.
- **A starter that holds a clause scoped to one site releases no need.**
  BD33 releases the start by R-need. Here a clause of the person's account
  data or of a value released to one site stays as it is on the start, and
  confines the run's main agent to that site, and no value the starter
  supplies is released while it holds such a clause, since the value may come
  from it; nor is a need read at a site, whose text would go there. This
  admits less than the specification.
- **The release is decided in the harness when the search returns**, not at
  the commit point where the value leaves for the site (§7.3.6.4). The
  released label travels with the value, and the harness checks it at rule
  6, step 1.
- **No integrity is minted for the intent.** The intent is a runner record
  rather than a consumable intent. A release does carry its evidence,
  `ReleaseDecided`, in the released hit's integrity.
- **The intent records less than §13.13.19.7's `JobIntent`.** It holds
  `id`, `person`, `promptDigest` and `mintedAt`. It has no `browsingScope`,
  and no `slot`: the runner mints it for a job or message that CFS marks
  with `context.directCommand`, and keeps no `PromptSlotBound` record of the
  prompt.
- **No `StandingGrant` record is minted when the person confirms a
  stance.** CFS decides the grant from the want store when it starts the
  job, and the job's context lists the want and its words.
- **Evidence is recorded rather than minted.** The code enforces each guard
  directly, and the receipts record every verdict with the digests of what it
  judged. Of the evidence atoms, only `ReleaseDecided` and `AnswerReleased` are
  minted. Minting the others belongs to the change that re-derives the kernel at
  the merged specification.
- **A node reference is checked against its document after consent.** The
  harness learns from `describe` whether the element is in the current document,
  in a frame on the bound site. That follows the consent step, where §13.13.19.9
  puts it in step 1. A refusal there delivers nothing to the page.
- **Withheld hits can take a released hit's place.** The harness releases
  from the hits that search returns, at most 100. When more match, which
  hits those are depends on hits that are withheld, so the released hits can
  depend on them too (CFC invariant 14). Search has no way to page past 100.
- **The release rests on facts, not on integrity evidence.** The
  declassifiers read `dmarcAligned`, `owner`, `sentByPerson` and the rest as
  data the command host vouches for, rather than as integrity atoms checked
  against a trusted provider (§5.6.3). A one-time code's destination is
  taken from the text its sender wrote, which only the sender's own
  origin-bound form makes safe.
- **The value reference carries the release, not its evidence.** The
  harness mints `ReleaseDecided` for each released hit, and the value
  reference keeps the site, the declassifier and the consent it names. The
  checks where the value is entered or handed to a reader read those fields,
  not the evidence, and nothing checks `valueDigest` again. A `called-for`
  release names the intent whose words called for the detail. Any other
  release names the run's first consent, which the decision needs to exist
  but does not read.
- **Card fields are judged, not refused.** Step 3 of §13.13.19.9 has
  code refuse an input that enters a value into a password field, or into any
  field of a form that has a field for card details. The harness refuses a value
  entered into a password field (rule 6, step 3), as the Weaver does
  (`owner-only-field`, contract B). An input into a card form's fields is raised
  to the elevated checkers, leaves the session holding account data (rule 9),
  and is performed if they pass, so that an agent enters payment details it has
  without a hand-off (rule 14). This admits more than the specification.
  `cfc-spec-correspondence.md` records the direction it follows.
- **A payment card number in the person's words is held as a reference.**
  R-prompt and BD28 (§13.13.19.10) let the words of a run's prompt reach every
  site a session contacts, and BD22 gives the main agent those words.
  §13.13.19.7 says a research agent can enter card details the person wrote in
  the prompt anywhere, and §13.13.19.11 lists that among what the rules do not
  bound. The harness gives every model the words with each payment card number
  replaced by a reference instead, keeps the number out of every string it or
  the runner stores, and enters it only into a card-number field of a
  locked-down session whose page loaded over verified TLS, under R-card
  (rule 15), as BD37 of specs#126 rules. That admits less than the specification.

This design follows §13.13.19 as
[specs#113](https://github.com/commonfabric/specs/pull/113) merged it, at
`ce9ff248`, and as [specs#118](https://github.com/commonfabric/specs/pull/118)
changed it, at `e21adb2a`.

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
  `evaluate` is refused on locked-down sessions (contract B). Fill and click
  are allowed, but only for the main agent, which never sees the page, and
  only after code checks, consent and checker agents (rule 6).
- *Never available to content-triggered dispatch classes.* Met: acting needs
  an intent minted from words the person wrote, or a standing grant the
  person confirmed (rule 7).
- *Name the origin in the wish receipt.* Met: every sign-in and action
  receipt names the session, and a sign-in receipt names its site
  (contract D).
- *Answer the zombie-session problem.* Met: the session's data store is
  non-persistent, ends with its browsing scope, and nothing survives a
  relaunch (rule 12).

## Problems an earlier attempt found, and how this design answers them

1. **One outstanding operation per run, in three places.** Contract B,
   "Channels", changes all three.
2. **A run's read ceiling admits no signed-in label.** The main agent's
   ceiling admits `web-account-data` at every site (rule 9, ruling 4).
3. **CFS approximated the Public Suffix List** (`canonical/domains.py`). Only
   the Weaver computes sites, from the real list, and the harness asks it
   with `site-of` (contract A).
4. **CFS keeps no single record of the person's identifiers.** Making search
   find new kinds of data is work of its own, so `my-identity` reports its source
   as missing until one exists.
5. **Third-party sign-in leaves the site partway through.** Away ends when
   the session comes back to its site (rule 5).
6. **Locking after the navigation is too late.** Navigations that the agent
   starts are checked before they load. Those that the page starts are not, which
   is an open problem.
7. **Reading an off-site address leaks tokens and injected text.** The
   address is returned as a URL reference (rule 5).
8. **Eligible wants are context, not authority.** Only the want the job runs,
   standing, with a `carry` stance the person confirmed and words that name
   an act, is a standing grant (rule 7), and the declassifiers read no other
   want.
9. **The person's typed text was not checked against labels.** Every value
   entered into a locked-down session passes rule 6, step 1.
10. **Copying cookies may not be enough for some sites.** Route 1 copies
    local storage as well, and routes 2 and 3 remain.

## Related topics

- top/3369: agent browsing, a browser session per site, sign-in by the
  agent, and labels on signed-in pages (this work)
- top/771, top/733, top/732: the earlier agent-browser topics this design
  answers
