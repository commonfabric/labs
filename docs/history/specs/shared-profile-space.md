---
status: historical
created: 2026-05-31
archived: 2026-12-14
reason: "Superseded by the compiled row runtime at cutover."
superseded-by: docs/specs/compiled-row-runtime/22-identity-and-delegation.md
---

# Shared Profile Space

## Status

Implemented. This document describes a profile's space, the contract of the
profile pattern, and who may write what. Two other documents describe how
profiles are listed and found:

- [`HOME_SPACE.md`](../../common/conventions/HOME_SPACE.md#profile): the profile
  lists a user's home holds, the rule that decides whether a listed profile is
  the user's own, retiring and restoring a profile, and how a field's owner is
  decided.
- [`wish.md`](../../common/conventions/wish.md#well-known-profile-targets): how
  `wish()` finds a profile, and the interface it offers in its `[UI]`.

## Summary

Multi-user patterns do not ask each user for their name and picture. A user has
one or more profiles, each in a space of its own, and the user's home lists
them. A pattern finds the current user's profile, and the pieces pinned to it,
through `wish()`, without knowing the profile's space.

The root of a new profile's space is a piece of the profile pattern,
`system/profile-home/profile-home.tsx`. It holds the owner's name, picture, bio,
external links, verified identities, inbox pointer, and a list of profile
elements, which are cards and links to pieces. Only the owner is meant to change
these. [Authorization](#authorization) describes what enforces that.

A shared pattern that renders the viewer's own profile should use a user-scoped
result schema for that output, so that each viewer sees their own profile.

## Goals

- Give each user durable profiles that every pattern they use can read.
- Keep profile data separate from home settings and from the data of any shared
  space.
- Make a profile discoverable from any space the user visits.
- Let the owner add profile elements without exposing the element list to direct
  writes.

## Non-Goals

- Replacing the home space. The home remains the user's root for settings,
  favorites, spaces, and the list of profiles.
- Making `wish()` scopes part of the cell storage scope lattice. A wish scope is
  a search domain, and is separate from the `space`, `user`, and `session`
  scopes of a cell instance.

## Current Repo Facts

- `Runtime.getHomeSpaceCell()` returns the space cell of a home space, the cell
  at `(space = principal, cause = principal)`. On a client, the principal is the
  runtime's `userIdentityDID`. On a serving runtime, the principal comes from
  the run (`homeSpacePrincipalFor()`), and the call throws when the run has
  none.
- A space's root is linked at `spaceCell.defaultPattern`. When a space has no
  root, `PiecesController.ensureDefaultPattern()` creates one from
  `system/home/home.tsx` if the space is the user's home space. For any other
  existing space, it creates one from the `defaultAppUrl` the user's home holds,
  or from `system/default-app/default-app.tsx` when that gives no usable source.
- The server's own ensure, `ensureSpaceRootPattern()`, does not read
  `defaultAppUrl`. Where a space's genesis commit reserves a root, it creates
  that root from the source the reservation names, and creates nothing when the
  reservation names no source, which leaves the root to the space's creator.
  Without a reservation, it creates the root from `system/home/home.tsx` in a
  home space, and from `system/default-app/default-app.tsx` in any other.
- Neither ensure has a case for profile spaces. A new profile is its space's
  root because the call that creates it passes `root: true`
  ([Profile Space Identity](#profile-space-identity)).
- The system home pattern holds durable cells on `homeSpaceCell.defaultPattern`.
  Among them are `favorites`, `journal`, `spaces`, and `defaultAppUrl`. It has
  no `learned` cell, so the wish targets `#learned` and `#learnedSummary`, which
  resolve to `learned` and `learned.summary` there, name cells that this pattern
  does not have.
- The system home pattern holds a list of links to profiles in `profiles`, with
  the chosen default in `defaultProfile` (under the key `profile`), the recency
  order in `mru`, and the profiles the user retired in `retiredProfiles`. A
  default held as a link at the root of its cell is in `legacyDefaultProfile`.
  There is no `profile` or `profileName` field. The Profile section of
  [`HOME_SPACE.md`](../../common/conventions/HOME_SPACE.md#profile) describes these
  fields.
- `PatternFactory.inSpace(space?, options?)` routes a pattern's result into
  another space. A DID string or a cell resolves synchronously. A name, or no
  argument, resolves through an allocation record in the calling space. A name
  the run cannot resolve stays pending on the run's frame. After the run, the
  runner resolves the pending names and throws `RetryImmediately`, so that the
  scheduler can run the handler or action again. Under server execution, only
  the serving runtime creates a space for a name.
- A hashtag search by `wish()` takes the scope values `"~"`, `"."`, `"profile"`,
  and space DIDs, and fails on any other value. `"~"` searches the favorites in
  the user's home, `"."` the mentionables of the current space, `"profile"` the
  `elements` of the user's current profile, and a DID the mentionables of that
  space. With no scope, it searches the favorites.
- The wish targets `#profile`, `#profileName`, `#profileBio`, and
  `#profileSpace` resolve from the profiles the home lists that are the user's
  own and are not retired. The current profile is the default, or else the most
  recently used, or else the first in the list. A runtime that sets
  `preferredProfileSpace` puts that profile first, and these targets fail when
  it is not among those profiles.
  [`wish.md`](../../common/conventions/wish.md#well-known-profile-targets)
  describes the targets.

## Data Model

### Profile Space Identity

Profile creation uses the **anonymous** `PatternFactory.inSpace()` (CT-1650):

```ts
// Shown inside a pattern body.
const profile = ProfileHome.inSpace(undefined, {
  grants: { "*": "WRITE" },
  root: true,
  spaceKind: "profile",
  selfOwned: true,
})({
  initialName: name,
});
```

The argument MUST be omitted. A *named* `inSpace(spaceName)` names a space as
the calling space calls it: the home space records one allocation per name, so
every profile created under one name would land in one space. The anonymous case
instead records one allocation per call, keyed by the creating handler's frame
cause (per-user home-space input links + the durable per-event id). Each
allocation creates a space with a random DID ([random space
identities](random-space-identities.md)), so the space is unique per user AND
per creation event, and stable across the cross-space-commit retry. The space
owns itself and declares the `profile` kind: its access list grants its own
DID OWNER and the wildcard `"*"` WRITE, and the creating user holds a
delegation from the space's key, recorded in the home space and presented
when the user's runtime opens the space, in place of a grant
([profile delegation](profile-delegation.md)). The creating runtime holds that
delegation from the moment the key signs it, so creation itself, the commit
placing the profile and the copy of its pattern into the space, is made under
the space's own grant and not the wildcard. A profile created before
profiles owned themselves names its creator as owner instead. Other users read a profile's
name, and a runtime showing a profile writes into the profile's space — its
per-session state at the least — so a space granting READ alone refuses the
visit. The space's access list therefore protects nothing in a profile. The
owner integrity on the profile's data fields does ([Authorization](#authorization)),
and the profile's view state is per session, so a visitor's writes reach
neither. `root: true` makes the profile the space's root: the space's genesis
commit reserves the root's address, and the commit placing the profile links it
there as the space cell's `defaultPattern`, so a host holding only the space's
DID reaches the profile. A profile space whose genesis reserved no root has no
profile as its root until `cf profile repair-root`, run by an operator or the
person, links its profile there, and is reached only via a link to its profile
until then. The display name is independent of the space identity: it flows to
`initialName`, which the profile shows until a name is stored in the profile's
`name` cell, and into that cell itself at creation. The cell is initialized
statically so it keeps its identity — and the name saved in it — across
releases of the profile pattern; the create handler
queues a second step (`seedProfileName` in `profile-create.tsx`, handed a link
to the new profile rather than reading `profiles`) that stores the creation
name through `setName`, the cell's owner-protected writer, once the profile's
docs have loaded, so `#profile` readers find the name in storage without
running the profile. The step fails loudly when its profile does not resolve.
A profile renamed under an earlier release, whose `name` cell was derived from
`initialName`, loses that saved name once, at its first release under the static
initializer, and keeps every name saved after. After creation, the home reaches
the profile through its link in `profiles`.

### Profile Pattern Output

The profile pattern's result has this shape. The types of its owner-protected
fields also carry the policies that [Authorization](#authorization) describes.

```ts
// Shown at module scope.
import type { Cell, FabricBytes, RequiresIntegrity } from "commonfabric";

type ProfileElement = {
  cell: Cell<unknown>;
  tag: string;
  userTags: readonly string[];
  title?: string;
  source?: "catalog" | "url" | "piece";
};

type ExternalProfileLink = {
  label: string;
  url: string;
};

type ExternalIdentityAssertion = {
  type: string;
  value: string;
  verifiedAt: string;
};

type VerifiedExternalIdentity = RequiresIntegrity<
  ExternalIdentityAssertion,
  readonly ["loom-verified-external-identity"]
>;

type VerifiedExternalIdentityCell = Cell<VerifiedExternalIdentity>;

type ShareInboxPiece = {
  [NAME]?: string;
};

type ProfileInbox = {
  piece?: Cell<ShareInboxPiece>;
};

type ProfilePictureBlob = { space?: string; id?: string };

type ProfileHomeOutput = {
  [NAME]: string;
  [UI]: VNode;
  name: string;
  avatar: string;
  pictureBlob?: ProfilePictureBlob;
  picture?: FabricBytes;
  bio: string;
  inbox?: ProfileInbox;
  externalLinks: ExternalProfileLink[];
  verifiedIdentities: VerifiedExternalIdentityCell[];
  elements: ProfileElement[];
  initialNameApplied: string;
  isEditing: boolean;
  setName: Stream<{ name?: string }>;
  setAvatar: Stream<{ avatar?: string; clear?: boolean }>;
  setPicture: Stream<{
    pictureBlob?: { space: string; id: string };
    picture?: FabricBytes;
    clear?: boolean;
  }>;
  setBio: Stream<{ bio?: string }>;
  setInbox: Stream<{
    inbox?: Cell<ShareInboxPiece>;
    replacing?: Cell<ShareInboxPiece> | undefined;
  }>;
  addExternalLink: Stream<{ label?: string; url?: string }>;
  removeExternalLink: Stream<{ label?: string; url?: string }>;
  publishVerifiedIdentities: Stream<{
    identities?: readonly VerifiedExternalIdentityCell[];
  }>;
  revokeVerifiedIdentities: Stream<{
    identities?: readonly VerifiedExternalIdentityCell[];
  }>;
  addElement: Stream<MutateProfileElementsEvent>;
  removeElement: Stream<MutateProfileElementsEvent>;
  addPiece: Stream<MutateProfileElementsEvent>;
  toggleEditing: Stream<void>;
};

type MutateProfileElementsEvent = {
  catalogId?: string;
  patternUrl?: string;
  title?: string;
  tag?: string;
  userTags?: readonly string[];
  cell?: Cell<unknown>;
  pieceSpace?: string;
  pieceId?: string;
};
```

The streams that form controls send to also take those controls' event fields,
such as `detail`, `target`, and `key`.

`name` is the stored name. `initialNameApplied` is the stored name, or else the
name given at creation, and is what `#profileName` resolves to. `isEditing` and
`toggleEditing` are the state of one session's view of the profile, and are not
owner-protected.

A stored profile may predate a field or stream. A consumer of stored profiles
uses `BackwardsCompatibleProfile` from `profile-home.tsx`, in which the streams
added since the first version are optional. The fields `bio`, `externalLinks`,
`verifiedIdentities`, and `isEditing` have defaults for the same reason.

`pictureBlob` is the profile picture as a blob: a raster image, in any format
an HTML `<img>` decodes, named by the DID of the space whose blob store holds
it and the blob's id there. Its bytes stay out of the profile, so they are
carried by no list, feed or snapshot that carries the profile, and a reader
fetches them from that blob store, `GET /<space>/blobs/<hash>`, which needs no
credential ([files](../../common/capabilities/files.md)). A blob's id is the hash
of its media type and bytes, and the memory server stores a blob's record only
under that hash, so a reference names fixed bytes. Nothing deletes a blob, so
a picture the owner replaces or clears stays fetchable by anyone who holds its
reference. A profile that holds no picture as a blob holds `{}`, and a stored
profile from before the field may hold no `pictureBlob` property.

`picture` is the profile picture as bytes held inline, the format being read
from the bytes: a host that holds only bytes, such as a host's profile
suggestion, sets it so. A profile that holds no picture as bytes holds empty
bytes, and a stored profile from before the field had that default may hold
no `picture` property.

Only the owner sets either, through `setPicture`, which refuses every other
writer. A picture sent as a blob a host stored it in (`pictureBlob`, or
`<cf-avatar-input>`'s `detail.blob`) is stored in `pictureBlob`, and one sent
as bytes (`picture`, or `detail.bytes`) in `picture`; an event carrying both
is taken as the blob, and each empties the other field. The bytes reach the
blob store the way a file's do: the host code that holds them uploads them,
and no pattern does. The profile's edit form drives `setPicture` from
`<cf-avatar-input>`, which crops the picked image to its centered square,
scales it to 128 pixels on each side, and stores it as a blob in the space it
is shown in; `cf profile set-picture` stores the picture as a blob in the
profile's own space.

`avatar` is free text: a URL, a `data:` URL, or a glyph. Its writer
`setAvatar` remains, but no form or pattern in this repository sends to it, and
new profiles hold `""`. It stays in the contract because stored profiles and
deployed readers hold and read it as a string. Every reader draws a profile's
picture, from `pictureBlob` or else from `picture`, or else its avatar text, or
else initials: `<cf-profile-badge>` does so from the live profile, and a
pattern that snapshots a profile's appearance copies the picture's reference or
bytes when there is a picture and the avatar text when there is not.

`bio` (CT-1648) is a short, owner-authored free-text description. Like `name`
and `avatar` it is owner-protected (written only through `setBio`), readable
from the profile result, and exposed as the well-known wish target
`#profileBio`.

`externalLinks` is the owner-authored list of public profiles maintained
outside Common Fabric, such as GitHub, LinkedIn, or a personal site. Entries
contain a display label and an `http(s)` URL; unsafe schemes are rejected before
storage and never render as live anchors. The list is owner-protected and is
mutated only through `addExternalLink` / `removeExternalLink`.

`inbox` is the owner's share inbox pointer: where other principals deliver
things shared with the owner. Its one member, `piece`, is a cell link to the
owner's share inbox piece, the piece whose `receive` stream a sender calls, in
a space of its own, and it names the piece and its space together. The inbox
is either the private inbox the owner's Home creates
([the private inbox](../../features/private-inbox.md)) or one the owner's loom
daemon created, and both take the same offer envelope. Stored, the link is the
`link@1` sigil the profile's pinned-piece elements also use, so the stored
pointer reads:

```json
{ "piece": { "/": { "link@1": { "id": "of:baedreia…", "space": "did:key:z6Mk…", "path": [] } } } }
```

The link names the piece rather than only its space because an inbox space
can hold more than one inbox piece, and a sender that picks one by listing the
space can pick one the owner's reader never reads. It carries no memory host:
the inbox lives on the host the profile pointing at it lives on, so a reader
uses the host it read the profile from. The pointer holds no secret, since it
only says where to knock and the inbox decides what it keeps, and it is
owner-protected, written only through `setInbox`, which takes the link alone
(`{ inbox: <link> }`) and stores it as `piece`, or nothing (`{}`) to clear the
pointer. An optional `replacing` makes the write conditional, checked in the
transaction that writes it: present and `undefined`, it sets the pointer only
while the profile points at no inbox, and a link, only while the profile
points at the inbox that link names. An event without the property writes
unconditionally, so `{ inbox, replacing: undefined }` and `{ inbox }` are
different events. A link to an inbox holding nothing is a link, and names it.
A sender that points a profile only when it has no pointer sends
`replacing: undefined`, since its own read of the pointer is a transaction of
its own and guards nothing. A profile with no inbox holds a pointer without
`piece`; a stored profile predating the pointer has no `inbox` property.

The link sits under `piece` rather than being the stored value itself because
a write to a cell whose document root holds a link goes through the link into
the piece it names, so a pointer stored bare could be set once and never
re-pointed or cleared; under a key, a new link re-binds the slot and an
omitted key removes it.

`verifiedIdentities` is an opt-in list of identifiers that Loom observed only
after a connector successfully authenticated as the profile owner. Each
assertion has exactly three integrity-covered fields: a namespaced `type`, its
`value`, and the ISO timestamp `verifiedAt`. A provider can publish multiple
assertions for one account: GitHub, for example, publishes both
`github.node_id` and `github.login`. This preserves the stable provider ID for
exact matching while retaining the login a local owner-authored person record
may use. Multiple accounts may also contribute assertions of the same type.

The list is owner-protected and writable only through
`publishVerifiedIdentities`, but the list is not the authority that creates an
assertion. Each event item is a durable cell that MUST already carry the
`loom-verified-external-identity` CFC integrity atom over the complete tuple.
The handler validates the tuple's canonical shape and appends the original cell
reference without modifying or copying its value. This lets one assertion
producer create an integrity-bearing capability and any authorized collector
forward that capability without being able to mint it.

Daily refresh updates `verifiedAt` on the same producer-owned assertion cell;
the profile continues to reference that cell. Disabling publication or logging
out passes the original assertion reference to `revokeVerifiedIdentities`,
which removes that exact reference with `removeAll` rather than comparing
identity contents. Stale assertions are a second line of defense, not the
primary revocation mechanism. Consumers MUST ignore
assertions older than their configured freshness window (48 hours by default)
and MUST fail closed when the item-level integrity label cannot be read. Fresh verified identities are
high-authority reconciliation evidence, but do not by themselves force a
merge: the candidate must remain unambiguous and the profile name should
corroborate a name-bearing local persona when available.

The initial trust root trusts Loom acting with the user's Fabric
principal through this pattern's dedicated writer. It therefore does not yet
distinguish arbitrary owner-running pattern code from Loom's connector path;
the integrity atom means "trusted by this Loom/user trust root," not an
independent cryptographic proof from the provider. A later, stronger design is
specified but not implemented here: connectors run in attested cloud
sandboxes, the assertion says that code hash H observed the login, and verifier
infrastructure blesses the allowed hashes. That makes the observation
end-to-end verifiable without hard-coding a closed set of connector providers.

The profile presentation renders every verified assertion, one row each, so a
type a connector starts publishing reaches the profile without a change there.
A type the presentation knows by name carries that name — `github.login` reads
as "GitHub" and links to the GitHub profile — and any other appears under the
type string itself. A type with no public page, such as `email`, shows its
value as text rather than a link. The presentation is itself a consumer of the
list, so it applies the 48-hour freshness window against a clock that ticks
every five minutes, and hides an assertion it cannot date. Each rendered row
binds a `cf-cfc-label` badge to the stored assertion's `value`, so the badge
reports the integrity label the runtime holds for the text beside it, and a
value that lacks the `loom-verified-external-identity` integrity atom shows as
unverified.

`elements` is the profile's counterpart of favorites and mentionables. [Adding
Profile Elements](#adding-profile-elements) describes how entries are made.
Ignoring case, an entry matches a hashtag search whose term equals one of its
`userTags`, or a hashtag written in its `tag`, such as the `profileCard` of
`#profileCard`. A user tag is written without `#`.

## Creating a Profile

A profile is created from the trusted create surface,
`system/profile-create/profile-create.tsx`. The profile picker includes it, in
Home's Profile tab and in the `[UI]` of `wish({ query: "#profile" })` when that
shows the picker. The wish's `[UI]` shows the surface alone when the user has no
profile ([`wish.md`](../../common/conventions/wish.md#well-known-profile-targets)).
All of them send the same `createProfile` event, which carries the name.

The handler, `submitProfileCreation`, creates the profile in a space of its own
([Profile Space Identity](#profile-space-identity)), appends its link to the
home's `profiles` list, and queues the step that stores the name
(`seedProfileName`). That step also points the profile at the home's private
inbox, when the profile points at none, and sets the picture chosen on the
surface, or, where the user's host suggested one and the user did not remove it,
that one. Choosing a picture needs no gesture, as
`system/profile-create/README.md` describes. The current view does not navigate
away. A `#profile` wish that found no profile resolves to the new one once the
home lists it. With other profiles listed, creating one does not change which is
current.

## Adding Profile Elements

The profile's streams add and remove elements. They and the edit form's controls
are bindings of one handler, `mutateElements`, which is the only writer of
`elements`. Callers do not push to `elements` directly. An element whose `cell`
is already in the list is not added again.

- `addElement` adds a card. An event with a `patternUrl` adds a reference card
  that shows the URL and is not compiled or run. Any other event adds a titled
  card. The tag of either is the event's `tag`, or else its `catalogId`, or else
  its `patternUrl`, or else `profile`.
- `addPiece` adds a link to an existing piece, named by `pieceSpace` (a space
  DID) and `pieceId`. The piece can be in any space.
- `removeElement` removes the element whose cell the event names.

The edit form shows a card button, a link form, a form that pins a piece, a tags
field that these share, and a remove control on each element.

## Authorization

Each owner-protected field has the type `OwnerProtectedProfileWrite`, which
combines three things:

- `WriteAuthorizedBy` names the one handler that may write the field.
- `RepresentsCurrentUser` labels what that handler writes with the principal the
  write acts for.
- `ownerPrincipal` refuses a write by anyone but the field's owner, once the
  field's stored label names one.

The label's integrity atom has this shape:

```ts
// Shown for illustration only.
{ kind: "represents-principal", subject: principalDid }
```

| Field | Writer |
|--|--|
| `name` | `setName` |
| `avatar` | `setAvatar` |
| `pictureBlob`, `picture` | `setPicture` |
| `bio` | `setBio` |
| `inbox` | `setInbox` |
| `externalLinks` | `mutateExternalProfileLinks` |
| `verifiedIdentities` | `publishVerifiedIdentities` |
| `elements` | `mutateElements` |

`setPicture` also checks in its own code that the writer is the profile's owner,
the person `profileOwnerOf()` names. The policy that handler declares for its
two fields names it as their writer but binds no owner.

The policies ask for no gesture, so a pattern that runs for the owner can send
to the streams. The edit form is shown only to the owner, for convenience: it
treats the viewer as the owner when the profile is one of the candidates of the
viewer's own `#profile` wish, which a retired profile is not.

The Profile section of
[`HOME_SPACE.md`](../../common/conventions/HOME_SPACE.md#profile) describes which
principal becomes the owner of a field, which fields store no policy, and which
claims bind only honest runtimes.

Each of the home's lists of profile links carries `"profile-link"` integrity and
declares the one handler that may write it. None has an `ownerPrincipal`. A new
link in `profiles` is written by `submitProfileCreation`, and also needs a click
that carries the markers of the trusted create surface. That contract covers the
entry in the list. The same section of `HOME_SPACE.md` gives the writers of the
other lists.

## Tests

| What is covered | Where |
|--|--|
| A shared pattern shows each user their own profile and offers the create surface | `patterns/integration/shared-profile.test.ts`, which runs `patterns/examples/shared-profile-demo/main.tsx` |
| Creating, adding, editing, and defaulting profiles from Home | `patterns/integration/home-profile.test.ts` |
| A profile survives a reload | `patterns/integration/home-profile-reload-durability.test.ts` |
| A profile created before Home exists | `patterns/integration/profile-before-home.test.ts` |
| Wish targets, the `"profile"` scope, profile ordering, and the create surface | `runtime/runner/test/wish.test.ts`, `runtime/runner/test/wish-scope.test.ts` |
| Owner protection of profile fields, and writer protection of home lists | `runtime/runner/test/profile-owner-cfc.test.ts`, `runtime/runner/test/home-profile-lists.test.ts` |
| The profile pattern, the create surface, and profile ownership, ordering, and retirement | `patterns/system/profile-home/`, `patterns/system/profile-create/`, and the `profile-*.test.ts` files in `runtime/runner/test/` |

The [shared-profile participant roster guide](shared-profile-rosters.md) shows
how multi-user patterns build live participant lists on this model.

## Open Questions

- How should a user remove a profile that is listed, not deleted, and absent?
  Retiring refuses a profile that is not one of the user's own, and an absent
  profile has no label that makes it so. When every profile the home lists and
  has not retired is absent, `#profile` reports a failure and does not offer to
  create another.
