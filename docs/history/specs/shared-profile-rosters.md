---
status: historical
created: 2026-06-05
archived: 2026-12-14
reason: "Superseded by the compiled row runtime at cutover."
superseded-by: docs/specs/compiled-row-runtime/21-spaces-and-membership.md
---

# Shared-Profile Participant Rosters

## Status

Guidance + reference demo. Tracks **CT-1649** ("Document shared-profile
participant rosters"). Builds directly on the shared profile space work in
**CT-1645** ([Shared Profile Space](shared-profile-space.md)) and the
multi-profile `#profile` resolution described in
[`wish.md`](../../common/conventions/wish.md#well-known-profile-targets) and PR
#3830.

## The problem

Multiplayer surfaces — chat rooms, lobbies, turn-based games — need to show
*who is here*: a roster of every participant with their name and avatar.

There is **no runtime primitive for "list all users' profiles in this space."**
Profiles live in each user's own profile space (CT-1645), reachable only from
that user's home space. A pattern running in a shared space cannot enumerate the
profile spaces of everyone who has visited. `wish({ query: "#profile" })`
resolves *the current viewer's* profile and nothing else.

## The recommended pattern

Keep the roster as ordinary, app-level shared state and have **each user
contribute their own entry when they join**:

- A `participants: PerSpace<...>` array is the shared roster. Everyone in the
  space reads and appends to it.
- Current-viewer identity (have-I-joined, my draft name) stays `PerUser<>` or
  `PerSession<>` — it is never broadcast directly; it only gates the join.
- The **join flow resolves the current viewer's shared profile** via
  `wish({ query: "#profile" })` (and the convenience target `#profileName`).
  Under PR #3830 a user can have multiple profiles; the wish
  resolves the user's **default** profile in the headless/single-profile case
  and launches the framework picker when there are two or more. Patterns just
  read `wish(...).result`; the multi-profile selection is handled for them.
- The join handler writes that viewer's contribution into the shared roster —
  by default a **link** to their live profile cell (rendered with
  `<cf-profile-badge>`), or a **stable snapshot** of name/picture for the
  self-containment case (see next section).
- Every other user renders each participant from `participants` — a live
  `<cf-profile-badge $profile={p.profile} />` bound to the contributed profile
  cell, which resolves cross-space for any authorized viewer (CT-1667/1687) and
  is **visitable** (clicking it opens that user's live profile). No cross-user
  profile enumeration is ever required.

This is the same shape used by `patterns/showcase/scrabble/main.tsx`
(a `PerSpace` `players` roster + a join handler that `push`es the current
player — its join sources the name and profile from the shared profile this
way) and `patterns/examples/scoped-user-directory/main.tsx` (a `PerSpace`
`directory` + a `PerUser` `me` pointer). The only addition here is sourcing the display
name/picture from the shared profile instead of a free-text field.

## Why links vs snapshots

A roster entry can store a **live link** to the contributor's profile cell (the
default — rendered with the trusted, visitable `<cf-profile-badge>`) or a
**snapshot** of the values copied at join time (a self-containment fallback).
They are different trade-offs.

### Live link (recommended)

Store a reference to the contributor's profile cell (the `result` of their
`#profile` wish) and render it with `<cf-profile-badge $profile={p.profile} />`:

```ts
// Shown inside a handler.
participants.push({ profile: myProfile, joinedAt: Date.now() });
// render: <cf-profile-badge $profile={p.profile} />
```

- **Pros:** Always current — a profile rename or avatar change propagates to
  every roster that links it, with no refresh path. The runtime materializes
  cross-space link targets on read (a read that finds the target absent kicks an
  async load and re-renders on arrival — CT-1667/1687, PR #4019), so the link
  resolves for any viewer with access to the profile's space. The badge is
  **visitable** — clicking it opens the contributor's live profile — and carries
  the runtime-attested verified-identity seal plus the bio / pinned-count
  tooltip. This is the idiom: wish for `#profile`, key identity with `equals()`,
  render the real cell.
- **Cons:** First render shows blanks until the cross-space load lands, and
  the roster's freshness couples to the remote space's availability — offline
  or unreachable profile spaces render empty rather than stale.

### Snapshot (self-containment fallback)

Copy the resolved `name` and the profile's face into the roster entry when the
user joins. `profileFace()` from `patterns/system/profile-face/profile-face.ts`,
given the profile cell, reads the face: the picture, or else the avatar text,
only as the profile's owner set it. A stored picture may not be its owner's:
earlier releases let anyone set one through `setPicture`, and bytes can be
stored without a label, so a picture copied any other way may be someone else's.
The copy carries no claim of its own: a reader of the roster cannot tell it from
anything else a roster writer stored, and only a live `<cf-profile-badge>`
checks the face it draws.

```ts
// Shown inside a handler.
participants.push({ name, ...profileFace(myProfile), joinedAt: Date.now() });
```

- **Pros:** Self-contained — every other viewer renders from plain values
  already in the shared space, no cross-space resolution, no dependency on the
  joiner's profile space being reachable later, except that a picture held as
  a blob is copied as its reference: drawing it fetches it from the blob's
  space, and it shows as initials while that space's host is unreachable. Durable and trivially
  serializable. Renders identically and immediately for all viewers. Best when
  the roster must stay legible with remote profile spaces offline, or when you
  explicitly do not want a live cross-space dependency.
- **Cons:** Goes stale. If the user renames themselves or changes their picture
  after joining, the roster keeps the old values until they re-join / you add a
  refresh path. Renders a plain `<cf-avatar>` — no verified seal, not visitable.

### Verdict

**Default to a live link rendered with `<cf-profile-badge>`.** Cross-space reads
now resolve for any authorized viewer (CT-1667/1687, verified end-to-end across
multiple real identities), so the live badge gives current data, a verified
identity seal, the bio/pinned tooltip, and a visitable link to each
contributor's profile — for the whole price of storing one cell reference.
Reach for a **snapshot** when the roster must render with remote profile spaces
unreachable, or when you deliberately want no live cross-space dependency; a
**hybrid** (snapshot for immediate, availability-independent text *plus* the
live link for the badge and freshness) gives both.

## Reference demos

The **canonical live-link reference** is
[`patterns/examples/profile-roster-live-demo/profile-roster-live-demo.tsx`](../../../patterns/examples/profile-roster-live-demo/profile-roster-live-demo.tsx):
every participant renders with a live, visitable `<cf-profile-badge>` bound to
their real profile cell, identity is keyed with `equals()`, and it was verified
end-to-end across multiple real identities. Prefer it as the starting point.

The snapshot pattern below is the **self-containment variant** — it renders
name/picture from values copied at join time (no live cross-space dependency)
and additionally stores each joiner's profile **cell as the stable identity
key**, deduped with `equals()`. Here the cell is used only for *identity
comparison*, not dereferenced for cross-space render, so it never depends on
other users' profile spaces being reachable. Every API used below is exercised
elsewhere in the repo:

- `wish<string>({ query: "#profileName" })` and reading `.result` —
  `patterns/examples/shared-profile-demo/main.tsx`,
  `patterns/system/chatbot/main.tsx`; `profileFace()` on the profile cell
  in the join handler — `patterns/examples/group-chat-lobby/main.tsx`.
- `PerSpace` / `PerUser` roster + writable-cell aliases + a join handler that
  writes the roster — `patterns/showcase/scrabble/main.tsx`,
  `patterns/examples/scoped-group-chat/plain-inputs/main.tsx`.
- `Date.now()` for timestamps in handlers —
  `patterns/examples/scoped-group-chat/plain-inputs/main.tsx`.
- picture rendering from a snapshot with `<cf-avatar bytes name>` —
  `patterns/examples/group-chat-room/group-chat-room.tsx`.

```tsx
import {
  type Cell,
  computed,
  Default,
  equals,
  type FabricBytes,
  handler,
  NAME,
  pattern,
  type PerSession,
  type PerSpace,
  type PerUser,
  Stream,
  UI,
  type VNode,
  wish,
  Writable,
} from "commonfabric";
import { profileFace } from "../../patterns/system/profile-face/profile-face.ts";

// ---------------------------------------------------------------------------
// Roster shapes
// ---------------------------------------------------------------------------

/**
 * Stable identity for a participant: the contributor's own `#profile` cell.
 * Display name is mutable and not unique (two different people can both be
 * "Alex"), so it must NOT be the identity key. The profile cell is the stable
 * handle — a distinct entity per user — compared with `equals()`.
 */
export type ParticipantProfileCell = Cell<{ name?: string; avatar?: string }>;

/** One participant's contribution to the shared roster (a profile snapshot). */
export interface Participant {
  /** Link to the contributor's profile cell — the stable identity key. */
  profile: ParticipantProfileCell;
  /** Display name, snapshotted from the joiner's profile at join time. */
  name: string;
  /** The picture's blob, snapshotted from the joiner's profile, if its owner
   * set one. */
  pictureBlob?: { space: string; id: string };
  /** Picture bytes, snapshotted instead from a profile that holds its owner's
   * picture inline. */
  picture?: FabricBytes;
  /** Avatar text, snapshotted instead when its owner set no picture. */
  avatar?: string;
  joinedAt: number;
}

export interface Roster {
  participants: Participant[] | Default<[]>;
}

/** Per-user marker so a viewer only joins once and can see "joined" state. */
export interface ViewerState {
  /** Set once this viewer has contributed their entry to the shared roster. */
  joined?: boolean;
  /** Display name shown on the join button after joining (cosmetic only). */
  joinedName?: string;
}

// Use explicit type annotations (not `satisfies`): a `{}` inferred from
// `satisfies ViewerState` loses the optional `joinedName`, so `viewer.joinedName`
// fails to type-check in the pattern body.
const DEFAULT_ROSTER: Roster = { participants: [] };
const EMPTY_VIEWER: ViewerState = {};

type RosterCell = Writable<Roster | Default<typeof DEFAULT_ROSTER>>;
type ViewerCell = Writable<ViewerState | Default<typeof EMPTY_VIEWER>>;

// `void`: the handler reads nothing from its event, and the button delivers the
// serialized DOM click (`type`, `provenance`, target scalars). An empty CLOSED
// object here (`Record<PropertyKey, never>`) is refused by the runner's
// closed-world gate before the handler runs.
export type JoinEvent = void;

// ---------------------------------------------------------------------------
// Join handler: contribute the current viewer's profile snapshot
// ---------------------------------------------------------------------------
//
// `name` (a plain value) and the live `profile` cell are resolved from the
// viewer's shared profile in the pattern body (via wish). The handler appends a
// snapshot to the shared roster, its face read from the profile with
// `profileFace()`, and records that this viewer joined.
// Identity is keyed on the `profile` CELL — never the display name, which is
// mutable and may collide between distinct users. `profile` round-trips through
// the roster write as a link and is compared with `equals()`, the cell-identity
// idiom.
//
// The join reads the roster to decide whether to append, so it is a
// read-modify-write `set` and not a mergeable `push`: a push drops its own read
// of the list from conflict detection, which is what makes disjoint appends
// merge, and pairing it with a dedup read of the same list is what the
// mergeable-push diagnostic reports (see
// docs/features/migrating-collection-writes.md). The keyed `elementById` +
// `addUnique` form does not apply here — it needs a key derived from the
// element, and pattern code cannot read a profile cell's link. Two viewers
// joining at once therefore conflict and the loser retries, which is what makes
// the dedup hold.

const join = handler<JoinEvent, {
  roster: RosterCell;
  viewer: ViewerCell;
  // May be undefined until the viewer's `#profile` wish resolves; guarded below.
  profile: ParticipantProfileCell | undefined;
  name: string;
}>((_event, { roster, viewer, profile, name }) => {
  const trimmed = (name ?? "").trim();
  if (!trimmed) return; // No resolved profile name yet — nothing to contribute.
  if (!profile) return; // No resolved profile cell — no stable identity yet.

  // Idempotent: dedupe by profile-cell identity so a viewer who later renames
  // still counts as joined, and two distinct users sharing a display name don't
  // block each other.
  const participants = roster.key("participants");
  const existing = participants.get();
  const already = existing.some((p) => equals(p.profile, profile));
  if (!already) {
    participants.set([...existing, {
      profile,
      name: trimmed,
      ...profileFace(profile),
      joinedAt: Date.now(),
    }]);
  }
  viewer.set({ joined: true, joinedName: trimmed });
});

// ---------------------------------------------------------------------------
// Pattern input / output
// ---------------------------------------------------------------------------

export interface RosterDemoInput {
  /** Shared roster — every user in the space reads & appends to this. */
  roster?: PerSpace<Roster | Default<typeof DEFAULT_ROSTER>>;
  /** Current viewer's join marker — follows the user, not broadcast directly. */
  viewer?: PerUser<ViewerState | Default<typeof EMPTY_VIEWER>>;
}

export interface RosterDemoOutput {
  [NAME]: string;
  [UI]: VNode;
  roster: PerSpace<Roster | Default<typeof DEFAULT_ROSTER>>;
  viewer: PerUser<ViewerState | Default<typeof EMPTY_VIEWER>>;
  participantCount: number;
  join: Stream<JoinEvent>;
}

export default pattern<RosterDemoInput, RosterDemoOutput>(
  ({ roster, viewer }) => {
    // Resolve THIS viewer's shared profile. Under PR #3830 this yields the
    // user's default profile (or the picker result if they have >= 2). `#profile`
    // gives the live profile CELL (the stable identity used to dedupe, and
    // what the join handler reads the face from); `#profileName` gives the name.
    const profileWish = wish<{ name?: string }>({
      query: "#profile",
    });
    const profileNameWish = wish<string>({ query: "#profileName" });

    // Derived viewer-facing values. Falls back gracefully if the profile has
    // not resolved yet (e.g. user has no profile, or it is still loading).
    const myName = computed(() => profileNameWish.result ?? "");
    // The live profile cell — passed to the join handler as the identity key.
    const myProfile = profileWish.result;

    const participants = roster.participants;
    const participantCount = participants.length;
    const hasJoined = computed(() => viewer.joined === true);
    // Inside a `computed` body, named `computed` values (hasJoined, myName)
    // auto-unwrap to their plain value — do NOT call `.get()` on them here.
    const joinLabel = computed(() =>
      hasJoined ? "Joined" : "Join as " + (myName || "...")
    );

    const boundJoin = join({
      roster,
      viewer,
      profile: myProfile,
      name: myName,
    });

    return {
      [NAME]: "Shared-profile roster",
      [UI]: (
        <cf-screen>
          <cf-vstack gap="3" style={{ padding: "1rem" }}>
            <cf-hstack justify="between" align="center">
              <cf-heading level={3}>
                Participants ({participantCount})
              </cf-heading>
              <cf-button onClick={boundJoin} disabled={hasJoined}>
                {joinLabel}
              </cf-button>
            </cf-hstack>

            {/* Other users' names/pictures rendered straight from the roster. */}
            <cf-vstack gap="2">
              {participants.map((p) => (
                <cf-hstack gap="2" align="center">
                  <cf-avatar
                    blob={p.pictureBlob}
                    bytes={p.picture}
                    src={p.avatar}
                    name={p.name}
                    size="sm"
                  />
                  <span>{p.name}</span>
                </cf-hstack>
              ))}
            </cf-vstack>
          </cf-vstack>
        </cf-screen>
      ),
      roster,
      viewer,
      participantCount,
      join: boundJoin,
    };
  },
);
```

### Notes on the demo

- **`myName` is passed as a plain value to the handler.** The CTS transformer
  auto-unwraps named `computed` values when used as handler state, so the
  handler receives the resolved value, not a cell. Do not call `.get()` on it
  inside the handler. `profile` arrives as a cell, which is what
  `profileFace()` reads.
- **`participants.map(...)` runs on a direct input cell** (`roster.participants`),
  which is the form the transformer lowers to `.mapWithPattern(...)`. Mapping a
  cell reached through a nested map entry would not convert — keep the roster
  array a direct field as shown.
- **`viewer` stays `PerUser`.** Switch it to `PerSession` if "joined" should
  reset in a fresh tab; the join logic is unchanged either way.
- **No `.set()` before the pattern takes over.** The roster/viewer cells use
  `Default<>` so they start empty without any imperative seeding.

### Live-link variant (the recommended idiom)

The live-link approach — store each joiner's profile **cell** and render it with
a visitable `<cf-profile-badge>` — is the recommended idiom; see
[`profile-roster-live-demo.tsx`](../../../patterns/examples/profile-roster-live-demo/profile-roster-live-demo.tsx)
for the complete pattern. The shape:

```tsx
// Shown inside a pattern body.
const profileWish = wish({ query: "#profile" }); // result is ProfileHomeOutput-shaped
// In the join handler, push { profile: profileWish.result, joinedAt }.
// Render each entry with: <cf-profile-badge $profile={entry.profile} />
//   — live, carries the verified-identity seal + bio/pinned tooltip, visitable.
```

Cross-space resolution works for any viewer with access to the profile's space
(CT-1667/1687, PR #4019); the trade-off is availability — entries render blank
while the remote space is unreachable. A hybrid (a snapshot for immediate,
availability-independent text + the link for the badge and freshness) gives
both.

## Recommended approach for chat/game patterns

1. Make the roster `participants: PerSpace<{ ... }[] | Default<[]>>`. Keep
   "have I joined" / draft text as `PerUser<>` (persists across the user's tabs)
   or `PerSession<>` (resets per tab). Never put user/session ids into ordinary
   shared data to fake isolation — use the scope wrappers.
2. On join, resolve the current viewer's shared profile with
   `wish({ query: "#profile" })` (or `#profileName` for just the name). The
   wish returns the user's default profile under PR #3830, with the framework
   picker handling the multi-profile case. Read the face from that profile
   with `profileFace()`.
3. **Store a live link** to each joiner's profile cell by default and render it
   with `<cf-profile-badge $profile={p.profile} />` (live, visitable, verified
   seal + tooltip). Fall back to a snapshot (name + picture copied at join time)
   when the roster must render with remote profile spaces unreachable; a hybrid
   gives availability-independent text plus the live badge.
4. Append idempotently — guard on "already joined" (keyed on the profile cell
   with `equals()`, never the mutable display name) so re-renders and reconnects
   don't duplicate entries (see the `join` handler above).
5. Render every participant directly from `participants`. Do not attempt to
   enumerate other users' profiles — there is no runtime primitive for it, and
   the contributed roster already has everything you need.

## Runnable patterns

Two deployable versions:

- **Live link (canonical):**
  [`patterns/examples/profile-roster-live-demo/profile-roster-live-demo.tsx`](../../../patterns/examples/profile-roster-live-demo/profile-roster-live-demo.tsx)
  renders *every* participant with a live, visitable
  **`<cf-profile-badge $profile={p.profile} />`** bound to their real profile
  cell — current data, verified seal, bio/pinned tooltip, navigable to each
  contributor's profile. Verified end-to-end across multiple real identities.
- **Snapshot (self-containment variant):**
  [`patterns/examples/shared-profile-roster/main.tsx`](../../../patterns/examples/shared-profile-roster/main.tsx)
  renders participants via
  **`<cf-avatar blob={p.pictureBlob} bytes={p.picture} name={p.name} />`**
  from values copied at join time, with the current viewer's own identity on a
  trusted `<cf-profile-badge>`. Verified deployed (`cf piece new … main.tsx`): 0
  console errors; participant rows show avatars; the viewer
  badge shows the profile (or a graceful "Unknown profile" fallback).

## References

- [Shared Profile Space](shared-profile-space.md) — CT-1645 shared profile
  space and owner-protected profile writes.
- [`wish.md`](../../common/conventions/wish.md#well-known-profile-targets) — `wish`
  profile targets.
- `runtime/runner/src/builtins/wish.ts` — `#profile` and `#profileName`
  resolution and the `WishState` result shape.
- `patterns/system/profile-home/profile-home.tsx` — `ProfileHomeOutput`
  (`name`, `picture`, `elements`, `initialNameApplied`) that `#profile` resolves
  to.
- `patterns/examples/profile-roster-live-demo/profile-roster-live-demo.tsx` —
  canonical live-link roster: every participant on a visitable
  `<cf-profile-badge>` bound to their real cell.
- `patterns/examples/shared-profile-demo/main.tsx` — minimal `#profile` consumer.
- `runtime/ui/src/v2/components/cf-profile-badge/` — trusted, visitable identity
  badge (verified seal + bio / pinned-piece tooltip).
- `patterns/showcase/scrabble/main.tsx`,
  `patterns/examples/scoped-user-directory/main.tsx`,
  `patterns/examples/scoped-group-chat/plain-inputs/main.tsx` — `PerSpace`
  roster + join-handler precedents.
- `docs/common/patterns/multi-user-patterns.md` — scope-boundary guidance.
