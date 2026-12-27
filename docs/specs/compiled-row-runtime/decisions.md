# Decision register

A register for [the runtime](README.md), covering the modules
that specify the engine as something other programs connect to: modules 17
to 25 and the administration section of module 13. It separates four
things that are easy to run together: what the owner has ruled and these
modules rely on, what these modules propose, what is left for the owner to
decide, and what the Contextual Flow Control specification has to rule.
It also lists each primitive these modules add, with the use that needs
it.

The register states no requirement. Each row points to the requirement or
the open question that holds the text. The table of decisions in
[the README](README.md#decisions) holds every decision by number, and
[Rulings needed](08-labels-and-policy.md#rulings-needed) is the one list
of rulings on labels and policy. Where this register and either of them
differ, they are right and this is to be corrected.

## Rulings relied on

These decisions govern the modules listed here.

| Ruling | Where it is stated | What these modules take from it |
| --- | --- | --- |
| The system mints every identity | D5, DATA-17 | An address holds an identifier the engine minted. No address holds a key an author built |
| A reference designates and carries no rights | D6, DATA-10, DATA-60 | An address grants nothing, and a string becomes a reference only at a declared reference position |
| The server host is its own process, and services that are not about spaces are reached as connectors | D15 | Nothing about blobs, webhooks, or model services is added to the engine |
| The deployment moves once and carries nothing of the Cell runtime: no data, no principals, and no identifiers. Data moved by hand is outside this specification | The owner, 2026-12-15. D19, LIFE-26, LIFE-27, LIFE-37, LIFE-88 | There is no transition tool and nothing in the design exists for the move. No earlier address, session, invitation, or delegation is accepted by the engine, and no earlier principal holds a role (LIFE-31) |
| Every person starts with a new identity, and every space is created in this engine by an ordinary client | The owner, 2026-12-15. D31 | No binding, key, or statement of the Cell runtime is read, and no principal exists for the move. A person creates their own home space (SPACE-4) |
| All instances of a pattern in a space run one version | D20, LIFE-15 | A save's condition is per lineage and per space |
| The acting principal is the session's, and no field selects it | LABEL-24, SERVER-14 | A delegation changes how a session's principal is established, never a field of a message |
| Evidence of a gesture is not built by the server | LABEL-25, SERVER-19 | Reviewed actions on membership and invitations need evidence a client supplied |
| Grants, revocations, and the access-control list are a monotone plane | LABEL-51, SERVER-48 | The member relation, invitations, redemptions, and revocations of delegations are kept through recovery and restore |
| An unreadable row gets the refusal a missing one gets | DATA-61, LABEL-33 | Resolution, description, redemption, and a deleted space use one result |
| Only the space's owner saves a pattern, and an upgrade is admitted from the owner or under the owner's authority | LIFE-59 | "The owner" is defined in SPACE-12, and the ruling then covers every owner |
| An instance is to follow updates to its pattern. The principal on whose occasion an update happens need not be an owner, the authority comes from the first installation, and grants given to the pattern pass to its later versions | The owner. LIFE-60 | Module 25 specifies the mechanism. The next eight rows are the owner's rulings on it, and D41 is what stays proposed |
| An upgrade under a follow acts as the owner who recorded the follow, with the publisher and the release in its record, and the follow goes on when that owner is demoted or leaves | The owner. D39 | FOLLOW-12, FOLLOW-27, LABEL-99. Any owner withdraws or replaces a follow. Not taken: the principal whose visit was the occasion, a principal for the space, the publisher, and a follow that stops with its issuer |
| A release under a follow is installed whole, whatever it adds | The owner. D40 | FOLLOW-32 to FOLLOW-34. A publisher is trusted for a lineage's code as an owner is. The difference in reach is recorded and shown, and nothing is held back or installed in part |
| An owner may state once that every lineage a member brings in by a pattern reference follows the publisher its home names | The owner | FOLLOW-55, the standing follow |
| A deprecation may hold a replacement map. The map of the publisher a space follows takes effect as a release does, it passes verbs in a delegation's scope and statements by hash, and no instance or row moves. A service needs nothing passed, because its name finds it (EFFECT-1) | The owner. D42 | FOLLOW-56 to FOLLOW-58. Not taken: every map waits for an owner, and bindings of inputs and consumers pass too |
| Any session of an owner records a follow, an agent's and the command line's included, with no evidence of a gesture | The owner. D39 | FOLLOW-10. An agent is to act on what the person authorized in their own words, by the intent refinement of the CFC specification (§6.4, §13.6.1). That is the direction, and it is not specified |
| A rule that a release adds goes on firing after the follow's issuer leaves: the follow stands in the place of its installer, and the owner who withdraws the follow becomes its installer | The owner | FOLLOW-34, VIEW-67 |
| The setting `successor_trust` is removed when LABEL-97 is ruled | The owner | Until then LABEL-97 is built behind the setting, off unless set. After it, a statement by hash carries in every deployment where its issuer named who states successions or owns a space that follows |
| An operator may wake the spaces on its server that follow a publication | The owner | FOLLOW-54. A wake is an occasion, and the operator is no principal of the upgrade |
| Who may read a plan's source | LABEL-96 | Who may describe an interface follows it |
| Identifiers and keys are those of the hybrid identity specification, signatures are its ML-DSA-65 signatures made under the empty ML-DSA context, and a later runtime that breaks compatibility drops Ed25519 principals and their bindings | `docs/specs/hybrid-identity.md`, in pull request commonfabric/labs#10546 until it merges. D30 | IDENT-1 and IDENT-23 take the ML-DSA-65 identifier and signature and nothing else |
| A verb admits senders by a wrapper type on its handler's event type, which the compiler resolves into the plan's interface. No name among a pattern's exports is reserved for it | The owner. D32 | SHARE-22 defines `AdmitsSender`, and SHARE-14 reads the requirement from the interface |
| A session that acts for a principal runs its events as that principal without its authorship, and records the delegate. The agent as its own acting principal is a later step | The owner. D33 | IDENT-13, IDENT-16 and LABEL-112 state it |
| A session open as a profile records its writes as the profile, and nothing another principal reads names the person | The owner | IDENT-9, IDENT-11, and IDENT-12 stand as written |
| A pattern test is compiled from the pattern language and run with no browser, and tests in a browser are the framework's own | The owner. D34 | LIFE-78 to LIFE-82, and LIFE-40 asks for no browser |
| A delegation is for one server to act on, and what a delegate signed while it held stays valid for every reader after it is revoked | The owner | IDENT-30. Not taken: a list of the person's homes that each revocation is sent to, which an unreachable home and a saved genesis both defeat |
| A person's key may delegate the person's reads to a profile, and it holds in every deployment with no setting | The owner. D37 | IDENT-24. A scope finer than IDENT-6 states stays open |
| Data written with no label is governed by its space: whoever may read the space reads it, and whoever may write the space writes it | The owner. D38 | SPACE-10 gives the space's roles to its readers and writers, and LABEL-106 governs a field that declares no confidentiality by its space |
| The server host and compile worker are entry points of the Rust command line | The owner, 2026-12-13. D35 | `cf serve` starts the host. For an isolated compile it runs its own executable with `compile-worker` (SERVER-51), keeping the host and compiler on the same build. |
| The agent harness is a binary in Rust on the engine's client library and label kernel, under `runtime/core/harness/` | The owner. D48 | Modules 26 to 29 specify it, and [the harness lane](../../history/plans/compiled-row-runtime/harness-lane.md) builds it |
| Deno is used at most to bundle browser files at build time | The owner, 2026-12-13. D43 | A deployment needs no Deno installation to run the server, any `cf` command or the files loaded in a browser (CORE-18, CONN-25). The harness and mount are separate programs. |
| A principal whose role is `reader` or higher reads a space's member list, `members()` and `myRole()` (for `reader` or higher) are space-confidential, and the list is to move under a label of its own | The owner | SPACE-16 and SPACE-21 give `members` to readers, LANG-125 and LANG-129 label `myRole()` (for `reader` or higher; viewer-confidential for `sender`) and `members()` with the space, and `changes` stays with owners |
| Presence is a part of the pattern language: fast, with no history, each writer owning what it shows, and gone when the writer is | The owner | LANG-130 to LANG-132, CLIENT-94 to CLIENT-97, SERVER-58, SERVER-59 |
| A guest frame's bridge is designed for this engine, and a guest is given profile records in which a principal is an opaque handle that the bridge maps: the viewer's where asked for, and the participants' where asked for, each apart | The owner | LANG-133 to LANG-135, CLIENT-98 to CLIENT-107 |
| An entry of a room goes when its session does, by whatever the transport's keepalive is, and no time removes one. A room is per space | The owner | CLIENT-94, SERVER-58 |
| Publishing presence is a write, and who may publish is decided as any write is | The owner | LABEL-106: a `writer` publishes by default, and a field's integrity requirements narrow that |
| A guest frame is granted pointer lock, a gamepad, and media that plays with no gesture only where its declaration asks for each, and never fullscreen | The owner | LANG-133, PLAN-104, CLIENT-74 |
| The address bar is a display to the viewer. A pattern may put a value private to the viewer in the URL of the viewer's page, after the `#`, which no browser sends to a server | The owner, 2026-12-22 | CLIENT-132 and SHARE-29. §8.10.6 of the specification gives a display the acting user as its audience |
| A presence entry is released to whoever may read its field, under a label the client derived and the server checked. A guest frame's label starts empty and is the label of what the frame sends | The owner | LABEL-106, LABEL-107 |
| A derived position causes a change only by issuing an event once for a key. It runs as the creator of the instance, or in the user scope as its user. `agent` is issued this way and runs as the principal whose event began the chain that made it due. It is run by the harness the requester delegated to in their home | The owner | LANG-136, LANG-137, VIEW-90, LABEL-108, EFFECT-61, EFFECT-62. D14 stands as written |
| A press on a declared control that shows a text makes that text a command. A command counts only for the run that its press started | The owner, 2026-12-24 | LANG-121, LABEL-129, EFFECT-62, RUN-15 |
| A request to an agent harness is announced by a notice in its requester's home space, which is what a harness follows. The request, its inputs, and its result stay in the space that asked | The owner | EFFECT-62, EFFECT-64, RUN-15 |
| One incremental execution engine serves every pattern feature and client kind over one memory image, with no stateless fallback evaluator | The owner. D50 | VIEW-91, VIEW-92, SERVER-60 |
| Cross-space derived views propagate in topological waves up to 16 hops, wake parked spaces only on rule triggers, catch up cold spaces from persisted watermarks, and record telemetry for idle-budgeted background catch-up of shared hubs | The owner. D51 | STORE-87, STORE-90, SERVER-61 to SERVER-63, XSPACE-57 to XSPACE-61 |
| Space membership in labels is evaluated by a point lookup against published space roles rather than by expanding member lists into per-principal disjunctions | The owner | LABEL-110, XSPACE-61 |
| Every interaction is signed with zero pre-flight nonce exchange; reviewed actions verify current-value disclosure digests at commit; and high-frequency burst edits reflect live to other clients as pending overlays that revert automatically if unsealed at their deadline | The owner. D52 | STORE-86, STORE-88, STORE-89, LABEL-111, CLIENT-65 to CLIENT-72, CLIENT-80, CLIENT-90, CLIENT-112 to CLIENT-116, CONN-26, SPACE-25 |
| A session of the principal's own key deletes, with no evidence of a gesture, a space that nobody else can read | The owner, 2026-12-22 | SPACE-26, which also refuses a space with a publication or an active invitation. Every other `delete` needs evidence of a gesture (SPACE-18), and a session under a delegation or with a scope deletes nothing without it |
| An agent's access lasts 30 days by default | The owner, 2026-12-23 | IDENT-8, for a delegation of the kind `acts-for`. A deployment may set another bound. The lifetimes of the other kinds are not part of this ruling |
| What a person removes leaves the space's file after 30 days, and the backups follow after a time of their own | The owner, 2026-12-25 | STORE-64, SERVER-46, EFFECT-60. A deployment may state another window. A lifetime that a pattern declares, and how a store stays verifiable after a deletion, are open questions of module 06 |
| Work that a person's own device left waiting goes ahead after the device is removed | The owner, 2026-12-25 | IDENT-20 |
| One event may make several instances, up to a stated bound | The owner, 2026-12-25 | LANG-88 |
| An agent's request for a picture at a web address is treated as its request for text. What an agent has read is to mark what it writes, later and for both | The owner, 2026-12-25 | EFFECT-76, AGENT-56 |
| A row with no ruling is built as proposed, marked, and behind a setting where it relaxes a rule | Module 08, rule 7 of the plan | Every rule of modules 21 to 23 on principals and members is built this way |

## Proposed decisions

Each is this specification's choice and is open to review. The
alternative is what was considered and not taken.

| | Decision | Alternative not taken | Why | Specified in |
| --- | --- | --- | --- | --- |
| D22 | Compatibility by named features and by a plan's format and profile, with no version number compared | One protocol version number, with a minimum the server accepts | A number orders changes that are not ordered: a client can lack one feature and have a later one. A feature that the server requires is also how a client is retired | CONN-5 to CONN-7, CONN-19 |
| D23 | One protocol for every client, and a client with no core is sent rows and no plans | A second interface for tools, over HTTP, with its own reads and writes | A second path has its own checks and its own bugs, and a tool's write would differ from a browser's | CONN-1, CALL-1, LIFE-49, LIFE-73 |
| D24 | One written form of address, with a server in it, one reader per language, and no rights | Keep the reference grammar of the Cell runtime, and find the server outside the address | That grammar names cells, scopes, and pins that this engine does not have, and LIFE-31 already ends its addresses | ADDR-1 to ADDR-21 |
| D25 | Discovery through exports and a fixed space instance, and no composed queries | A general read interface over relations | A relation is not an interface. Labels are declared on what a pattern exports, and a general read would have to invent them | READ-1 to READ-3, READ-13 |
| D26 | A space created by a signed genesis, members in a relation, equal owners, administration by verbs | Spaces and their one owner in the operator's configuration | Products create spaces for people at run time, and a second administrator and a lost key both need more than one owner | SPACE-1 to SPACE-25 |
| D27 | A device acts as its person, an agent acts as itself with its issuer's access, and a profile acts as itself | Every delegated session acts as the issuer. Or every delegated session acts as the delegate | A device is the person's own instrument and must not appear in labels. An agent's writes are not the person's, and a policy has to be able to tell | IDENT-9 to IDENT-17, and the table in "Which principal acts" |
| D28 | Sharing is built from a role, a grant, a delegation, an invitation, and the `sender` role, and products hold the rest | Offers, inboxes, and room allocation as services of the server | Each of those is state with an owner and a label, which is what a space is for. The engine then names no product | SHARE-1 to SHARE-19 |
| D29 | A save's condition on the lineage's revision, separate from the claim about the plan's hash | One check, on the hash of the plan the space runs | Two editors who change only comments produce equal plans, so a hash does not see the second one overwrite the first | LIFE-63 to LIFE-66 |
| D35 | The mount stays a Deno program using the TypeScript row client | Port the mount to the Rust client | The mount can use the same client as the shell. No ruling covers the mount. | [Module 24](24-surfaces.md), [launch path](../../history/plans/compiled-row-runtime/launch-path.md#how-they-are-built) |
| D36 | One connection carries several sessions, each with its own proof and one principal | Open a separate connection for every principal | A person and their profiles can share a connection while each keeps its own authority, subscriptions and lifetime. | CONN-24, IDENT-12 |
| D41 | A grant carries by the identifier it names or by a succession statement. A release statement is one, and a follow names the publisher for its owners' own statements only | Every statement by hash carries to any plan the space installs for the lineage. Or none carries, and each is issued again | The first lets a follow speak for a third principal who endorsed one plan. The second strands every endorsement at each release, which the owner ruled out | FOLLOW-36 to FOLLOW-38, LABEL-97 |
| D44 | The newest row of each group is written with forms the language has, a `Set` of the field's values and a sorted `filter` inside a `map`, and the engine answers a window of it by walking the order's index | A grouping method on a collection. Or a collection of groups that a handler keeps current | A method is a name the language adds, for a result the existing forms already state. A collection a handler keeps is derived data written by a handler, which LANG-51 rules out, and it costs a write at every event where the walk costs none | LANG-127, LANG-128, VIEW-88, VIEW-89 |
| D45 | A bulk write is ordinary events that each carry many rows, with a handler's fuel growing with the bytes its event carries | An import path beside the sequencer. Or one event sent in parts | A second path has its own checks, and replay would have to read two logs. An event in parts is state the server holds for a sender between messages. The cost is that one large event holds the space's writer for the time of its commit | CALL-30, CORE-111, STORE-83, SERVER-57 |
| D46 | A text search gives its best rows up to a bound, proposed at 1,000, and no row past it | Every match, to any depth | The owner's assumption of 2026-12-14: a ranked search is read from the top, and a search that needs more than about a thousand rows would be surprising. The bound is what lets the engine leave unscored a row that cannot be among them | SEARCH-44, SEARCH-45 |
| D47 | A text search scores a bounded number of the rows that match, the ones that entered the index last, and gives the best of the rows scored | Score every match, at a cost proportional to the collection. Or keep a second index of each word's rows in the order of their scores | The owner's ruling of 2026-12-15. Three words that most of a million rows hold cost seconds where every match is scored. A second index costs disk and a write for each token of each row. The cost is that the result is not the best of the matches where more rows match than the bound | SEARCH-46 |
| D49 | A pattern supplies values and the host acts: a link is an `a` whose `href` is a reference or a string, a handler's result may be opened, and the title is a property of the pattern's result. Nothing is opened without the person's own activation | A built-in that a handler or a derived value calls to move the page, and a string address or a script for an outside location | A built-in gives pattern code an act on the host's page, which a rule or a derived value could then take with nobody present. A reference cannot be made from text, so a typed `href` cannot name what the pattern was not given, and one element serves the shell and a mount in another page | LANG-138 to LANG-140, CLIENT-108 to CLIENT-111, LABEL-109 |
| D53 | An engine client keeps a replica in SQLite on every platform, in the server's table layout, and evaluates a view itself where it holds the view's whole input | A store of the client's own in IndexedDB that holds view output only. Or a record on the server of what each client holds | The owner's direction of 2026-12-18 is that a client runs the same kinds of queries as the server. One layout and one executor give that, and a server that keeps nothing per client can park a space to no memory. The cost is SQLite in the browser build | [Module 30](30-client-replica.md) |
| D54 | A native application that draws views links one core per reader in its process, its web views only draw, and its widgets are given a snapshot of public values and are not clients | A core in every web view, as in a browser tab. Or a second kind of drawing client that holds no state and is sent finished views by the server | The owner's ruling of 2026-12-18 is that there is one kind of drawing client, the one that keeps state. One core per reader holds each row once, keeps keys out of every page, and starts with no connection. A widget runs with no session and sometimes on a locked device, so it is given public values only. The cost is a message to another process for each gesture, which is not yet measured | CLIENT-117 to CLIENT-131, T-CLIENT-33 |
| D55 | The maintainers of the runtime are responsible for its updates, and no owner, publisher, or operator approves one | Every recompilation is an owner's or a publisher's act. Or a recompiled plan is installed only where nothing differs. Or an operator reviews the differences | Each update of Unicode data would stop every space until its owner acted. A rule of no difference keeps out compiler fixes. An operator may not see its users' sources. A person asked about each change learns to approve without reading, which an attacker can use. The cost is that a regression can reach spaces, and the checks that find it first are ours to build | CORE-63, CORE-113, LIFE-61, LIFE-90 to LIFE-93, FOLLOW-13 |

## New primitives

Each row is something these modules add to the engine, the use that
needs it, and why what modules 00 to 16 define does not serve that use.
Anything a pattern's rows can hold is not in this table, because it is
not added to the engine
([Product protocols](23-sharing-and-invitations.md#product-protocols)).

| Primitive | Use that needs it | Why what exists is not enough | Specified in |
| --- | --- | --- | --- |
| The server description and features | A tool built last month connects to a server deployed this week and has to learn which of the two must update | SERVER-44 versions the database file only, and the message table has no opening message | CONN-3 to CONN-7 |
| `challenge`, `open`, `welcome`, `refused`, `closing` | A client proves its principal, learns the server's identity and its limits, and is told why a session ended | SERVER-13 states that a session is authenticated by a signature and defines no messages | CONN-8 to CONN-17 |
| A row client | The command line calls a verb without loading a core and every plan | Every client of module 09 predicts, so it is sent plans and templates | CONN-1, READ-12 |
| The address form | A person pastes into a terminal what another person copied from a browser on another deployment | CLIENT-18 names a row only by an identifier the server sent in this session, and LIFE-52 gives no grammar | ADDR-1 to ADDR-13 |
| `resolve` | A tool holds an address and no session history | A `subscribe` needs an instance the session already holds | ADDR-14 to ADDR-16 |
| The `names` relation | A script calls "the orders instance" of a space and keeps working after the instance is replaced | An identifier designates one row for good, and a pattern's own rows cannot be read before the pattern's instance is found | ADDR-7, ADDR-17 |
| `describe` | The agent harness builds a tool per verb, with types and the author's description | The interface is in the plan (PLAN-51), and a row client is sent no plan | READ-4 to READ-9 |
| The `once` flag and a projection | The command line prints three fields of one view and exits | A `subscribe` holds a consumer until it is closed and sends whole rows | READ-10, READ-11 |
| A result, created rows, and a reason class in an outcome | A script creates an order and needs its identifier, or has to tell a refusal by policy from a failed precondition | The outcome of module 09 says committed or refused and lists positions | CALL-11 to CALL-14 |
| `Undisclosed` and `Withheld` | A caller's event committed and its result is confidential to someone else | LABEL-33 gives one uniform refusal, which a caller cannot tell from a refused event, so it sends the event again | CALL-15 to CALL-17 |
| `outcome` | A process sent an event, lost its connection, and restarted | A redelivery finds the outcome only by sending the whole event again, and runs it if it was never admitted | CALL-18 to CALL-22 |
| `create` and the genesis | A product makes a room for a meeting while the meeting starts | The directory of module 11 is the operator's, and nothing creates a space at run time | SPACE-1 to SPACE-8 |
| The member relation and roles | An owner adds a second administrator, and removes a member | The specification used "the space's owner" and "a member" and defined neither | SPACE-9 to SPACE-15 |
| The space instance | The command line lists members, and an event that changes them has an outcome and a retry key | A server route would have its own authentication, no outcome, and no retry | SPACE-16 to SPACE-21 |
| Evidence for a verb with no template | An owner grants a role from a terminal | CLIENT-65 signs a template, an action node, and a disclosure digest, and the space instance has none of them | SPACE-25 |
| A delegation and its chain | A person's phone acts as the person without holding the person's root key, and an agent acts for a person within a stated bound | SERVER-15 refers to a delegation form without parts, scope, expiry, or revocation | IDENT-5 to IDENT-21 |
| Pattern tests | A pattern's author runs the pattern's tests with one command, fast and with no browser, and a rewritten pattern's counterparts cover its verbs and its controls | LIFE-39 and LIFE-40 required counterparts and no module said what a test is or what runs one | LIFE-78 to LIFE-82 |
| Reading for a profile | A room looked at as a profile shows the person's own calendar, and no other member learns whose it is | A profile's session read nothing of its person's, and a wish from `home` found only the profile's home space | IDENT-24 |
| Several sessions on one connection | A person acts as two profiles and as themself from one client without three connections | IDENT-12 makes a session one principal, and a connection carried one session | CONN-24 |
| The control statement | A profile whose own key was discarded opens a session | No key exists that could sign a delegation for it | IDENT-11 |
| A scope a session states for itself | A mount for an agent's sandbox is sent nothing above a ceiling | Labels decide what a principal may read, and a session of that principal may read all of it | IDENT-17 |
| An invitation | An owner shares a link before knowing which principal will open it | A grant names a principal | SHARE-3 to SHARE-13 |
| The `sender` role | A person offers a space to someone whose home space they cannot read | The lowest role admits reading, so a write into a space needs read access to it | SHARE-14 to SHARE-17 |
| The revision and a save's condition | Two editors save the same pattern, and the second has to be told | The claim of LIFE-54 compares plan hashes, which are equal when only comments differ | LIFE-63 to LIFE-65 |
| A save's retry key and `check` | An editor's save is cut off, or the editor wants to know whether stored data fits before installing | A `save` had no identifier to find it by, and every save installed | LIFE-66, LIFE-67 |
| Views and verbs for lineages, instances, and branches | A developer rehearses an upgrade on a branch and discards it | LIFE-18 to LIFE-25 define the behaviors and no message reaches them | LIFE-68 to LIFE-70 |
| A publication and a release statement | A team changes a pattern that forty spaces run, and each of those spaces has to tell the team's next version from anyone else's code | A `save` reaches one space and is admitted from its owner. LIFE-60 named a successor version and no way to publish one | FOLLOW-1 to FOLLOW-8 |
| A follow | A person's home space takes the next version of its pattern while the person is away, and a room takes it when a guest opens it | LIFE-59 admitted an upgrade from an owner's own session only, and LIFE-61 installs nothing because a space was opened | FOLLOW-9 to FOLLOW-15 |
| An upgrade the server submits, with its record | An update has to happen on whoever's visit comes first, and must not be that visitor's act | An event's acting principal was its session's, and the one event with no session, a rule's firing, installs nothing | FOLLOW-21, FOLLOW-27, FOLLOW-29, LABEL-99 |
| Reach, and the record of what each release adds | A later version starts sending orders to a printing service, and an owner sees that it does, from which release, and before the hold ends | An upgrade compared relations, fields, verbs, and labels (LIFE-10), and nothing compared what a plan may send or whom it admits | FOLLOW-31 to FOLLOW-35 |
| A standing follow | Members bring kinds of card into a room by reference, and each kind takes its publisher's fixes with no owner following each one | A lineage that arrived by a pattern reference had no follow (FOLLOW-14) | FOLLOW-55 |
| An operator's command that wakes followers | A fix for a defect has to reach the spaces nobody has opened for a month | A release was installed at a space's next occasion, and a parked space has none | FOLLOW-54 |
| The material request | A following space on another server fetches a release's plan | XSPACE-18 listed no message that carries a plan, and DATA-72 read a plan from its home without one | FOLLOW-41 |
| A deprecation, and a replacement map | A pattern is replaced by another, an agent that maintains a space has to learn that and what to do, and the printing service bound for the first is bound for the second | Nothing told a space anything about a pattern except a plan, and no statement joined two lineages | FOLLOW-49, FOLLOW-56 to FOLLOW-58 |

## Open owner questions

Each is in a module's "Open questions". None is settled by a requirement,
and an implementer does not settle one silently.

| | Question | Module |
| --- | --- | --- |
| Q1 | In a social space, is the acting principal the profile or the person? D27 proposes the profile, which changes what the Cell runtime records | 22 |
| Q3 | May an agent hold standing access under a delegation, or only access for the length of one request? | 22, 10 |
| Q4 | How is a root key replaced when it is lost or exposed? The hybrid identity specification leaves the statement for a later key unspecified | 22 |
| Q5 | When every owner of a space has lost their keys, may the operator name a new owner, and what record does that leave? | 21 |
| Q6 | May a home space have readers and writers, or only its person and senders? | 21 |
| Q7 | Is a space's root lineage enough to say what the space is for, or does a space carry a kind? | 21 |
| Q8 | How does a space move to another deployment, and does the earlier deployment forward to it? | 18, 21, 11 |
| Q9 | Does a deployment have one authority, or a rule from a space's identifier to one of several? | 17 |
| Q10 | Is the scheme of an address `cf`, or a location under `https` that an operating system can open? | 18 |
| Q11 | May a released name be bound again at once? | 18 |
| Q12 | May a person with no identity preview an invitation, or read anything, before signing in? | 23 |
| Q13 | Does a redeemer's own deployment vouch for the server an invitation names? | 23 |
| Q14 | Is there a way to write a field that no verb writes, for development? | 13 |
| Q15 | Where are patterns published and found, and how does that relate to successor versions? | 13 |
| Q16 | May an owner read more of a space's past online than the times of its positions? | 19, 13 |
| Q17 | Which services outside a space must the new deployment serve at its first release, and under which credential? | 24, 11 |
| Q18 | The numbers with no default: the retry window, the lifetimes of a session, a build, the description, a delegation that is not an agent's, and an invitation, the uses of an invitation, and the spaces a principal may create | 17, 20, 21, 22, 23 |
| Q19 | The exit status the command line gives for each class of outcome | 20 |
| Q20 | May a pattern declare a release of the one fact that an action was taken, for a handler that branches on confidential data? | 20 |
| Q22 | May a host's own native control produce evidence of a gesture, as the shell's surface and a terminal's prompt do? | 09, 21, 24 |
| Q25 | May a deployment restrict which principals open a session at all? CONN-23 lets configuration bound who creates a space and nothing else, so that `everyone` and an invitation by secret admit a principal the operator never listed | 17 |
| Q26 | How long may one event hold a space's writer? `event-bytes` bounds it, and the large-store targets ask for an event of at least 8 MiB | 20, 06 |
| Q28 | May a service that keeps a person's root key sign as the person: a device's delegation on the one-time code it made, and each renewal the linked device asks for, with nobody present (IDENT-27 to IDENT-29)? | 22, 24 |

## Rulings the CFC specification has to make

[Rulings needed](08-labels-and-policy.md#rulings-needed) holds each row
with its reason. This table groups them, and says which are behind a
setting because they relax a rule that is already ruled. Every row is
built as proposed and marked.

| Topic | Rows | Requirements | Setting |
| --- | --- | --- | --- |
| Outcomes | The parts of an outcome under separate labels. What the sender of an undisclosed outcome learns. An outcome delivered after access changed | CALL-15, CALL-16, CALL-21 | None |
| Metadata | Who may read an interface. Listings as row-set reads. A name readable by every reader. One result for everything not found | READ-6, READ-15, READ-16, ADDR-15, ADDR-17, SPACE-23 | None |
| Members | A principal's role where `everyone` has an entry. Several owners, the last owner, no owner by configuration. Adding a member as a release. Removing a member. The members of a home space. Evidence for a verb with no template | SPACE-11 to SPACE-18, SPACE-25 | None |
| Sending without reading | A role that admits a write without a read, and the label of what it writes | SPACE-10, SHARE-14 to SHARE-16 | `sender_role` |
| Delegation | The acting principal of a device's session. A profile that acts as itself. The acting principal, integrity, and access of an agent's session. A bound a session states for itself. When a revoked delegation stops. A device linked by the holder of a root key | IDENT-9 to IDENT-21, IDENT-27 to IDENT-29 | None |
| Invitations | An invitation addressed to a principal. What a preview shows | SHARE-3, SHARE-9, SHARE-11 | None |
| Invitations by a secret | An invitation redeemed by a secret | SHARE-4 | `invitation_by_secret` |
| Administration | An owner reads the bundle of a lineage with no instance. An owner reads the times of a space's positions | LIFE-68, LIFE-72 | None |
| Following | Ruled by the owner: the acting principal of an upgrade under a follow, a follow whose issuer is no longer an owner, what a release may add, who records a follow, and the installer of a rule a release adds. Open: what a follow conveys, who reads a publication, and what a follower's read tells the source | LABEL-99, FOLLOW-7, FOLLOW-10, FOLLOW-12, FOLLOW-27, FOLLOW-28, FOLLOW-32 to FOLLOW-34, FOLLOW-43 | None |
| Trust in a successor | A release statement as a succession statement, a follow as naming who states successions for its owners' statements, and a replacement map as the one statement that joins two lineages | LABEL-97, FOLLOW-37, FOLLOW-58 | `successor_trust`, which the owner ruled is removed when the row is ruled |

The specification has no model of identity or of one principal acting
for another, so the rows on delegation are not gaps in an existing rule.
They ask for a rule where there is none, and D27 is the proposal. The
rows on following are of the same kind. §4.8 of the specification has a
user delegate trust in code to a verifier, and §4.4.4 says a changed
module never retargets an old label. Neither says who acts when code is
replaced with nobody present. D39 and D40 are the owner's rulings on
that, and each is filed with the specification.

## What is deliberately not provided

[Surfaces](24-surfaces.md#what-is-not-served) lists each need that no
requirement serves, with the reason. The ones that follow from a decision
above:

| Not provided | Follows from |
| --- | --- |
| A write to a field by its address | D23, LIFE-73 |
| A listing of a server's spaces or a principal's spaces | D25, SPACE-24 |
| A space named by a word from which a key is derived | D24, ADDR-20 |
| An address, a session, or a link of the Cell runtime | D19, LIFE-31, ADDR-20 |
| An identifier, a signature, or a binding of an Ed25519 key | D30, IDENT-23 |
| A message that cancels an event | CALL-26 |
| A copy of a space's file served by the server | LIFE-74 |
| A role for a service or an operator by configuration | D26, SPACE-14 |
| A copy of a person's root key on each device | D27, IDENT-10 |
| An instance that runs another version than the rest of its lineage in a space, or opts out of an update alone | D20, FOLLOW-15 |
| A list of the spaces that follow a publication | D39, FOLLOW-7, FOLLOW-43 |
| A release installed by its publisher's own session in a following space | D39, FOLLOW-28 |
| A return to an earlier release as a downgrade | LIFE-17, FOLLOW-47 |
| An instance or a row moved from a pattern to the pattern that replaces it | D42, FOLLOW-58 |
| A release held back, or installed in part, because of what it adds | D40, FOLLOW-32 |
