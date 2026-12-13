# Decision register

A register for [the compiled row runtime](README.md), covering the modules
that specify the engine as something other programs connect to: modules 17
to 24 and the administration section of module 13. It separates four
things that are easy to run together: what the owner has ruled and these
modules rely on, what these modules propose, what is left for the owner to
decide, and what the Contextual Flow Control specification has to rule.

The register states no requirement. Each row points to the requirement or
the open question that holds the text. The table of decisions in
[the README](README.md#decisions) holds every decision by number, and
[Rulings needed](08-labels-and-policy.md#rulings-needed) is the one list
of rulings on labels and policy. Where this register and either of them
differ, they are right and this is to be corrected.

## Rulings relied on

These were ruled before these modules were written. Nothing here reopens
one.

| Ruling | Where it is stated | What these modules take from it |
| --- | --- | --- |
| The system mints every identity | D5, DATA-17 | An address holds an identifier the engine minted. No address holds a key an author built |
| A reference designates and carries no rights | D6, DATA-10, DATA-60 | An address grants nothing, and a string becomes a reference only at a declared reference position |
| The server host is its own process, and services that are not about spaces are reached as connectors | D15 | Nothing about blobs, webhooks, or model services is added to the engine |
| The deployment moves once, and nothing in the design exists for the move | D19, LIFE-31 | No earlier address, session, invitation, or delegation format is accepted by the engine |
| All instances of a pattern in a space run one version | D20, LIFE-15 | A save's condition is per lineage and per space |
| The acting principal is the session's, and no field selects it | LABEL-24, SERVER-14 | A delegation changes how a session's principal is established, never a field of a message |
| Evidence of a gesture is not built by the server | LABEL-25, SERVER-19 | Reviewed actions on membership and invitations need evidence a client supplied |
| Grants, revocations, and the access-control list are a monotone plane | LABEL-51, SERVER-48 | The member relation, invitations, redemptions, and revocations of delegations are kept through recovery and restore |
| An unreadable row gets the refusal a missing one gets | DATA-61, LABEL-33 | Resolution, description, redemption, and a deleted space use one result |
| Only the space's owner saves or upgrades a pattern | LIFE-59 | "The owner" is defined in SPACE-12, and the ruling then covers every owner |
| Who may read a plan's source | LABEL-96 | Who may describe an interface follows it |
| A row with no ruling is built as proposed, marked, and behind a setting where it relaxes a rule | Module 08, rule 7 of the plan | Every rule of modules 21 to 23 on principals and members is built this way |

## Proposed decisions

Each is this specification's choice and is open to review. The
alternative is what was considered and not taken.

| | Decision | Alternative not taken | Why | Specified in |
| --- | --- | --- | --- | --- |
| D22 | Compatibility by named features and by a plan's format and profile, with no version number compared | One protocol version number, with a minimum the server accepts | A number orders changes that are not ordered: a client can lack one feature and have a later one. A feature that the server requires is also how a client is retired | CONN-5 to CONN-7, CONN-19 |
| D23 | One protocol for every client, and a client with no core is sent rows and no plans | A second interface for tools, over HTTP, with its own reads and writes | A second path has its own checks and its own bugs, and a tool's write would differ from a browser's | CONN-1, CALL-1, LIFE-49, LIFE-73 |
| D24 | One written form of address, with a server in it, one reader per language, and no rights | Keep the reference grammar of the runtime being replaced, and find the server outside the address | That grammar names cells, scopes, and pins that this engine does not have, and LIFE-31 already ends its addresses | ADDR-1 to ADDR-21 |
| D25 | Discovery through exports and a fixed space instance, and no composed queries | A general read interface over relations | A relation is not an interface. Labels are declared on what a pattern exports, and a general read would have to invent them | READ-1 to READ-3, READ-13 |
| D26 | A space created by a signed genesis, members in a relation, equal owners, administration by verbs | Spaces and their one owner in the operator's configuration | Products create spaces for people at run time, and a second administrator and a lost key both need more than one owner | SPACE-1 to SPACE-24 |
| D27 | A device acts as its person, an agent acts as itself with its issuer's access, and a profile acts as itself | Every delegated session acts as the issuer. Or every delegated session acts as the delegate | A device is the person's own instrument and must not appear in labels. An agent's writes are not the person's, and a policy has to be able to tell | IDENT-9 to IDENT-17, and the table in "Which principal acts" |
| D28 | Sharing is built from a role, a grant, a delegation, an invitation, and the `sender` role, and products hold the rest | Offers, inboxes, and room allocation as services of the server | Each of those is state with an owner and a label, which is what a space is for. The engine then names no product | SHARE-1 to SHARE-19 |
| D29 | A save's condition on the lineage's revision, separate from the claim about the plan's hash | One check, on the hash of the plan the space runs | Two editors who change only comments produce equal plans, so a hash does not see the second one overwrite the first | LIFE-63 to LIFE-66 |
| D30 | Principals keep their identifiers, and a profile keeps its identifier through the control statement already issued for it | New identifiers for profiles, mapped by the transition tool | A profile's key was discarded, so no new statement can be signed for it. The existing statement says exactly what a control statement says | IDENT-11, T-IDENT-11 |

## Open owner questions

Each is in a module's "Open questions". None is settled by a requirement,
and an implementer does not settle one silently.

| | Question | Module |
| --- | --- | --- |
| Q1 | In a social space, is the acting principal the profile or the person? D27 proposes the profile, which changes what the runtime being replaced records | 22 |
| Q2 | Does a profile keep its identifier (D30), or does the transition give it a new one? | 22 |
| Q3 | May an agent hold standing access under a delegation, or only access for the length of one request? | 22, 10 |
| Q4 | How is a root key replaced when it is lost or exposed, and what does every member relation then accept? | 22 |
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
| Q18 | The numbers with no default: the retry window, the lifetimes of a session, a build, the description, a delegation, and an invitation, the uses of an invitation, and the spaces a principal may create | 17, 20, 21, 22, 23 |
| Q19 | The exit status the command line gives for each class of outcome | 20 |
| Q20 | May a pattern declare a release of the one fact that an action was taken, for a handler that branches on confidential data? | 20 |
| Q21 | May a pattern ask its host to move to another instance, set a title, or open a location outside, and through what? No module covers it | 24, 09 |
| Q22 | May a host's own native control produce evidence of a gesture, as the shell's surface and a terminal's prompt do? | 21, 24 |

## Rulings the CFC specification has to make

[Rulings needed](08-labels-and-policy.md#rulings-needed) holds each row
with its reason. This table groups them, and says which are behind a
setting because they relax a rule that is already ruled. Every row is
built as proposed and marked.

| Topic | Rows | Requirements | Setting |
| --- | --- | --- | --- |
| Outcomes | The parts of an outcome under separate labels. What the sender of an undisclosed outcome learns. An outcome delivered after access changed | CALL-15, CALL-16, CALL-21 | None |
| Metadata | Who may read an interface. Listings as row-set reads. A name readable by every reader. One result for everything not found | READ-6, READ-15, READ-16, ADDR-15, ADDR-17, SPACE-23 | None |
| Members | A principal's role where `everyone` has an entry. Several owners, the last owner, no owner by configuration. Adding a member as a release. Removing a member. Who reads the member list. The members of a home space. Evidence for a verb with no template | SPACE-11 to SPACE-18, SPACE-25 | None |
| Sending without reading | A role that admits a write without a read, and the label of what it writes | SPACE-10, SHARE-14 to SHARE-16 | `sender_role` |
| Delegation | The acting principal of a device's session. A profile that acts as itself. The acting principal, integrity, and access of an agent's session. A bound a session states for itself. When a revoked delegation stops | IDENT-9 to IDENT-21 | None |
| Invitations | An invitation addressed to a principal. What a preview shows | SHARE-3, SHARE-9, SHARE-11 | None |
| Invitations by a secret | An invitation redeemed by a secret | SHARE-4 | `invitation_by_secret` |
| Administration | An owner reads the bundle of a lineage with no instance. An owner reads the times of a space's positions | LIFE-68, LIFE-72 | None |

The specification has no model of identity or of one principal acting
for another, so the rows on delegation are not gaps in an existing rule.
They ask for a rule where there is none, and D27 is the proposal.

## What is deliberately not provided

[Surfaces](24-surfaces.md#what-is-not-served) lists each need that no
requirement serves, with the reason. The ones that follow from a decision
above:

| Not provided | Follows from |
| --- | --- |
| A write to a field by its address | D23, LIFE-73 |
| A listing of a server's spaces or a principal's spaces | D25, SPACE-24 |
| A space named by a word from which a key is derived | D24, ADDR-20 |
| An address, a session, or a link of the runtime being replaced | D19, LIFE-31, ADDR-20 |
| A message that cancels an event | CALL-26 |
| A copy of a space's file served by the server | LIFE-74 |
| A role for a service or an operator by configuration | D26, SPACE-14 |
| A copy of a person's root key on each device | D27, IDENT-10 |
