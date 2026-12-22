# Surfaces

Module 24 of [the runtime](README.md). It is a coverage
matrix: for each surface that has to work when this engine replaces the
existing runtime, it lists what the surface needs and which requirement of
this specification serves the need. Review it with knowledge of the surface
you maintain: the command line, the file-system mount, the inspector, the
shell, the agent harness, CFS and Loom, Weaver, or Web Weaver.

## Scope

A _surface_ is a program through which a person, an agent, or an operator
reaches a space. Each section below says what kind of client the surface is
([CONN-1](17-connection-and-compatibility.md#kinds-of-client)) and gives a
table. A row names one thing the surface does, the requirements of other
modules that serve it, and how, in one sentence.

This module states no requirement of its own and no test. A row is a claim
that the requirements it cites are enough to build that part of the
surface. A surface that cannot be built from them is a finding against
those requirements or against this matrix.

A row whose second column is `Not served` is a need the specification does
not serve. The row says why: a requirement rules the need out, or an open
question leaves it undecided. [What is not served](#what-is-not-served)
collects those rows.

Some needs are served by rows of a pattern and not by the engine, because
the core and the server hold nothing that names a product (SHARE-2). Such a
row cites the requirement that says so, and the product keeps the pattern.
[Product protocols](23-sharing-and-invitations.md#product-protocols) lists
what each is built from.

A need that concerns only the machine a tool runs on, such as a file's
mode, the storage of a key file, or the end of a child process, needs
nothing from a server and has no row.

## The command line

The client commands of `cf` use an authenticated row
session (CONN-1, LIFE-49) and require no local core. Each message and each
verb of the space instance that a person or an agent uses has a command
(LIFE-75). The same binary hosts the server, runs isolated compiles
(SERVER-51) and runs pattern tests locally (LIFE-78). LIFE-53 covers the
source commands and `init`, `serve`, `dev` and `home setup`.

| Need | Served by | How |
| --- | --- | --- |
| Find a deployment and what it supports | CONN-3, CONN-4, ADDR-3 | The authority of an address locates the server description, which states the socket, the features, the plan formats, and the compiler's version to a request with no credential. |
| Open a session from a key file | SERVER-13, CONN-8, CONN-9, IDENT-7 | The command signs the server's challenge, presents a chain of delegations where it holds one, and reads its principal, its limits, and the retry window from `welcome`. |
| Learn which side has to update | CONN-7, CONN-11, CONN-17 | A session is refused or closed with the names of the features one side lacks, and no build identifier decides it. |
| Name anything by one written form | ADDR-1, ADDR-11, ADDR-12, ADDR-13, LIFE-52 | Every command reads what a person types in the lenient mode and prints the canonical address. |
| Resolve an address or a name | ADDR-14, ADDR-15, ADDR-17, SPACE-4 | `resolve` returns found, not found, or unavailable, creates nothing, and returns one result for everything the principal may not learn of. |
| Create a space | SPACE-5, SPACE-6, SPACE-7 | `create` carries a signed genesis, makes the sender the first owner, and returns the same result when it is sent again. |
| Describe an instance and complete names in a shell | READ-4, READ-5, READ-7, READ-8 | `describe` returns each export with its types, its author's description, and whether this principal may call it, and it writes nothing. |
| Read a value once | READ-10, READ-11, READ-13, READ-16 | A `subscribe` with `once` returns one `first` at a stated durable position, narrowed by a window and a projection, and commits nothing. |
| Follow a view until stopped | READ-14, CONN-15 | A subscription pushes each change, and a lost one is reported by a `refusal` or by a new `first`. |
| List and search what a space holds | READ-2, READ-3, LIFE-68, ADDR-17 | An owner reads the `lineages` and `instances` views, every reader reads `names`, and a search is a declared parameter of a query the root pattern exports. |
| Call a verb | CALL-1, CALL-2, CALL-5, CALL-6 | The command reads the verb's types from `described` and sends one `event` with a client event identifier, and a message that fails a check is rejected and leaves no record. |
| Find an outcome after a lost response | CALL-10, CALL-18, CALL-20 | The command writes the message to a journal before it sends, and sends it again or sends `outcome` from any session of the same principal. |
| Report every class of result | CALL-14, CALL-16, CALL-17, LIFE-75 | The exit status tells a committed outcome, each class of refusal, an undisclosed outcome, and an unsettled event apart, and a withheld result is printed as withheld. |
| Check, save, and fetch a pattern's source | LIFE-53, LIFE-54, LIFE-64, LIFE-66, LIFE-67, LIFE-72 | A `save` carries the bundle, a condition on the lineage's revision, and a client event identifier, a `save` with `check` writes nothing, and an owner's `source` request returns the bundle. |
| Test a pattern | LIFE-78, LIFE-79, LIFE-80, LIFE-81, LIFE-82 | The command compiles a test file written in the pattern language and runs its steps in its own process, as principals it makes, by sends to verbs and by activations of rendered controls, with no server process and no browser. |
| Make, bind, and remove an instance | LIFE-69, XSPACE-37 | `instantiate`, `bind`, `remove`, and `forget` are verbs of the space instance, and a binding is checked against the export's contract when it is made. |
| Rehearse a change and read an earlier state | LIFE-16, LIFE-68, LIFE-69, LIFE-70 | An owner reads durable positions from `history`, makes a branch at one, reads or saves on the branch, and merges or discards it. |
| List members, leave, and redeem an invitation | SPACE-16, SPACE-19, SHARE-9 | Each is a read or a verb of the space instance that needs no evidence of a gesture. |
| Issue, list, and revoke a delegation | IDENT-5, IDENT-10, IDENT-18, IDENT-19 | The command signs a delegation with a root key it asks for at that moment, records it in the home space, and revokes it by a verb there. |
| Change members, issue an invitation, delete a space, or recover, from a terminal | SPACE-18, SPACE-25, SHARE-5, LIFE-69, LIFE-75 | The command shows the verb's arguments at a prompt, signs zero-round-trip evidence of the kind `terminal` over them and the session anchor, and sends nothing when its input is not a terminal. |
| Retire an identity with nobody present | SPACE-24, SPACE-26 | On a session of the principal's own key, the command reads the spaces the home space lists and its role in each, deletes with no evidence each one it owns that the server admits, keeps and names every other one, and deletes the home space last. A run that stops part-way leaves the home space, and a second run carries on. |
| Write a field or a label by its address | Not served | LIFE-73 lets a tool change a row only through an exported verb, and a label follows from the pattern's declarations. |
| Name a space by a word that derives a key | Not served | ADDR-20 refuses a space written as a name, and a person's label for a space is a row in the home space (SPACE-24). |
| List the spaces of a server or of a principal | Not served | SPACE-24 defines no message that lists them. |
| Read other principals' events or the batch log online | Not served | READ-18 keeps them offline, for the inspector. |
| Print a rendered view | Not served | READ-12 sends a row client no template, so the command prints the rows of an exported view. |
| Keep versions of a pattern outside a space, share them, and mark one stable | Not served | Where patterns are published and found is an open question of module 13. |
| Read the cause of a fault as the pattern's owner | Not served | SERVER-37 sends the cause to the operator's log and to no caller. |

## The file-system mount

The file-system mount is a row client that holds one session as its
owner's principal (CONN-1, LIFE-49). It shows what `resolve`, `describe`,
and exported views return as directories and files, and it sends a write
as an event. The layout below is an illustration and not a requirement.
Whether a view's rows are files or one file is an
[open question](13-lifecycle-and-migration.md#open-questions).

```text
<mount>/
  did:peer:3zQmBakerySpace/       one directory per space
    ~root/                        the root instance
    ~space/                       the space instance
      names/                      one of its views
      name                        one of its verbs
    orders/                       a bound name, shown as its instance
      all/                        a view: one file per row
        cfrow1:9f2c...41          the value of one order
      add                         a verb
      total                       an output: one file
```

Under a space there is `~root`, `~space`, and one entry per bound name.
Under an instance there is one entry per export. A view is a directory of
rows named by row identifier, and each row is a file of the row's value. A
verb is a file: a write to it sends an event with the written bytes as its
arguments, and a read of it returns the outcome. A write returns after the
outcome arrives, and a refusal or a fault is a failure of the write
(LIFE-73).

| Need | Served by | How |
| --- | --- | --- |
| Mount a space without creating it | ADDR-14, ADDR-15, SPACE-4 | The mount resolves the space's address, and its status tells not found from unavailable, where not found covers a missing space and one its principal has no role in. |
| Find the home space | SPACE-1 | The home space's identifier is the principal identifier of the mount's owner. |
| Show the entries of a space | ADDR-9, ADDR-17, READ-2 | The two reserved instances always resolve, and the `names` view lists each bound name. |
| Show an instance's exports and their types | READ-4, READ-8 | `described` gives each export's kind and structural type, from which the mount lays out files. |
| Show a view's rows as files | READ-10, READ-11, READ-12, ADDR-6 | A read returns rows that the mount decodes with the interface from `describe` and names by row identifier. |
| Show a reference as a link | ADDR-4, ADDR-7, READ-13 | A stored reference holds an identifier, so the link names the row's own entry, and the `row` query reads a row no listed view holds. |
| Rebuild only what changed | READ-14, CONN-18 | A subscription pushes each change to a view, and a subscription that fell behind receives a new `first`. |
| Learn of lost access and a lost connection | SPACE-15, CONN-14, CONN-17 | A subscription whose role fell receives a `refusal`, and a session that ends receives `closing` with a reason. |
| Call a verb by writing a file | CALL-1, CALL-2, CALL-8 | The write is one `event` with a client event identifier, and it settles once. |
| Return from a write only after the outcome | LIFE-73, CALL-9, CALL-14 | The outcome arrives after it is durable, and the mount maps each class of refusal to an error of the write. |
| Find the outcome of an interrupted write | CALL-10, CALL-18 | The mount keeps the message until it settles and sends it again or sends `outcome`. |
| Read and replace a pattern's source as files | LIFE-54, LIFE-64, LIFE-72 | An owner's `source` request returns the bundle, and a write is a `save` with a condition on the revision the mount read. |
| Show labels as attributes of files | CLIENT-20, READ-8 | Each row the mount is sent carries its label identifiers and their dictionary, and `described` states each field's declared label derivation. |
| Bound what the mount is sent | IDENT-17, CONN-8 | The mount states a bound on reads when it opens its session, and the server sends nothing above it. |
| Give an agent's sandbox a view of a space | IDENT-14, IDENT-17 | A mount opened under a delegation shows what the delegation's scope and bound on reads admit. |
| Change a value by editing, renaming, or deleting a file | Not served | LIFE-73 defines no write of a field by its address, so the mount refuses the operation unless an exported verb performs it. |

## The inspector

The inspector is offline. It reads a space's file read-only through the
native build of the core and opens no session (LIFE-50). The file is one
that the operator's backup produced (LIFE-74).

| Need | Served by | How |
| --- | --- | --- |
| Open a copied file and change nothing | LIFE-50 | The inspector opens the file read-only, and the one decoder of rows, labels, and the batch log is the core's. |
| Show what a space holds | LIFE-51 | It shows rows with their labels expanded, plans and their hashes, source records and modules, instances, bindings, and overrides. |
| Show how a space reached its state | LIFE-51, LIFE-13, LIFE-25 | It shows the batch log and each event with its outcome and the plan hash it ran under, as far back as the log is retained. |
| Show who acted | LIFE-51, IDENT-16, SERVER-16 | An event's record holds its acting principal and its time, and for a session that acts for another the delegate and each delegation. |
| Show membership and sharing | LIFE-74 | It shows the member relation and its changes, invitations and redemptions, names, and recorded delegations and revocations. |
| Show administration | LIFE-74, LIFE-62, LIFE-63 | It shows each lineage's revision and succession, and the space's branches. |
| Show effects in flight | LIFE-51, EFFECT-11, EFFECT-12 | It shows the outbox with each attempt's reservation and egress record. |
| Accept and print addresses | ADDR-13, LIFE-52 | It calls the one reader and writer of addresses that every tool calls. |
| Obtain the file | LIFE-74, SERVER-46 | The operator takes a backup at a durable position and hands the file to whoever may hold it (READ-18). |
| Try an upgrade on a copy | LIFE-16, LIFE-70 | A rehearsal runs on a branch or a writable copy and writes nothing to the original. |
| Fetch a space's file from a running server | Not served | LIFE-74 has the server serve no route that returns a space's file or its tables. |
| Filter what is shown for a reader who is not the operator | Not served | READ-18 gives the whole file to whoever the operator lets hold it, and no requirement has the inspector apply a reader's access. |
| Change a store offline | Not served | LIFE-50 makes the inspector read-only, and a change is an event (LIFE-49) or a host operation of the operator (SPACE-14). |

## The shell

The shell is an engine client (CONN-1). It loads a build of the core,
applies deltas, predicts, signs evidence of a gesture, and draws the
surface on which a person confirms a reviewed action. A host that embeds
the shell serves the same build and holds no key of the person.

| Need | Served by | How |
| --- | --- | --- |
| Sign in on any device as the same person | IDENT-1, IDENT-9, IDENT-10 | The device makes a key and receives a `represents` delegation from a root key that comes from a passkey, a recovery phrase, or a key file. |
| Have a home space that lists the person's spaces | SPACE-1, SPACE-5, SPACE-24 | The home space's identifier is the person's, a client creates it with `create`, and the list is rows that clients write there. |
| Open an address without creating anything | SPACE-4, ADDR-15, SPACE-5 | An address that designates nothing returns not found, and the shell offers a `create` with a new identifier. |
| Tell an unreachable server from a missing space | CONN-11, ADDR-14 | A connection that fails, a session refused as `unavailable`, and a resolution that is unavailable each differ from not found, which is a result the server returns. |
| Show an empty space to its owner and to others | ADDR-9, LIFE-69 | `~root` designates nothing in a space with no root, and only an owner may `instantiate` the root. |
| Stop showing a space when access is lost, and recover when it is granted | SPACE-15, CONN-22 | A subscription whose role fell receives a `refusal` in that batch's frame, and a role that rose needs no new connection because a role is asked again at each use. |
| Reconnect and keep unconfirmed actions | CONN-15, CONN-16, CLIENT-17, CLIENT-112, CALL-10, CALL-18, CALL-20 | The shell subscribes again from its positions, excludes any unjournaled restore gap since `sent_generation` (from `first` or `outcome`) before re-signing and sending unsettled ordinary events with the same identifiers, and always queries `outcome` first for any uncertain reviewed action as CALL-10 specifies (applying `Settled` including after a `SERVER-49` restore, waiting on `Admitted`, entering `Unknowable` if `NotRecorded` falls before `trimmed_before_ms` or cannot exclude a `journal_gap_gen`, and presenting the action for a fresh gesture only when `NotRecorded` proves non-execution). |
| Load a newer build without losing actions | CONN-11, CONN-17, CONN-21 | Told `update-required`, the shell stores its unsettled events for the new build or shows them to the person before it replaces itself. |
| Load every file of its own build after an upgrade | CONN-20 | Files are served at locations that contain their digest for as long as the description lists the build. |
| Detect a restored store | CONN-16 | A `first` and a `frame` state the generation, and a client that holds rows of another generation discards them. |
| Show a first screen in one round trip | CLIENT-57, CLIENT-79, CONN-13 | One request that carries the session's token in a header returns plans, rows, and a filled change list. |
| Put a space, an instance, and a place in it in the page's location | ADDR-21, ADDR-11 | The location holds the canonical address as one component, and the shell keeps its own state, such as a panel or an embedded mode, beside it. |
| Join by a link | SHARE-6, SHARE-8, SHARE-9, SHARE-11 | The secret is in the fragment, the shell removes it before any request, shows the preview, and sends `redeem` when the person asks to join. |
| Manage members and invitations as an owner | SPACE-16, SPACE-17, SPACE-18, SHARE-5, SHARE-7, SHARE-12 | The shell reads the owner views and sends `grant`, `revoke`, and `invite` with evidence of a gesture. |
| Make a room in a space of its own, and add a member, from inside a pattern | CLIENT-93, SHARE-24, SHARE-23 | The view proposes the act through the space control, the shell shows it on its own surface and sends the person's own events, and the pattern is then sent an event to record the result. |
| Show a control only to an owner | LANG-125 | A view evaluates the role for each viewer. The result carries the target space's label for `reader` and higher. A `sender` result or a refusal is confidential to the viewer. |
| Activate a reviewed action | CLIENT-65, CLIENT-66, CLIENT-69, CLIENT-73, CLIENT-90 | The shell signs the paired control's activation over the session anchor and disclosure digest. Commit consumes the gesture digest. When a separate confirmation is required, the shell draws it outside the pattern. |
| Browse history and go back | LIFE-68, LIFE-69, LIFE-70, LIFE-24 | An owner reads `history`, views the space on a branch made at a position, and sends `recover` as a reviewed action. |
| Return one pattern to an earlier version and keep its data | LIFE-62, LIFE-56, LIFE-17 | The succession names each earlier bundle, and saving one again is a plan upgrade, because there is no downgrade. |
| Show other people's pointers, a drag in progress, and who has a view open | LANG-130, CLIENT-94, CLIENT-95, SERVER-59 | A pattern declares a presence field, each session publishes its own value with no transaction, and an entry is gone when its session is. |
| Edit one text with other people | CLIENT-82, CLIENT-85 | An editor is sent edits with their versions and maps them over its own, and carets are presence that is never stored. |
| Embed the shell in another application | IDENT-22, CONN-20 | The host serves a build it verified from the manifest, and it acts only through a delegation to a key it made. |
| Run a pattern's guest frame | CLIENT-74, CLIENT-75, CLIENT-98 to CLIENT-101 | The frame has no network access, is given one snapshot and then changes of the values and rows its contract names, and sends events to the verbs it was passed, each with an outcome. |
| Tell a guest who is looking and who is in the space | LANG-135, CLIENT-103 | Each is given only where the pattern's contract asks for it, as profile records in which a principal is an opaque handle. |
| Ship pictures, fonts, sounds, and WebAssembly with a guest | PLAN-104, CLIENT-104, CLIENT-105 | The files are bytes of the bundle, covered by the plan's hash, fetched by the client, and handed to the frame with no request leaving it. |
| Tell a deleted space from one the person may not open | Not served | SPACE-23 and ADDR-15 return one refusal for both, to every principal. |
| Let a pattern move the page to another instance, set its title, or offer an outside location | LANG-138 to LANG-140, CLIENT-108 to CLIENT-111 | The pattern supplies a link typed by a reference or a string, a result to open, and a title, and the shell acts on the person's own activation: it moves its location, sets the page's title, or opens a new tab that has no opener. |
| Show the engine's counts, timings, and traces in the page | Not served | SERVER-40 and LABEL-34 keep them from every session, and an owner reads a plan's source with `source` (LIFE-72). |
| Read a space with no identity | Not served | Every session is authenticated (SERVER-13), and a preview with no principal is an open question of module 23. |

## The agent harness

The agent harness is a row client (CONN-1). It opens a session from a key
file with a key of its own and an `acts-for` delegation from the person it
works for, and its session's principal is that person (IDENT-13). The
server treats its events as it treats any session's (EFFECT-49). A
background worker that runs a person's agent requests is the same kind of
client.

The ordinary harness run selects its client from the target address.
A row address selects the row client without a backend flag. The harness
reads the signed description at the address's authority (CONN-3). If the
description is missing, invalid or names another deployment, the run
fails without falling back to another client. The model loop gets its
tools from the target's `described` interface.

| Run setting | Environment default | Meaning on a row session |
| --- | --- | --- |
| `--fabric-space ADDRESS` | `CF_HARNESS_FABRIC_SPACE` | Target instance, bound name, `~root` or `~space`. Its authority rules out a separate `--fabric-api-url`. |
| `--fabric-identity FILE` | `CF_HARNESS_FABRIC_IDENTITY` | The agent's own signing key in the form written by `cf keygen`. |
| `--fabric-delegation FILE` | `CF_HARNESS_FABRIC_DELEGATION` | Required `acts-for` chain from the person to the agent. Repeat the flag in issuer order for multiple links. |
| `--fabric-deployment DID` | `CF_HARNESS_FABRIC_DEPLOYMENT` | Required deployment identifier. A run without a person present must verify which deployment it reached. |
| `--max-confidentiality JSON` | None | Read ceiling stated at session open (IDENT-17), a JSON array of user DIDs or user atoms. It defaults to public reads. |

| Need | Served by | How |
| --- | --- | --- |
| Open a session with no person present | SERVER-13, CONN-8, IDENT-13 | The harness signs with its own key and presents the chain, and its session's principal is the person it acts for. |
| Act within what a person delegated | IDENT-5, IDENT-6, IDENT-14, IDENT-16 | The scope bounds the spaces, the role, and the verbs, the session's access is the issuer's narrowed by each link, and each write records whom it was made for. |
| Lose access when the delegation ends | IDENT-8, IDENT-18, IDENT-20 | An expiry or a revocation is applied at the next use, and the session receives `closing` with the reason `authority`. |
| Bound what a model is shown | IDENT-17, IDENT-6 | The session states a bound on reads when it opens, the server sends nothing above it, and a bound the server cannot apply refuses the session. |
| Record what a run ran under | CONN-3, CONN-5, CONN-9 | The server description lists the features and `welcome` states the limits, and neither depends on a space. |
| Find an instance by name | ADDR-14, ADDR-15, ADDR-17 | A name resolves to an identifier or to not found, which is the same for a missing name and one the session may not learn of. |
| Build tools from what an instance exports | READ-4, READ-5, READ-6, READ-9 | The harness makes a tool from each verb and query that `described` says the session may use, with the author's description and a class from the declared effects. |
| Describe a type without reading values | READ-7, READ-8 | `described` depends on installed plans, authenticated bindings, and the principal's access, carries structural types with each field's label derivation, and carries no count of rows. |
| Read a value with its label | READ-10, READ-13, CLIENT-20 | A read returns rows with their label identifiers and commits nothing, and `row` reads a row the session holds a reference to. |
| Pass references in a tool call | CALL-4, ADDR-16, EFFECT-41 | A reference position takes an identifier the session holds or an address, a string elsewhere stays data, and a model names a row by a handle of the turn. |
| Run each tool call once | EFFECT-43, CALL-2, CALL-20 | The client event identifier is derived from the model's response and the call's ordinal, so a response handled twice sends the same event. |
| Tell a model what happened | CALL-8, CALL-14, CALL-16, CALL-17 | A result is committed, refused with a class, withheld, or undisclosed, and the harness sends nothing again for the last two. |
| Stop waiting and find the outcome later | CALL-18, CALL-22 | The harness sends `outcome` for the derived identifier within the retry window. |
| Hold an action for a person's review | EFFECT-45, IDENT-15, CLIENT-65 | The tool call is stored as a proposal, the session carries no evidence, and a person's gesture in the shell commits it. |
| Make, name, and revise an instance | LIFE-54, LIFE-59, IDENT-15, LIFE-69, ADDR-17 | A session whose scope holds the `owner` role saves a bundle, a `writer` sends `instantiate`, and `name` is refused where the name is bound. |
| List and remove what the agent made | LIFE-68, LIFE-69 | A session whose scope holds the `owner` role reads `instances`, which states the principal that made each one, and that principal or an owner sends `remove`. |
| Start a task from a pattern | EFFECT-48, EFFECT-8, EFFECT-9, EFFECT-10 | A handler enqueues one request to the harness's sink, checked against the sink's ceiling, with a key that an event delivered again reproduces. |
| Learn of new requests without polling | READ-14 | A worker subscribes to the view that lists requests and is told when the subscription is lost. |
| Claim a request, renew a lease, and report progress | STORE-22, SHARE-2 | Claims, leases, and progress are rows of a pattern, and a verb with a guard on the row version admits one claimant. |
| List a person's requests across spaces | XSPACE-9, XSPACE-10 | The commit that records a request causes an event in the person's home space, delivered with a retry key. |
| Stop a run | EFFECT-39, CALL-26 | The agent's pattern exports `stop`, which is called like any verb. |
| Cancel an event that was sent | Not served | CALL-26 defines no message that cancels an event, and an admitted event settles. |

## CFS and Loom

CFS is a row client (CONN-1). It holds sessions for a person's devices,
each under a delegation to a key the device made (IDENT-10), or it acts
under a delegation of its own. Loom's state is rows of patterns, and the
engine holds no relation, verb, or route for it (SHARE-2).

| Need | Served by | How |
| --- | --- | --- |
| Create a space for a Loom and finish an interrupted creation | SPACE-2, SPACE-5, SPACE-7, LIFE-69 | `create` returns after the space is durable and is idempotent by identifier, and the root is made once by `instantiate`. |
| Decide which product draws a space | SPACE-3, SPACE-16 | A client reads the root lineage from the `space` view. |
| Check what a root offers before using it | READ-4, READ-7 | `describe` returns the root's verbs and types as data and runs nothing. |
| List members and remove one | SPACE-13, SPACE-16, SPACE-17, SPACE-18 | Every `reader` or higher reads `members`, owners read `changes`, each member reads its own role from `me`, and `revoke` by any owner is a reviewed action that never leaves a space with no owner. |
| Leave a space | SPACE-19, SHARE-18 | `leave` removes the principal's own entry, and the client then removes the row in the home space. |
| End a removed member's reading | SPACE-15 | The role is checked at each use, and the member's subscriptions receive a `refusal` in the frame of the batch that changed it. |
| Invite a person by a link | SHARE-3, SHARE-4, SHARE-5, SHARE-6 | An owner sends `invite` as a reviewed action for an open invitation with a role, uses, and an expiry, and the secret travels only in the link's fragment. |
| Join, and retry a join | SHARE-8, SHARE-9, SHARE-10, SHARE-13 | `redeem`, sent from a session with no `acts-for` link, grants and records in one transaction, a second one by the same principal spends no use, and neither a retry nor a restore adds a removed member again. |
| Preview before joining | SHARE-11 | The view `invitation` returns the note, the role, the expiry, the issuer with any claimed space and inviter names, and the root lineage, and consumes nothing. |
| Withdraw an invitation and keep its members | SHARE-7, SHARE-12 | `withdraw` stops later redemptions and removes no entry, and an issuer's invitations end when the issuer stops being an owner. |
| Tell "joined" from "ready to show" | SHARE-9, SHARE-18 | A committed `redeem` returns the role and the root's address, and opening the root is a separate step that redeems nothing. |
| Keep the list of a person's spaces | SPACE-24, SHARE-18, SHARE-2 | The list is rows in the home space, written after `create` and after `redeem` with client event identifiers derived from the space or the invitation. |
| Offer a space to a person who shares none | SHARE-14, SHARE-15, SHARE-16, SHARE-17 | The sender grants or invites, then sends an event to a verb of the person's home pattern that admits the `sender` role, and reads only its own outcome. |
| Accept offers with no client connected | SHARE-19, VIEW-63 | A rule of the home pattern lists a new offer on the server. |
| Show a roster in a room | SPACE-21, LANG-129 | The room's pattern reads the list of members as its viewer, and keeps rows of its own for what it adds about each member. |
| Give every guest of one meeting the same room | SHARE-2 | A pattern's verb records the first space registered for a key and returns it, as the product protocols table states. |
| Keep a standing share of a person's connector data | SPACE-10, SHARE-2 | The rows carry a label that names the space, which every `reader` or higher satisfies when it reads, and the record of consent is the product's. |
| Retry any step after a lost response | CALL-10, CALL-18, CALL-20, CALL-23 | Every step is an event with a client event identifier, and its recorded outcome is its receipt. |
| Move an instance to a newer version of its pattern | LIFE-64, LIFE-15, LIFE-71, FOLLOW-25 | An owner sends a `save` with a condition on the revision it read, or an `apply` of a release, and every instance of the lineage in the space moves in that one event. |
| Draw an instance in a page of its own and decide where its links lead | IDENT-22, CLIENT-108, CLIENT-109 | The mount hands the application each address a person asked to open and each title, and the application moves its own page or does not. |
| Read an instance's title with no view | LANG-140, READ-4 | The title is an output that the interface lists with the kind `title`. |
| Give a space a kind | Not served | SPACE-3 gives a space no kind beside its root lineage. |
| Have a root follow a newer version with no save by an owner | FOLLOW-9, FOLLOW-10, FOLLOW-21, FOLLOW-27 | An owner records a follow of the root's lineage once, from any session of theirs or through an agent, and the server installs each later release of its publisher as that owner. |
| Know that a pattern has a newer version, and what it adds | FOLLOW-19, FOLLOW-33, FOLLOW-35, FOLLOW-51 | The `follows` view shows owners the staged release, its changes, and its difference in reach, and the difference of each release installed. |
| Bring a fix to the spaces that nobody opens | FOLLOW-54 | An operator's command wakes each space on its server that follows a publication, and each installs the release under its own follow. |
| Replace a pattern by another and keep what was granted to it | FOLLOW-56 to FOLLOW-58 | The publisher deprecates the pattern with a replacement map, and a following space installs the replacement with the sink bindings, the verbs in delegations, and the owners' statements of the first. No instance moves. |
| Learn a deployment's invitation limits before issuing | Not served | The server description states features and no limits (CONN-3), so an `invite` over a bound is refused when it is sent. |
| Carry a suggested profile and picture in an invitation | Not served | SHARE-3 limits display text to a note and optional space and inviter names. |
| Ask the person whose data is shared again when the audience grows | Not served | SPACE-18 reviews a grant with the owner who makes it, and whether adding a member is a new release is a ruling module 21 lists. |
| Tell a deleted space from a removed access | Not served | SPACE-23 returns the refusal of a missing space for both. |
| Find the deployment that holds a space that moved | Not served | ADDR-19 keeps no forwarding, and a product that moves a space writes the new address where members read it. |

## Native presentation hosts

The [proposed presentation profile](09-client-and-rendering.md#native-presentations-proposal)
lets several surfaces select different outputs of a presentation. The
prototype follows those outputs through a shared remote session.

| Need | Requirements | How |
| --- | --- | --- |
| Draw a target output | READ-14, CLIENT-89 | The prototype follows a labeled export and applies deltas in order. |
| Remove content after revocation | CLIENT-21, CLIENT-22 | A live host drops withdrawn rows and cached controls. |
| Show a cached widget | CLIENT-127 to CLIENT-131, SPACE-11 | The application gives the widget a snapshot only if every label has empty confidentiality and everyone can read its space. |
| Confirm a reviewed action across two pattern plans | LABEL-103, CLIENT-65, CLIENT-70, CLIENT-132 | The operator installs the presentation for its provider. The host confirms the current disclosure, and the server checks both plans and the provider's contract at commit. |
| Install a presentation with a reviewed control as someone other than the operator | Not served | LABEL-103 admits only a presentation the operator installed, and verification of publishers is an open question of module 09. |

## Weaver

Native Weaver moves to [D54](decisions.md) in two stages. The stage
determines where the core runs, which process opens the session and where
the signing key lives.

### Cutover through CFS

For the cutover to the compiled runtime, Weaver embeds the browser engine
client in a web view. CFS serves the client files. The client in the web
view holds a delegated key and opens its own sessions. CFS also acts as
a row client for native controls.

| Need | Served by | How |
| --- | --- | --- |
| Run the engine client in a web view | CONN-19, CONN-20 | CFS fetches a build's manifest, verifies each file, and serves the build, and the client lists the plan formats its core runs. |
| Keep the person's root key out of the web view | IDENT-10, IDENT-22 | The web view's client makes a key and receives a delegation to it, and no private key is passed to a page or a host. |
| Draw an instance in an element of a page CFS serves | CONN-20, SERVER-42 | The page imports the build's main module from CFS's origin and mounts an address in an element of its own document, without changing the page's location or history. It opens sessions with the server directly, from an origin the deployment lists in `host_origins`, and signs the server's authority in `open`. |
| Keep a web view open past the delegation's expiry | IDENT-8, IDENT-20, CONN-14 | CFS has a newer `represents` statement signed for the same key before the current one expires, and the page opens a session under it beside each mount's session and moves the view onto it, which subscribes again from its positions without drawing the view again (CONN-15). A session still on the old statement closes with `authority` at its expiry, as it does after a revocation, and the page reports that end to its host. |

### Native host under D54

Weaver moves the core, signing key, session and replica into the native
application. Each reader has one core. Native controls get their values
from it in process (CLIENT-123). Each web view loads only the render host
and sends gestures to the application (CLIENT-117 to CLIENT-126).

| Need | Served by | How |
| --- | --- | --- |
| Draw an instance in a web view | CLIENT-117 to CLIENT-121, CONN-19 | The core runs in the application's process, each web view loads a render host from the application's own files and is sent change lists, and the client lists the plan formats its core runs. |
| Show several panes and windows of one reader | CLIENT-122, REPLICA-53 | One core serves every web view of the reader, with one session and one copy of each row. |
| Open a pane with no connection | CLIENT-119, REPLICA-13 | The render host's files are the application's, and the first screen is drawn from the replica. |
| Keep every private key out of the web view | IDENT-10, CLIENT-124 | The device's key and its delegation stay in the application's process, which signs every event, and no key, delegation, or token is passed to a page. |
| Show a widget | CLIENT-127 to CLIENT-131 | The application writes a snapshot of public values to storage it shares with the widget, and the widget opens no session. |

### Weaver features across both stages

| Need | Served by | How |
| --- | --- | --- |
| Pair a device | IDENT-10, IDENT-19, IDENT-27 | The device makes a key, the person's client issues a `represents` delegation to it and records it, and the one-time code that carries the device's key identifier is the product's exchange. Where CFS holds the person's root key, the device signs a request with the code and the identifier it expects, and CFS verifies the signature, checks the identifier before it spends the code, issues the delegation and records it. |
| Keep a paired device linked | IDENT-28, IDENT-29 | The device signs a request, before or after its delegation expires, and CFS issues and records a new one to the same key until the device is removed or has not renewed within the link's period. Removing the device revokes its key, so every delegation to it ends. |
| List devices and stop a lost one | IDENT-18, IDENT-19, IDENT-20, IDENT-29 | The person reads `delegations` in the home space and revokes the device's key, so every delegation to it ends and the device's next use is refused. |
| Act as a chosen profile | IDENT-11, IDENT-12 | The client presents the profile's control statement, and a session open as a profile reads nothing of its person's. |
| Apply a read ceiling to a pane | IDENT-17 | The session states a bound on reads, and the server applies it. |
| Decode values in Swift | CONN-2, READ-8 | The Swift decoder reads every vector of the published file, and a client in another language adds a decoder that reads the same vectors. |
| Draw a view's fields natively and follow changes | READ-4, READ-11 to READ-14, CLIENT-123 | During cutover CFS follows a projection of the exported fields. Under D54 the native host follows the projection on the reader's engine session. |
| Send to a verb and get a definite result | CALL-8, CALL-9, CALL-18 | Every admitted event settles once, its outcome is sent after it is durable, and a repeated sending returns the recorded outcome. |
| Open a pane on an instance | ADDR-4, ADDR-21 | A pane's location holds the canonical address as one component, with the variant beside it. |
| Keep addresses in receipts, panels, and tiles | ADDR-4, ADDR-7 | A stored address holds identifiers, so it designates the same row after an upgrade, a rename, and a restore. |
| Join from a link in the application | SHARE-6, SHARE-8, SHARE-9, ADDR-21 | Each link form holds the canonical address as one component and the secret in its fragment, and the application sends `redeem` when the person asks. |
| Show members with the cause of each one's access | SPACE-16, SPACE-20, SHARE-12 | Members are read from `members`, and owners read the cause of each change from `changes` and outstanding invitations from `invitations`. |
| Receive notices of roster and membership changes | READ-14, SPACE-15 | CFS follows the views that hold them and is sent a `refusal` when its access ends. |
| Make a named instance and change its source in place | LIFE-69, ADDR-17, LIFE-12, LIFE-67 | The tool instantiates, binds a name, and saves, and a `save` with `check` says whether stored data fits the new plan and why not. |
| Confirm a reviewed space action in a native control | SPACE-18, SPACE-25, D55, IDENT-15 | The host calls `Client::call_reviewed` with `Surface::Native`, shows the arguments and required disclosures outside pattern web views, and confirms only when the person acts there. |
| Confirm a pattern's reviewed action in a native control | CLIENT-65, CLIENT-73, CLIENT-132 | The application names its UI on activation. The native host attests to what it showed and signs evidence from the confirmed render record. |
| Copy the root key to a new device by a code or a link | Not served | IDENT-10 gives each device a key of its own and keeps the root key out of storage. |
| Open an address or identifier of the runtime this engine replaces | Not served | LIFE-27 carries nothing of that runtime, LIFE-31 resolves none of its identifiers, and ADDR-20 refuses the earlier forms. |

## Web Weaver

Web Weaver is a browser application that loads the shell's engine client
(CONN-1) from a build a deployment lists, and holds a device key in the
browser. It holds no compiler, because a plan is compiled on the server
(CLIENT-87).

| Need | Served by | How |
| --- | --- | --- |
| Start against a deployment | CONN-3, CONN-20 | The server description names the socket, the features, and each build with its manifest. |
| Stay compatible with the server it reaches | CONN-7, CONN-19, CONN-21 | The session lists features and the plan formats its core runs, and a client told to update loads the newest listed build. |
| Reconnect after a restart with no reload | CONN-15, CONN-17 | `closing` states the reason and a time to wait, and the client subscribes again from its positions. |
| Hold an identity in the browser | IDENT-1, IDENT-10 | The browser keeps a device key and its delegation, and asks for the root key only to issue or revoke one. |
| Open a link that grants nothing | SHARE-1, ADDR-15 | An address gives no access, and a principal with no role is returned not found, which differs from a failure to connect. |
| Join as a guest by a link | SHARE-6, SHARE-9, SHARE-11 | The client removes the fragment, shows the preview, and sends `redeem` when the person asks. |
| Add a guest to a room's roster | SPACE-10, SHARE-14, SPACE-21 | The roster is rows of the room's pattern, and the verb that adds to it declares the role it admits. |
| Keep recent spaces and move back | ADDR-21, ADDR-4 | Each entry holds a canonical address with identifiers, beside the application's own state. |
| Follow a name to an instance | ADDR-17, ADDR-7 | A name resolves when it is used, and what the client keeps is the identifier. |
| Install its own small patterns in the home space once | LIFE-54, LIFE-64, LIFE-66 | A `save` with the condition that the space holds no plan of the lineage installs once, and a `save` sent again returns the recorded result. |
| Read a root's style without drawing the root | READ-10, READ-11 | A read of the root's exported output returns the selected fields and holds no subscription. |
| Show a panel from a space on another deployment | ADDR-3, ADDR-5 | The client opens a session with the deployment the panel's address names. |
| Scope an error to one view | CALL-14, READ-14 | A refusal names its event or its subscription, so one panel's failure is not the root's. |
| Receive a request to show an address, a request to open an outside location, or a title from a pattern | CLIENT-108, CLIENT-109, CLIENT-111 | A mount hands each to the application and changes nothing of the application's page. |
| Preview or read with no identity | Not served | SHARE-8 needs an authenticated session, and a preview with no principal is an open question of module 23. |

## Services outside a space

Services that are not about spaces stay outside the engine and are reached
as connectors (decision D15 of [the README](README.md#decisions)). A
pattern reaches one through a [sink](10-effects-and-agents.md#sinks) and
the outbox. The rows below also cover what an operator does to a
deployment.

| Need | Served by | How |
| --- | --- | --- |
| Call a language model, a web tool, or another outside service | EFFECT-1, EFFECT-8, EFFECT-11 | A plan declares the sink, a handler enqueues the request with its commit, and the dispatcher sends it after the commit is durable. |
| Issue a repeatable request from a derived value | EFFECT-19, EFFECT-21, EFFECT-29 | The request leaves while its value has a consumer, to a sink declared repeatable, within a budget. |
| Show a response as it arrives | EFFECT-31, EFFECT-33 | Parts reach sessions that hold a hole bound to the response and are cleared for its label. |
| Keep credentials out of patterns | EFFECT-3 | The core holds no credential, and the server host adds it after the commit that enqueued the request is durable. |
| Read the bytes of a large result or of a file | EFFECT-50, EFFECT-51, EFFECT-59, CONN-13 | The row holds a blob reference, and a client fetches the bytes by naming where it was sent the reference, with its session's token in a header. |
| Check that a deployment is alive | CONN-4 | A separate location returns the same body for every caller. |
| Learn and verify a deployment's identity | CONN-3, CONN-9 | The description states the key's identifier and is signed by it, and `welcome` carries a signature by the same key. |
| Read counts and timings as an operator | SERVER-39, SERVER-40, SERVER-41 | Phases and counts are available to an authenticated operator and hold no field value of any row. |
| Configure, stop, and restart a server | SERVER-42, SERVER-45, CONN-17 | Configuration is one file with overrides from the environment, a shutdown loses no acknowledged event, and sessions receive `closing` with `restart`. |
| Back up and restore one space | SERVER-43, SERVER-46, SERVER-48, SERVER-49 | A space is one file, a restore raises its generation, and the restore journal brings back what the file must not forget. |
| Upload a file or an image into a space | EFFECT-57, EFFECT-58, CLIENT-92 | The host uploads the bytes with the session's token and is given a receipt, and an event carries the receipt to a verb that stores the reference in a row. |
| Accept a webhook or an ingest channel's append from a caller with a bearer secret | Not served | Every event comes from an authenticated session (SERVER-13), and the endpoint that would turn a secret into a call by a service's principal holding the `sender` role (SHARE-14) is not specified. |
| Connect an account by OAuth and keep its token | Not served | EFFECT-3 leaves credentials with the server host, and no module says how a person connects an account or where the host keeps the token. |
| Call a model or a web tool outside any pattern | Not served | A request leaves only from a committed outbox row (EFFECT-8). |
| Send telemetry from a client | Not served | No message carries it, and `open` carries only the client's name and build for diagnosis (CONN-8). |
| Read a deployment's build revision to verify a rollout | CONN-3, CONN-5 | The server description states the server's build for diagnosis, and no client compares it. |
| Route by a space identifier a proxy can read, and move a space between servers | Not served | A session names no space and routing is not visible to a client (CONN-12), and which server holds a space is an open question of module 11. |

## What is not served

Every row marked `Not served` above, once. A row that cites a requirement
is a need the specification rules out. A row that names an open question
is undecided.

| Need | Surface | Why, or where it is open |
| --- | --- | --- |
| Write a field or a label by its address | The command line, the file-system mount | LIFE-73. A developer who wants such a write exports a verb or works on a branch, and a mode that admits it is an open question of module 13. |
| Name a space by a word that derives a key | The command line | ADDR-20. A space is written as its identifier, and names bind entities inside a space (ADDR-17). |
| List the spaces of a server or of a principal | The command line | SPACE-24. A person's list is rows in the home space. |
| Read other principals' events, the batch log, or the store's tables online | The command line | READ-18. An owner reads positions from `history` and rows on a branch, and the rest is read offline. |
| Preview or read with no identity | The shell, Web Weaver | Open in module 23, "Preview before signing in". |
| Fetch a space's file from a running server | The inspector | LIFE-74. |
| Filter the inspector's output for a reader who is not the operator | The inspector | READ-18 gives the file to whoever the operator lets hold it. No requirement covers a filter. |
| Change a store offline | The inspector | LIFE-50, LIFE-49, SPACE-14. |
| Open an address or identifier of the runtime this engine replaces | Weaver, and any surface that stores one | LIFE-27, LIFE-31, ADDR-20. A product keeps no earlier address, because nothing of that runtime is carried. |
| Give a space a kind | CFS and Loom | SPACE-3. The root lineage says which product draws a space. |
| Find a space that moved through its earlier address | CFS and Loom | ADDR-19. A forwarding record is an open question of module 18. |
| Cancel an event that was sent | The agent harness | CALL-26. Work over many events is stopped by a verb its pattern exports. |
| Tell a deleted space from one the principal may not open | The shell, CFS and Loom | SPACE-23, ADDR-15. A ruling module 21 lists. |
| Install a presentation with a reviewed control as someone other than the operator | Native presentation hosts | LABEL-103. Verification of publishers is open in [Native presentations](09-client-and-rendering.md#native-presentations-proposal). |
| Print a rendered view from a row client | The command line | READ-12. |
| Keep and publish versions of a pattern outside a space | The command line | FOLLOW-1 publishes from a space. A place outside one is open in module 13, "Finding a pattern". |
| Read the cause of a fault as the pattern's owner | The command line | SERVER-37. The cause is in the operator's log and in the file the inspector reads. |
| Show the engine's counts, timings, and traces in the page | The shell | SERVER-40, LABEL-34. |
| Learn a deployment's invitation limits before issuing | CFS and Loom | CONN-3 lists no limits. The limits are configuration with no default (module 23). |
| Carry a suggested profile and picture in an invitation | CFS and Loom | SHARE-3. |
| Ask the person whose data is shared again when the audience grows | CFS and Loom | SPACE-18, and the ruling "Adding a member as a release" in module 21. |
| Copy a person's root key to each device | Weaver | IDENT-10. Replacing a lost root key is an open question of module 22. |
| Accept a webhook or an ingest channel's append | Services outside a space | No requirement defines an endpoint for a caller with a bearer secret. Which endpoints the server serves at its first release is an open question of module 11. |
| Connect an account by OAuth and keep its token | Services outside a space | EFFECT-3 places credentials with the server host. Binding a sink is an open question of module 10. |
| Call a model or a web tool outside any pattern | Services outside a space | EFFECT-8. |
| Send telemetry from a client | Services outside a space | No message carries it. |
| Route by a space identifier a proxy reads, and move a space | Services outside a space | CONN-12, and open in module 11 as "Which server holds a space". |

## Interfaces to other modules

This matrix reads these modules and adds nothing to them.

- [Client and rendering](09-client-and-rendering.md) defines the messages
  of a session, the first screen, trusted actions, guest frames, a native
  host with web views, and a widget's snapshot.
- [Effects and agents](10-effects-and-agents.md) defines sinks, the outbox,
  tools, and the agent harness's session.
- [Server host](11-server-host.md) defines authentication, faults,
  observability, configuration, and backup.
- [Across spaces and servers](12-across-spaces-and-servers.md) defines a
  write into another space and a binding's contract.
- [Lifecycle and migration](13-lifecycle-and-migration.md) defines the
  tools, saving a pattern, and the administration of a space.
- [Connection and compatibility](17-connection-and-compatibility.md)
  defines the kinds of client, the server description, and a session's
  life.
- [Addresses](18-addresses.md) defines the one written form every surface
  reads and prints.
- [Interface and reads](19-interface-and-reads.md) defines `describe`, a
  read, and what each reveals.
- [Invocation and outcomes](20-invocation-and-outcomes.md) defines an
  event's outcome and how it is found again.
- [Spaces and membership](21-spaces-and-membership.md) defines creation,
  roles, and the space instance.
- [Identity and delegation](22-identity-and-delegation.md) defines
  devices, profiles, agents, and what a delegation conveys.
- [Sharing and invitations](23-sharing-and-invitations.md) defines
  invitations, the `sender` role, and the product protocols.
