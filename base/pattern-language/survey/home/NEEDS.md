# Home

The
[Home source surveyed for the port](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/patterns/system/home/home.tsx)
composes favorites, managed spaces, the shared catalog, profiles, an agent
queue, chat and a private inbox. The
[host's setup](../../../../docs/history/features/home-space-internals.md#acl-initialization)
establishes the private space and its initial ACL.

## Constructs used

| Kind                  | Source use                                                                                                                                                                                                                                                                       |
| --------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Rows and references   | Favorite rows with item references and tag arrays, a managed directory with separate legacy and linked entries, and shared directory rows with explicit offer and membership state. A shelf selects the opened space's items from the directory collection.                      |
| Types and policy      | Principal, literal tabs and membership states, optional link and field references, defaulted shared collections, session navigation and structured owner confidentiality.                                                                                                        |
| Context and handlers  | Gate the UI and default app URL to the owner. Check the issuer on every edit. Deduplicate favorites by item reference, preserve existing tags on repeat, find members by reference and mutate or remove their list occurrence. Adopt a legacy entry using a known directory row. |
| Derived reads         | Counts, a bounded recent-favorite window and joined-space names, selection against current managed or joined membership, and a selected item window. Read the optional summary setting through a supplied writable field.                                                        |
| Views and composition | First-screen overview and tab-specific lists, a named summary sub-pattern, and an item shelf bound only after selection. Buttons carry typed row references.                                                                                                                     |

## Authority and behavior

- The private Home is provisioned for one owner. Installing a Home or holding a
  reference to its pattern grants no access to another person's profile,
  catalog, offers, global state, inbox or agent work. The source also gates
  rendering and handler entry to the owner. Cross-space fields keep the
  publisher's policies at dereference.
- Favorites deduplicate by piece and preserve user tags on repeat. Removing a
  managed row only edits the Home list. A linked source can replace a legacy
  label and a user can rename or remove the resulting membership. An offered or
  retired shared space conveys no permission to open it under that catalog
  entry. Opening a joined entry still needs permission to read the provider's
  exports.
- The original protects profile creation, selection, recency, retirement and
  restoration with trusted writers and pinned links. A resolved current profile
  cannot be retired through the picker. An offered shared space has separate
  conditions for adoption, membership, retitle, application-owned removal and
  deletion. Removal checks the revision and the absence of a receipt. Space
  deletion requires independent confirmation from the memory server.
- The original inbox checks the deciding profile and the space's ownership and
  grants, retains older inboxes, and surfaces refusals until a later eligible
  ensure or an owner replacement. Repointing must leave unrelated inboxes alone.
  These actions require trusted bindings that the fixture does not expose.

## Decided without the specification

- First-screen summaries show five recent favorites and five joined space
  titles. The opened shelf shows up to twenty items. Keep tab and selected space
  in session scope. The original tab and directory have different scope
  bindings.
- This survey uses a directory reference for a previously established managed
  space and requires an eligible shared or managed entry before opening it. It
  keeps a name-only legacy variant. Space creation and ownership bootstrap
  remain prerequisites, independent of adding the row to Home's list.

## Specification problems found

- DATA-33 through DATA-35 describe bindings and refusal. No authoring type
  establishes first-time Home, its initial owner or the source's first usable
  grant. LANG-33 supplies the actor, with no capability for resolved display
  profile, server-vetted offers, deletion receipts, or inbox adoption and
  repair. The fixture models the owner-facing state of an existing Home without
  fabricating those trust facts.
- LANG-62 through LANG-64 and DATA-43 through DATA-45 describe an interface
  minimum. The package lacks an opaque item or space reference that can be
  passed and compared without demanding the target, pattern references for
  late-installed items, and unavailable guards. A membership, linked title, item
  list or current profile may be refused, pending, retired or foreign. A catalog
  business status cannot stand in for the result of a read.
- DATA-34 validates shape. It does not say how to migrate the linked legacy
  Profile and default slots while preserving owner protections, exact profile
  links, nested writer claims and verified inbox notices. Binding the shelf to a
  typed collection exercises the shared-reference contract. Legacy routes, the
  profile picker, agent queue, chat manager and inbox workspace remain outside
  the first-screen projection.
