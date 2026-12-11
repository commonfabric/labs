# Home original test audit

Compiled Home keeps a local profile list, profile selection, room directory and
favorites scoped to the signed-in actor. Production profiles and shared-space
grants use separate host provisioning and identity resolution.

| Original suite                                                                   | Checked overlap                                                                                                                                                                                                                                                                                                                | Outstanding original contract                                                                                                                                                                                                                              |
| -------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [Home unit tests](../patterns/system/home/home.test.tsx)                         | Fresh actor starts without a profile. Browser and HTTP verify name/bio edits, role-scoped visibility, personal room navigation and selection retention. A personal room can be renamed while selected. Two rooms with the same label keep separate identities. An outsider cannot rename, select or favorite the owner's room. | Profile creation and managed lists, private inbox notices with trusted actions, runner and queue registration, piece discovery and tags, shared-space removal, and legacy entry adoption.                                                                  |
| [Refusal notice](../patterns/system/home/home-refusal-notice.test.tsx)           | None.                                                                                                                                                                                                                                                                                                                          | Refusal carries the correct code without reading, widening, or revealing the stranger's labeled inbox.                                                                                                                                                     |
| [Catalog unit tests](../patterns/system/home/home-shared-space-catalog.test.tsx) | None.                                                                                                                                                                                                                                                                                                                          | Register, archive, replay, restore and retitle shared entries with a stable route, including intentionally unsupported registration. Local personal rooms are a different entity.                                                                          |
| [Interface schema](../patterns/integration/home-interface-schemas.test.ts)       | None.                                                                                                                                                                                                                                                                                                                          | Host interface retains required observation fields and authored literal choices. Local output is a projected row snapshot.                                                                                                                                 |
| [Interface upgrade](../patterns/integration/home-interface-upgrade.test.ts)      | The SQLite role/cookie fixture covers restart for local values only.                                                                                                                                                                                                                                                           | Pre-interface Home source and closure identities, live system-origin update, constructor argument retention and old state through the production manager. Native plan predecessor selection does not import that data.                                     |
| [Private inbox](../patterns/integration/home-private-inbox.test.ts)              | None.                                                                                                                                                                                                                                                                                                                          | A Home opened without visiting the header independently creates a principal-owned inbox and points its profile at it.                                                                                                                                      |
| [Profile reload](../patterns/integration/home-profile-reload-durability.test.ts) | HTTP restarts and Chromium reloads retain a local name/bio.                                                                                                                                                                                                                                                                    | Creation and persistence of the most recent of several rapid independent profile rows.                                                                                                                                                                     |
| [Profile browser](../patterns/integration/home-profile.test.ts)                  | Chromium creates a second local profile with Enter, selects and edits that row, and returns to the original profile after reload.                                                                                                                                                                                              | Creating typed profile spaces through trusted UI, production profile editing and verified default identity selection across workloads.                                                                                                                     |
| [Rehydration](../patterns/integration/home-rehydration-churn.test.ts)            | HTTP reopens existing values and receives later writes.                                                                                                                                                                                                                                                                        | No re-commit of durable setup facts in the legacy storage journal, and independent profile creation immediately after rehydration.                                                                                                                         |
| [Catalog integration](../patterns/integration/home-shared-space-catalog.test.ts) | None.                                                                                                                                                                                                                                                                                                                          | Shared catalog write/read bindings and label limits, malformed inputs and stored values, stale and competing revisions, idempotent choices, hold/commit ordering, synchronized empty vs denied state, route keep and constructor/source upgrade retention. |

Evidence for the local overlap is the
[HTTP acceptance](../runtime/core/server/tests/http_acceptance.py) and
[browser smoke](../runtime/row-client/test/smoke.cjs), which use disposable
databases. The
[legacy SQLite fixture](../runtime/core/server/tests/legacy_store.py) checks
prior compiled-row store format and is separate from the original Home interface
migration.

## Personal room label changes

The original Home test renames one of two same-label entries and verifies that
the second entry stays intact. The compiled browser renames an existing personal
room while it is selected, follows the same room link, and sees the original
private message under the new heading. Independent actors cannot see the label
or use that link to open the room. The HTTP fixture denies renaming General or
an outsider's room and checks profile, selection, same-label sibling, messages,
and receipt replay through restart. It seeds the retained v2 plan, injects an
SQLite cutover failure, then applies v3 without rewriting saved rows.

Personal rooms are actor-owned local chat instances. Managed space provisioning
still requires a host to allocate or adopt real space DIDs, establish grants,
and maintain the production catalog and profile links. The local rename has no
authority to change those resources.

