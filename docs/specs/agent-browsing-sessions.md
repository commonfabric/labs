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
job starts. So no combination of an older or newer Weaver, CFS and runner loses what works
today. With all three new, a job that is not plainly on the web, or lacks
consent, has no browser. The child's path is deleted when no supported Weaver lacks sessions and console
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
- **Consent checker.** A subagent with no session. It judges whether a goal
  falls within the person's consent, and answers true or false.
- **Typed value.** A value whose type is one of: boolean, number, date, one
  string from a list the asker supplied (an enumeration), site, URL reference,
  or node reference. An answer may be a record with named fields, or a list of
  at most 50 entries, each of these types. Free text is never a typed value.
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
  - For an ask's job, the scope is the want that the job runs: the job's
    `context.wants == [want_id]`.
  - The scope ends when the want leaves status `live`. The Weaver learns this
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
   2. The consent checker answers true for the goal and the whole action,
      which it is shown: the operation, the site, the address or a URL
      reference's site, and the value (rule 7).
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
     the want's text, and a want that names no act covers no goal.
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
   read. The result of a job that browses is kept with the label of all the run
   read (`report.resultLabel`). Each of these follows §13.13.19 of the CFC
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
      to every boolean, number, date, enumeration, node reference and URL
      reference, and to each checker's verdict. This discharges the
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
    minus sign, with or without white space around it. Of a card in five
    groups, the shortest number is taken, since a security code written after
    a card is the commoner. A number written otherwise, with commas, with mixed
    separators, in other scripts' digits, or run together with its security
    code, is not found, and models read it as written.
    - A number in words the person consented to is held under its reference.
      A number in words that no consent of the run covers, such as an earlier
      job's prompt, becomes words that say what it was, and nothing enters it.
    - Only `browser_act` on a locked-down session enters the number, and only
      into a form that the page marks as having a field for card details. The
      number carries the label of the person's words, and code sends it only
      to a page that loaded over verified TLS, checked again after the
      checkers run. The input is elevated (rule 6). Which site receives it is
      the checkers' and the consent checker's to judge. Its judges see the
      reference's description and token, never the digits. No reader agent is
      handed one, and no research agent learns the digits from the person's
      words. A page that shows the number back after it is entered shows it to
      the agents that read that page, as it shows any of the person's data.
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
`{ "id": string, "session"?: string, "holdsAccount"?: true, "operation": Operation }`.
The harness chooses the `session` name, which must match
`^[A-Za-z0-9_-]{1,64}$`. A request with no `session` addresses the run's
unnamed session. The unnamed session behaves exactly as today's single
session does, so an older harness keeps working. The harness always names
a session. Each `id` is unique across all sessions of a run. A malformed
`session` makes the request unreadable as an operation, and the Weaver
refuses it as `invalid`. `withdraw` keeps its shape.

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
interface is `perform(request: { session?: string; operation }, signal)`.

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
  alternative to each clause of the hit that is exactly `User(p)`, and leaves
  caveat clauses as they are. A hit with any other clause is withheld,
  including a clause that has `User(p)` among other alternatives, such as the
  person's account data or a value already released to another site.
  §13.13.19.8 releases every clause that has `User(p)` among its alternatives,
  so this is stricter (see "Where the code departs from the CFC
  specification"). It adds
  `ifc.integrity: [ReleaseDecided{declassifier, site, valueDigest, intentId}]`,
  where `intentId` is the run's intent, or `want:<id>` for a standing grant.
- What the main agent sees of a release is the released hits, each as an
  opaque value reference with `release`, `kind` and whether it can be entered,
  and `missing: [{ declassifier, source, reason }]` for every source a
  declassifier needs and search does not have: words the harness fixes. It never
  sees a count of withheld hits or any per-source status. Every answer, an empty
  one, a report of a missing source and a failure included, carries `User(p)`
  with the alternative `released-to-site(S)`, and every clause of the hits
  searched that is not exactly `User(p)`, their caveats among them. So a main
  agent that has searched for S acts only on S from then on, and an answer that
  any hit of someone else's took part in is withheld whole, as is one with an
  unlabeled hit. `AnswerReleased{person, site, intentId, structureDigest}` is the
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
- Every receipt has `type`, `at` (an ISO time) and `run` (the id of the
  harness run that emitted it), and is one of:
  - `{ type: "subagent", id, role: "research" | "logged-in" | "reader" | "checker" | "consent-checker" | "finder", session?, question, schema }`
  - `{ type: "answer", subagent, status: "answered" | "no-answer", value? }`
  - `{ type: "action", id, session, site, action, from?, reason?, goal, tier?: "ordinary" | "elevated", proposalDigest?, actionDigest?, verdicts: [{ by: "consent" | "goal" | "scam" | "side-effect", verdict: boolean | null }], outcome: "performed" | "refused" | "failed", handoff?: "done" | "declined", refusedAt?: "code-checks" | "consent" | "describe" | "checkers" }`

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
  - `{ type: "need", need: { what, level, schema, why, to }, outcome: "released" | "none" | "refused" | "failed", reason?, evidence?, leftOut? }`,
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
    question, which quotes the person's data.
- A receipt never holds a checker's reasoning.

The Weaver renders the receipts.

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
- **The person.** `context.person` is the person's DID, the owner of the want
  store. The `subject` of `web-account-data` and `released-to-site` is that
  DID.
- **The relay.** `/agent-job-browser` and `agent.job-browser-result` carry
  contract B unchanged, and `agent.job-browser-detach` relays a detach.
  `agent.job-status` passes the runner's `receipts` through unchanged
  (`src/lib/agent_jobs.py`, `SNAPSHOT_FIELDS`), and keeps them out of the
  command ledger, as it already keeps `browser`.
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

#### Which runs browse

A run that has shown the model any of the person's unlabeled data can never
browse safely, and a job's `instructions` and `context` hold such data: the
person's other wants, recent requests, earlier answers, panel titles, and the
text of attachments. Whether a run browses also shows in the sites it visits. So
the choice is made once, before the first model turn, from the person's words and
from nothing else of theirs, by a strict rule of its own
([`runtime/cf-harness/src/browsing/browsing-task.ts`](../../runtime/cf-harness/src/browsing/browsing-task.ts),
`isBrowsingTask`).
BD33 of the CFC specification has the job's own agent decide instead, and
"Where the code departs from the CFC specification" records the difference.

- A run **browses** when it has a browser host, the person consented to its
  words (an intent over them, or a standing grant for the want they are the text
  of), the words hold a sign that they ask for the web, and they hold no sign
  of the person's own.
  - A sign of the web is an address, a domain, the name of a well-known site, a
    word such as "online" or "on their website", or a request that opens with
    an act people do on websites, such as "buy foo" or "book a table". The
    absence of other signs is not one.
  - A sign of the person's own is a word for themself ("my sister"), for their
    data on this device (email, inbox, calendar, contacts, files, notes), or
    for what others told them. What a site they name keeps for them
    ("my orders", "my cart", "my messages", with the site named) is not such a
    sign, nor are words such as "ship it to me". "Sign in to
    https://shop.example and check my messages" browses. "What reviews did my
    manager write about me this year?" does not.
  - Nothing a caller states of the task, and no name of a piece, pattern, skill
    or attachment, has any part in it.
- Any other run is **ordinary**, and so is one the rule is unsure of. Where its job browses in sessions as the opening section says, it holds no
  browsing tool, and is
  otherwise as a run without a host.
- A run that browses is given the task and the harness's own instructions, and
  nothing else of the job: not its `instructions`, `context`, `inputs`, pieces,
  attachments or images, not `resultSchema`, and not its `tags`, `domains` or
  `depth`. Its tools are the harness's list, the same for every job. Its result is
  the final answer's text. Its workspace is shared with no job that does not
  browse. It has no fabric session.
- A **message** to a running job that browses is decided as a follow-up's words
  are. It is delivered to the run only when the person consented to it and it may
  browse. Otherwise it waits, with every message after it, and opens a follow-up
  job.
- A **follow-up job** to one that browsed inherits that job's sign of the web, so
  that "what did you find?" and "now buy the second one" browse. Words with any
  sign of the person's own, or without consent of their own, do not.
  - It goes on from the earlier run's transcript, with its labels, when its words
    would not browse without it, that run browsed for the same person in the same
    browsing scope, and everything in the transcript is labeled. No label has a
    part in the choice. Consent is never continued.
  - Otherwise, and after an ordinary job, it starts anew, with the earlier prompts
    of the conversation's jobs that browsed in the same scope.
- An ordinary follow-up never goes on from a run that browsed, since what that
  run read stays under its rules. It goes on from the run of the nearest ordinary
  job before it. A run is never resumed as one that browses. The
  harness records of each run whose browsing it does and in which scope, and
  refuses to continue a run across either.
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
alternative to every clause that is exactly `User(p)`, and keeps every caveat
clause unchanged, with no alternative. Text another party wrote, a mail
message or a text message's code, also carries both page caveats, whichever
its label lacks. A hit with any other clause is withheld, a clause with any
other alternative beside `User(p)` included, which is stricter than
§13.13.19.8. The caveats do not keep the hit from a page, because the egress
ceiling for a web site admits them (CFC §13.13.19.8).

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
site, so its ceiling admits `released-to-site(S)`.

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
harness's README, "Browser sessions", gives the steps. A need with `at`
(BD36), a need whose `from` names a passage (BD34), and a run started from a
job's own agent (BD33) are not built yet. The count of releases to the task
and the value references are kept in memory for each run, so a resumed run
starts a new count.

#### Receipts

The harness emits the receipts of contract D, and the runner stores them as
`receipt` events and lists them on the job's record.

### The Weaver

- **Sessions.** The multi-session host: contract B in the Weaver, both
  session kinds, away, URL references, `evaluate`, `describe`, the sign-in
  routes, sessions off screen, inspection in Activity, and the line that says
  sessions are kept (rules 1, 4, 5, 10, 11 and 12).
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

For an ask's job, the browsing scope is the want the job runs. In CFS, an
ask is a want said now (`wants.file` with `now`), or a kept want that is
started (`wants.start`, or the background worker's resume). Each start runs
one job, and the job request names its want as `context.wants`, a list
holding that one want id (`src/lib/wants/said_now.py`). So the scope's id is
`context.wants[0]`, of the form `want_<12 hex>`. A later start of the same
want runs a new job with the same want id, and so finds the locked-down
sessions kept for it. A job whose context names no one want has the first job
of its conversation as its scope.

The scope ends when the want's `status` stops being `live`: it becomes
`landed` when the person marks it done or CFS lands it on evidence that its
work is finished, or `archived` or `retired`. A want stays in `wants.list`
whatever its status, so the end is the change of status, never the want
leaving the list. A want that is not live starts no further job
(`said_now.replay_refusal`), so nothing could use its sessions afterwards. A want the person
revives has no sessions, though the runner's record still names those it had.

The runner is not told when a scope ends, so it bounds what it keeps. The record
of a scope is its open locked-down sessions, their labels, and the label of which
sessions there are. While jobs hold it, they share it in memory, with the labels
of every session they had. For later jobs, the runner keeps it on disk as JSON,
without the sessions that closed and without read-only sessions, which end with
their job. A clause takes about 250 bytes and a record in ordinary use a few
kilobytes.

- A record whose JSON is longer than 2^20 characters, about 4000 clauses, is not
  kept.
- The runner keeps 100 of a person's records, and any more that jobs hold: those
  with an open session first, and of each kind those last written.

No operation is refused for either bound. A later job of a scope whose record was
dropped starts with no session. Nothing can address the sessions that the scope
had, which end in the Weaver as any others do.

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
them. The points where the code departs from it follow. The code at each
carries a `SPEC-PENDING` marker naming specs#113, and each stands until the
code or the specification changes:

- **A release takes only clauses that are exactly `User(p)`.** Since specs#118,
  §13.13.19.8 applies R-declassify and R-answer to every clause that has
  `User(p)` among its alternatives, adding `released-to-site(d)` and keeping
  the others, and withholds a hit only for a clause with no `User(p)` that is
  not caveats alone. The declassifiers release only a clause that is exactly
  `User(p)`, so a hit whose clause is the person's account data, a value
  already released to another site, or a message with an alternative for each
  participant is withheld, and the answer label joins such clauses as they
  are. This admits less than the specification.
- **A fixed rule decides that a job browses.** Since specs#125, BD33 has the
  job's own agent decide, by its judgment and at any point in its work, by
  starting a browsing run as a child; nothing decides before the job starts,
  and a mention of the person's own things is never a reason against it. Here
  `isBrowsingTask` and `jobBrowses` decide once, before the first model turn,
  from the person's words, and refuse words with a sign of the person's own.
  A job that does not browse from its start never does. This admits less than
  the specification.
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
- **Consent names the whole set.** The consent checker judges an action against
  all of the run's intents and standing grants, and no receipt names the one that
  covers it.
- **A node reference is checked against its document after consent.** The
  harness learns from `describe` whether the element is in the current document,
  in a frame on the bound site. That follows the consent step, where §13.13.19.9
  puts it in step 1. A refusal there delivers nothing to the page.
- **A standing grant withdrawn mid-job stops nothing.** The command host
  vouches for the grant when the job starts, and the harness does not hear of
  it again, so a request to the person made under the grant does not end with
  it either. A withdrawn job stops at once.
- **The person's record is not labeled.** The receipts of a job and the text of
  its turns, which the runner keeps for the person to read, hold what its agents
  were asked and said, without labels. A receipt quotes no value reference. The
  typed answer that a reader drew from one is in its receipt. The label of the
  job's result is kept with its report. Since specs#125, §13.13.19.14 (BD35)
  says that whatever stores a run's answer MUST store its label with it,
  clause by clause, and MUST refuse rather than drop a clause, and so for a
  transcript a follow-up may continue. The turn texts hold the answer without
  its label, so this departs from a MUST, and admits more than the
  specification.
- **A scope's record is bounded, and does not end with its want.** The runner
  does not hear when a want leaves `live`, so it keeps the record of the scope
  within the bounds that "Browsing scope" states, and a want that is revived
  finds it. A session that is gone by then is listed until the main agent closes
  it. Once a record is dropped, a list of the scope's sessions does not carry the
  label of the openings and closings before that, of what made the record too
  long, or of the person's scopes that displaced it. The pages of one site can
  make it too long. No agent can list or close the sessions the scope had, which
  the Weaver keeps until the scope ends or the person ends them.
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
  replaced by a reference instead (rule 15). The number goes only into a card
  form of a locked-down session whose page loaded over verified TLS, under the
  label of the person's words. That admits less than the specification. Typing
  it into a card form rests on the departure about card fields above, which
  admits more.
- **No hand-off for signing in.** §13.13.19.7 lets a hand-off name any of the
  browser's fixed reasons, `sign-in` among them. The main agent's tool offers
  the others only, since the person signs in through `sign-in`, in their own
  profile (rule 14). This admits less than the specification. A page that asks for the
  person's password again, after the cookies were copied, is not handed to
  the person for that, since the checkers refuse a hand-off whose reason the
  page does not call for.

This design follows §13.13.19 as
[specs#113](https://github.com/commonfabric/specs/pull/113) merged it, at
`ce9ff248`.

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
