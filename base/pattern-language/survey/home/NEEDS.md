# Home

[Original Home](../../../../patterns/system/home/home.tsx) and the
[host's ACL bootstrap](../../../../docs/features/home-space-internals.md#acl-initialization).
The survey source projects managed-space labels, whether the list is empty, and
the default app URL from Home's existing private scope. It uses array defaults,
space scope and collection mapping. It neither provisions a Home nor exports a
mutation.

## Authority and state

- The host provisions the person's Home and private ACL outside the pattern.
  Installing the plan confers no access to another person's private self,
  profile state, agent activity, shared-space catalog or offers.
- Favorites deduplicate by piece while keeping existing user tags on repeat.
  Legacy removal can match an original piece link. A managed space is either a
  legacy name-only entry or a host-created space. Adoption replaces the legacy
  entry, and removing a list entry does not delete its space.
- Profile creation, selection, recency, retirement and restoration use trusted
  writer declarations and pinned links. Current/default protections include
  denying retirement of the profile the picker currently resolves. Profile and
  shared-space outputs preserve unreadable, retired and foreign distinctions.
- Shared-space registration records the caller-vetted offer, receipt and acting
  profile. Membership, retitle, application-owned removal and deletion have
  different gates. Removal checks revision and absence of a receipt. Deletion
  requires memory-server confirmation.
- An advertised private inbox needs host vetting of identity and grants. Home
  adopts or creates according to the current deciding profile, keeps prior
  inboxes, and surfaces a refusal while the deciding profile still names it. The
  refusal clears on a later eligible ensure or when the owner
  [replaces the refused inbox](../../../../docs/features/private-inbox.md#replacing-a-refused-inbox)
  through the trusted surface. Repointing leaves unrelated inboxes alone.

Home state is in its private space. The current primary tab uses a named
Home-scoped writable. The nested shared-space collection also uses session
controls. This slice does not migrate either scope.

## Needs and gaps

- LANG-62 to LANG-64 and DATA-43 to DATA-45 describe a heterogeneous collection
  and a minimum fallback. The runtime still needs to expose an addressable but
  unread piece or space under that interface. A Favorite currently links a
  writable piece. A managed-space row can keep a typed legacy name, a
  host-issued DID, and no right to open it. Caller-supplied IDs and textual keys
  cannot preserve the authority distinction.
- First-time creation, profile resolution, grants, verified inbox adoption,
  deletion evidence, and offer acknowledgment require defined host capability
  and result types. LANG-33 and LANG-41 do not establish those facts. The
  proposed source has no fabricated trusted input or event field.
- Binding compatibility needs a typed representation of old/current linked
  Profile slots, optional fields and protected writable subfields. DATA-34's
  validation cannot make reshaped values semantically equivalent by itself. The
  prototype preserves no routing and offers none of the profile, favorite, inbox
  or shared-space mutations.