## Spaces and Profile screens

The original [Home](../patterns/system/home/home.tsx) opens on Spaces and gives
Favorites and Profile separate tabs. The compiled Home exposes those tabs with
workspace-local links. A fresh Profile route shows one first-profile form. After
creating the local profile, the screen shows a separate add form below the
selectable profiles. The active Profile URL and durable selection survive
reload. Switching panels preserves the current editor draft in that tab.
Existing room and profile rows keep their executable format. An installed v4
display can be upgraded to this presentation without rewriting stored rows.

The original Spaces screen opens pieces and real space DIDs. The compiled Spaces
screen presents General and actor-owned chat instances. Self, agents, social
spaces, and production profile provisioning still depend on the original host.

## Shared rooms in Spaces

Home lists General, personal rooms and shared FabriChat rooms admitted for the
signed-in local actor. A shared entry uses its stable address and remains
separate from an equally named personal room. The owner grants an existing
member address in FabriChat. The new entry appears in that member's Home, where
they can select it or open the shared conversation. Receiving a grant does not
make the room the current selection. The shared conversation's membership
controls let the member **Leave room** or the owner **Remove member**.

Home reads room titles through the same current-generation grant that guards
opening and posting in FabriChat. Select supplies the already-authorized target
to the existing Home verb within its transaction. Revocation and leaving remove
the Home entry, clear its selection and favorite for that member, and close a
revoked conversation stream. Personal and General favorites and unrelated
selections retain their normal behavior. After restoring a backup, invalidated
grants and their preferences stay hidden. Granting access in the new restore
generation discards those stale preferences so the member can select or favorite
anew.

The executable Home V5 stays at the same digest. The stopped
`commonfabric-row-server --upgrade-workload DATABASE home` command advances a
previously cut-over V5 store to lock revision 9 without rewriting existing Home
rows or receipts. Earlier executable versions retain their normal cutovers. The
[acceptance check](../runtime/core/server/tests/home_shared_directory.py) covers
the old artifact, grant and revoke in two browser contexts, a canonical room
address, exact replay, restart, and restore.

The original Home keeps DID-keyed catalog entries and manages their labels and
membership through production host interfaces. The local directory covers
addressed FabriChat rooms. Production space registration, invites, catalog
archives and resolved profile grants remain open.

## Favoriting a room

Mark General, a personal room, or an admitted shared room as a favorite from
Spaces. The **Favorites** tab stays selected on reload and offers the original
room link and an Unfavorite button. Each favorite is keyed by the room's stable
ID and the signed-in actor. Repeated or concurrent adds create one membership,
and repeated removes are harmless. Renaming a personal room updates its favorite
by identity, so two rooms with the same title stay distinct.

Favoriting a shared room uses the same current grant as opening the
conversation. Home saves the actor's favorite reference and resolves the title
from the authorized directory. Revoking a grant or leaving removes only the
matching member's shared favorite. Restoring a backup invalidates the member
grant and hides its old favorite. A new grant discards the stale favorite and
requires an explicit new add. Replaying an older add still returns its receipt.
The room owner retains access under the existing restore rules.

The stopped V4-to-V5 cutover adds an empty issuer-owned relation. The V5 display
lock upgrade adds shared Favorites with the same executable digest, storage
schema and verb identities. The
[personal favorites check](../runtime/core/server/tests/home_favorites.py)
covers a concurrent add and an independent actor denied access. The
[shared directory check](../runtime/core/server/tests/home_shared_directory.py)
covers a populated upgrade, unchanged receipts, scoped favorites, opening from
Favorites in Chromium, live revocation, restart, restore and re-grant.

The original favorites bind arbitrary piece cells and retain discovery tags,
user tags, and optional source space names. The local list covers room targets.
Arbitrary pieces, tags, source-space metadata, and adoption of pre-keyed entries
remain open.

## Selecting a second local profile

The original profile picker appends a separately provisioned profile and can
edit a non-default profile. The compiled browser appends a private profile row,
selects and edits it, verifies the selection after reload, then returns to the
first profile and recovers its original values. The HTTP rehearsal upgrades the
same populated v3 database to v4 without copying or replacing its original
profile. It verifies stable named profile IDs, exact create replay, persisted
selection and denied edit and selection for an independent actor.

The authenticated session actor owns all local rows. Selected profile changes
Home's editor. Chat authorship, membership, room grants, and mutation authority
continue to derive from the signed-in actor. Production trusted profile
creation, resolved-profile grants, retirement, restoration, and profile-space
allocation remain outside this local lifecycle.
