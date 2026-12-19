---
status: historical
created: 2026-05-27
archived: 2026-12-19
reason: "Superseded by the compiled row runtime and its authoring tools."
---

# Multi-User Patterns

Use this guide when one pattern instance should behave differently for different
people or browser sessions while still sharing common state.

The core design step is deciding the sharing boundary for each field before
building the UI.

| State kind                                                                | Scope           |
| ------------------------------------------------------------------------- | --------------- |
| shared records, rooms, messages, documents, role registries               | `PerSpace<T>`   |
| profile, display name, personal preferences, durable personal drafts      | `PerUser<T>`    |
| selected tab, selected room, modal state, local filter text, focused item | `PerSession<T>` |

If a value should be visible to everyone in the same space, make it
`PerSpace<T>`. If it should follow the authenticated user across tabs and
sessions, make it `PerUser<T>`. If opening the same piece in a new tab should
start with a fresh value, make it `PerSession<T>`.

A page load is a new session, so everything derived from a `PerSession<T>`
value is derived and committed again by each load, and a runtime that serves
the pattern starts it for each load. Selection and modal state that feeds
derivations which scale with the data, such as one per row of a list, costs
that much on every load. Where such state may follow the user across tabs,
make it `PerUser<T>`: it is derived once for the user, and a later load reads
it as stored. The FabriChat room keeps its open thread, open editor and drafts
this way (`patterns/system/fabrichat/room.tsx`).

Scopes are data-addressing boundaries, not authorization boundaries. Use CFC/IFC
policy for enforcement, trusted writes, and role-protected operations.

## Basic Shape

Prefer object-shaped shared state and scoped writable aliases when handlers need
stable cell handles.

```tsx
// Shown for illustration only.
import {
  Default,
  handler,
  pattern,
  type PerSession,
  type PerSpace,
  type PerUser,
  UI,
  type VNode,
  Writable,
} from "commonfabric";

interface ChatProfile {
  name: string;
}

const DEFAULT_PROFILE = { name: "" } satisfies ChatProfile;
type ProfileCell = Writable<ChatProfile | Default<typeof DEFAULT_PROFILE>>;

interface ChatMessage {
  authorProfile: ProfileCell;
  authorName: string;
  body: string;
  sentAt: number;
}

interface ChatRoom {
  name: string;
  messages: ChatMessage[] | Default<[]>;
}

interface Conversation {
  rooms: ChatRoom[] | Default<[]>;
}

interface SelectedRoom {
  room?: ChatRoom;
}

const DEFAULT_CONVERSATION = { rooms: [] } satisfies Conversation;

type ConversationCell = Writable<
  Conversation | Default<typeof DEFAULT_CONVERSATION>
>;
type SelectedRoomCell = Writable<
  SelectedRoom | Default<Record<PropertyKey, never>>
>;
type DraftCell = Writable<string | Default<"">>;

interface ChatInput {
  profile?: PerUser<ProfileCell>;
  conversation?: PerSpace<ConversationCell>;
  selectedRoom?: PerSession<SelectedRoomCell>;
  draft?: PerUser<DraftCell>;
}

interface ChatOutput {
  [UI]: VNode;
  profile: PerUser<ProfileCell>;
  conversation: PerSpace<ConversationCell>;
  selectedRoom: PerSession<SelectedRoomCell>;
  draft: PerUser<DraftCell>;
}

const sendMessage = handler<void, {
  profile: ProfileCell;
  conversation: ConversationCell;
  selectedRoom: SelectedRoomCell;
  draft: DraftCell;
}>((_, { profile, conversation, selectedRoom, draft }) => {
  const body = draft.get().trim();
  const currentProfile = profile.get();
  if (!body || !currentProfile.name) return;

  const selectedRoomRef = selectedRoom.key("room");
  const roomRef = selectedRoomRef.get()
    ? selectedRoomRef
    : conversation.key("rooms", 0);
  if (!roomRef.get()) return;

  roomRef.key("messages").push({
    authorProfile: profile,
    authorName: currentProfile.name,
    body,
    sentAt: Date.now(),
  });
  draft.set("");
});

export default pattern<ChatInput, ChatOutput>(
  ({ profile, conversation, selectedRoom, draft }) => {
    const send = sendMessage({ profile, conversation, selectedRoom, draft });

    return {
      [UI]: (
        <cf-vstack>
          <cf-input $value={draft} placeholder="Message" />
          <cf-button onClick={send}>Send</cf-button>
        </cf-vstack>
      ),
      profile,
      conversation,
      selectedRoom,
      draft,
    };
  },
);
```

Use a plain data-shaped input style when the pattern should expose a simple API
and only reads values:

```ts
// Shown at module scope.
interface ChatInput {
  profile?: PerUser<ChatProfile | Default<typeof DEFAULT_PROFILE>>;
  conversation?: PerSpace<Conversation | Default<typeof DEFAULT_CONVERSATION>>;
  selectedRoom?: PerSession<SelectedRoom | Default<Record<PropertyKey, never>>>;
}
```

Use scoped `Writable` aliases when handlers need `.get()`, `.set()`, `.push()`,
`.key(...)`, or stable cell references.

## Shared Directories And "Me"

For a shared list of participants, keep the directory in `PerSpace<T>` and keep
each viewer's pointer or profile in `PerUser<T>`.

```tsx
// Shown at module scope.
interface User {
  displayName: string;
}

interface Directory {
  users: User[] | Default<[]>;
}

interface MyUser {
  user?: User;
}

const DEFAULT_DIRECTORY = { users: [] } satisfies Directory;

type DirectoryCell = Writable<Directory | Default<typeof DEFAULT_DIRECTORY>>;
type MyUserCell = Writable<MyUser | Default<Record<PropertyKey, never>>>;

interface DirectoryInput {
  directory?: PerSpace<DirectoryCell>;
  me?: PerUser<MyUserCell>;
}

const joinAs = handler<{ name: string }, {
  directory: DirectoryCell;
  me: MyUserCell;
}>(({ name }, { directory, me }) => {
  const displayName = name.trim();
  if (!displayName) return;

  const users = directory.key("users");
  users.push({ displayName });
  me.set({ user: users.key(users.get().length - 1) });
});
```

This keeps the participant list shared while letting each authenticated user
remember which entry is theirs. For simpler demos where names are immutable and
unique enough for the domain, a `PerUser<string>` display name plus shared
records that carry that name can also be acceptable.

Source identity from the viewer's **shared profile** rather than a free-text
field: `wish({ query: "#profile" })` resolves the current viewer's profile, and
its built-in `[UI]` covers the whole lifecycle (create surface when the user has
no profile, a picker with inline create when they have several). On join, store
a **link to that profile cell** in the shared entry and render every participant
with a live, visitable `<cf-profile-badge $profile={p.profile} />` — cross-space
reads resolve for any authorized viewer (CT-1667/1687), so the badge stays
current, carries the verified-identity seal, and links to each contributor's
profile. Snapshotting the `#profileName` value and the profile's face instead
is the self-containment fallback (renders with remote profile spaces offline).
`profileFace(profile)`, from `patterns/system/profile-face/profile-face.ts`,
reads the face to copy: the picture, or else the avatar text, only as the
profile's owner set it. A stored picture may not be its owner's: earlier
releases let anyone set one through `setPicture`, and bytes can be stored
without a label, so a picture copied another way may be someone else's.
The copy itself carries no claim: only a live `<cf-profile-badge>` checks the
face it draws.
See
the [shared-profile roster guide](../../specs/shared-profile-rosters.md);
canonical live-link demo:
`patterns/examples/profile-roster-live-demo/profile-roster-live-demo.tsx`;
worked examples: `patterns/examples/profile-group-chat/main.tsx`,
`patterns/showcase/scrabble/main.tsx`,
`patterns/showcase/battleship/multiplayer/main.tsx`,
`patterns/apps/lunch-poll/main.tsx`.

**`<cf-profile-badge>` is the one idiomatic way to render an identity** — avatar +
name + the runtime-attested generative seal (an aura ring derived from the
owner's DID and, for a profile, the profile's space, + cursor glint; there is no
shield icon), navigable to the person's profile. Verification attests the
principal; the seal tells their profiles apart, so two profiles of one person
look like two people. A document that carries the person's claim without being
a profile, such as a room's record of them, wears the person's seal alone, the
same in every space. Prefer it
anywhere an identity appears (rosters, message authors, "playing as",
scoreboards); inline a name into a string only as an explicit fallback. Four
variants, all carrying the same seal (CT-1761):

A roster written before the space had profiles holds a name and no cell to
bind. Pass that stored name as `fallback-name` rather than branching the render
on whether the row has a profile — a presence test on a cell-typed field reads
truthy when the field is absent, so the branch would take the wrong arm exactly
where it matters. The fallback is untrusted and shows only where no profile
resolved: it never renders beside the seal, and never over a profile that
resolved without a name.


| variant | shows | use for |
| ------- | ----- | ------- |
| `full` (default) | avatar + name pill | roster rows, "playing as" |
| `chip` | name + compact seal dot (no avatar) | inline names in dense UI, participant strips |
| `circle` | avatar + seal ring only (name on hover / for AT) | avatar strips, message gutters |
| `hero` | large avatar over name | profile page header (pair with `noNavigate`) |

Storing a live profile **cell** in shared state is what lets every viewer render
the badge. Keep that shared state **object-wrapped** (`{ items: [...] }`, like the
roster's `Roster` or scrabble's `PlayerRoster`) rather than a bare
`Writable<T[]>`: a bare array with a nested live cell unwraps to a weak object and
breaks CTS handler-state / `.get()`-snapshot output typing. Two rules make it
work (see `scrabble/main.tsx`): type the **input** value-side — `PerSpace<Roster>`,
not `PerSpace<Writable<Roster>>` (handlers still take `Writable<Roster>` state, so
the body uses field access `players.list` while handlers use `.get()`/`.key()`);
and type the **output** as a profile-less view (`Omit<Player, "profile">`) so the
flat `.get()` snapshot doesn't try to reconcile the live cell. With both, the
whole scrabble scoreboard renders `circle` badges for every player.

Do not store user DIDs, session ids, or generated ids only to simulate scoped
visibility. Let `PerUser<T>` and `PerSession<T>` select the right storage
instance. When comparing object or cell identity, use `equals()` instead of
custom `id` fields.

## Presenting Identity

Choosing scopes decides *where* state lives; this section decides *who* a piece of
state belongs to and how to show them. Do not reinvent identity with dead name
strings — resolve the real viewer and render people with the identity components
([COMPONENTS → Identity components](https://github.com/commonfabric/labs/blob/53830d9873f58354fc7d6b4f3c6b6868516e0a8d/docs/common/components/COMPONENTS.md#identity-components)).

### Resolve the current viewer

A pattern body and a `computed()` cannot ask "what is my DID". Only an action or
a handler can, with `currentPrincipal()`, and that returns the user the event
came from ([Handling Events](../concepts/action.md#who-the-action-acts-for)).
To show the viewer, resolve their profile with `wish` (it reads the active
user's home space):

```tsx
// Shown inside a pattern body.
const profileWish = wish<
  Writable<{
    name?: string;
    pictureBlob?: { space?: string; id?: string };
    picture?: FabricBytes;
    avatar?: string;
  }>
>({ query: "#profile" }); // the viewer's profile CELL
const profileNameWish = wish<string>({ query: "#profileName" });
const myName = computed(() => (profileNameWish.result ?? "").trim());
// { pictureBlob }, { picture }, { avatar } or {}
const myFace = computed(() => profileFace(profileWish.result));
const hasProfile = computed(() => profileWish.result !== undefined);
```

**Never** add a "type your name" field and treat that string as the current user.
The viewer is whoever the runtime says they are; `#profile` is how you read it.

### Show every participant with `cf-profile-badge`

```tsx
// Shown for illustration only.
// the viewer — badge bound to their own profile CELL
<cf-profile-badge $profile={profileWish.result} size="sm" />

// everyone else — badge bound to the profile CELL they contributed on join
{roster.items.map((p) => <cf-profile-badge $profile={p.profile} size="xs" />)}
```

`cf-profile-badge` renders **any** participant, not just the viewer: bind the live
profile cell you stored for them on join. Cross-space profile reads resolve for
every authorized viewer (CT-1667/1687), so each badge stays current and carries the
verified seal. Fall back to `<cf-avatar blob={p.pictureBlob} bytes={p.picture} src={p.avatar} name={p.name} />` only when
you deliberately hold just a snapshot — a self-contained piece, or a participant
whose remote profile space is offline. A snapshot of a picture held as a blob is
its reference, not its bytes, so it draws only while the blob's space's host is
reachable, and shows initials otherwise.

> ⚠️ **`$profile` must be at a STATIC `[UI]` position** — like every `$`-binding
> (`$value` / `$checked`). Bind it where the JSX is built once; **never inside a
> `{computed(() => …)}` subtree**. There the cell is auto-unwrapped to a plain value
> and the renderer throws *"Bidirectionally bound property $profile is not
> reactive"*, blanking the whole pattern. Build each view as static JSX and switch
> with `ifElse(cond, staticA, staticB)` as a child of a static wrapper; gate only
> *siblings* reactively. Repro:
> `patterns/dev/scope-bug-computed-vnode-blank/`; the refusal is tested in
> `runtime/runner/test/h-binding-validation.test.ts`.

### Build the roster by join

There is no "list everyone's profiles" primitive. Each viewer contributes their
own identity on join: push their live `#profile` **cell** into the shared
`PerSpace` roster (plus a `{ displayName, ...profileFace(profile) }` snapshot
for the offline fallback), and keep a `PerUser` pointer that is a **cell reference** to their own
entry (see [Shared Directories And "Me"](#shared-directories-and-me)). Decide "is
this me?" with `equals()` on the stored profile cell (or the entry reference) —
never by comparing the mutable, non-unique display name. The live demo
`patterns/examples/profile-roster-live-demo/profile-roster-live-demo.tsx` is the reference implementation.

### Ownership and authorship

"Who created this / who wrote this" is identity too. For display, snapshot the
actor's name and `profileFace(profile)`: the picture, or else the avatar text,
as the profile's owner set them. For an *attested* claim the user cannot forge,
use the CFC wrappers `AuthoredByCurrentUser<T>` / `RepresentsCurrentUser<T>` and
render with `cf-cfc-authorship`. Read-only display works today; note that
owner-protected profile *writes* are currently constrained (see CT-1665).

An `AuthoredByCurrentUser` position names the handler that writes it, and the
runtime labels each write that handler makes `authored-by` the user it acts
for. No gesture is needed:

```tsx
// Shown at module scope.
import type { AuthoredByCurrentUser, WriteAuthorizedBy } from "commonfabric";

type Order = AuthoredByCurrentUser<
  WriteAuthorizedBy<{ glaze: string }, typeof placeOrder>
>;

interface Orders {
  orders: Writable<Order[]>;
}

const placeOrder = handler<{ glaze: string }, Orders>(
  ({ glaze }, { orders }) => {
    orders.push({ glaze });
  },
);
```

- The label is _authority_, as `currentPrincipal()` is: the write ran for that
  user, through the named handler, whether their click or another pattern's
  `send()` reached it. Wrap a `TrustedActionWrite` instead where each write
  must also come with the person's gesture on the named surface.
- A handler the position does not name cannot write it, and a position naming
  no writer cannot carry the label. Nor can a handler run that acts for no one,
  where `currentPrincipal()` returns `undefined`: its write is refused.
- A new value of the type that any handler creates, with
  `new Writable<Order>(…)`, is labeled for the user that handler acts for as
  well, with no writer and no gesture. That too is authority: the user's run
  made it.
- Give the handler's state a name of its own, as `Orders` is above. Written
  inline in `handler<…>`, it makes `Order` refer to itself through
  `typeof placeOrder`, which TypeScript refuses.

### Checking a DID read from data

A DID a pattern reads from its data — a member list, a message's author, an
invitation — is only a string, and anything can be written there. Before showing
one to a person or treating it as the principal a record names, ask
`isWellFormedDID()`, exported from `commonfabric`. It returns whether the value is
a DID in DID Core syntax and at most 256 characters long, and narrows it to `DID`
when it is. A longer DID fails it even when its syntax is valid:

```tsx
// Shown inside a pattern body.
const donutFans = new Writable<string[]>([]);

const addFan = action(({ fan }: { fan: unknown }) => {
  if (!isWellFormedDID(fan)) return;
  donutFans.push(fan);
});
```

- It is the same predicate the runtime decides DID syntax with, so do not
  restate the syntax in a pattern.
- It checks syntax alone. A value that passes names no one in particular and says
  nothing about who wrote it; `currentPrincipal()` is what names the acting user.
- It reads nothing but its argument, so it works anywhere: in an action or
  handler, in a `computed()` or `lift()`, and in a pattern body or JSX, where a
  call on a reactive value is lifted like a call to any other function.
- To take a DID apart, call `parseDID()`, also exported from `commonfabric`,
  rather than splitting the string. It returns the DID's `method` and its
  method-specific `id`, or `undefined` for a value that does not start with
  `did:`, and it can be called anywhere `isWellFormedDID()` can.

### The principal a profile or record names

A profile, or a record written with `AuthoredByCurrentUser`, carries a claim in
its label naming a principal, and `principalOf(target, kind)`, exported from
`commonfabric`, returns that principal's DID. `kind` is `"represents-principal"`
for whom a profile stands for, or `"authored-by"` for who wrote a record:

```tsx
// Shown at module scope.
const inviteBaker = handler<
  { baker: Writable<{ name: string }> },
  { invited: Writable<DID[]> }
>(({ baker }, { invited }) => {
  // Whose own profile `baker` is, by the rule every reader of a person's
  // profiles applies, which `principalOf(baker, "represents-principal")`
  // alone does not decide.
  const principal = profileOwnerOf(baker);
  if (principal === undefined || principal === currentPrincipal()) return;
  invited.push(principal);
});
```

- It returns `undefined` unless the label names exactly one principal, in the
  form only the runtime writes. A pattern cannot write that form for anyone but
  the user it runs for, so a DID it returns is one that user's runtime put
  there. `undefined` means no verified single principal: refuse whatever needs
  one. A label the caller cannot observe, such as one in a space it cannot
  read, also returns `undefined`, as a missing one does.
- It reads the label, and no contents of the value beyond the link pointers
  needed to reach it. Call it in a handler, including on a cell the event
  names, or in a `computed()` or `lift()`, where it updates when the label
  changes. Called in a pattern body it throws.
- The DID is data. Writing it into a label as a claim's subject is refused, like
  any DID a pattern writes there, unless the schema declares it as the
  `ownerPrincipal` and it is the user the pattern runs for.
- A claim binds honest runtimes. The memory server does not check one, so it
  does not hold against a modified client.
- `principalsOf(target, kind)` returns every principal the label attests: `[]`
  for none, several for a contested one. Read it where a value nobody attests
  is fine but one someone else attests is not.
- `profileOwnerOf(profile)` returns the person whose own profile `profile` is,
  by the rule Home and `#profile` apply ("Profile" in
  [`HOME_SPACE.md`](../conventions/HOME_SPACE.md)), or `undefined`. Read it,
  not `principalOf(profile, "represents-principal")`, to ask whether a profile
  is someone's, since it also refuses a profile whose name is borrowed from
  another document.
- `resultOwnerOf(cell, field)` names the pattern whose result owns the
  document `cell` is in, as `space/id`, when that result's own `field` is that
  document, or `undefined` otherwise and for a document no pattern's setup
  derived. A handler that decides by several cells of one pattern, as a guard
  over Home's lists does, checks each by the field it must be, so that a
  binding of another pattern's cells, or of the right pattern's cells in the
  wrong places, is refused; a pattern cannot forge the answer. Without
  `field` it says only whose the document is, which is not enough for that.
- A field that links a document has its own label, separate from the linked
  document's. `principalOf(field, kind, { label: "written" })` reads the
  field's claim of `kind`, such as who wrote the link, while the default reads
  the linked document's claim of `kind`.
- `spaceAccessOf(target, principal)` returns another principal's level, so a
  handler can tell whether the principal a label names is still a member.
  It narrows no computation to per-user scope, as `spaceAccess(target)` does.

[`principal-of.md`](../../features/principal-of.md) has the details.

### Anti-patterns (do not ship these)

- A "your name" text field used as the current user's identity → resolve `#profile`.
- Deduping a roster by normalized display name → key by cell reference / `equals()`.
- "Is this me?" via `name === myName` → compare the `me` cell reference.
- A person rendered as `{name}` text or a raw `<img>` → `cf-avatar`/`cf-profile-badge`.

### Constraints to design within (today)

- No "who is viewing" read outside an action or handler — `currentPrincipal()`
  names the acting user there, and elsewhere identity is implicit via scope +
  `#profile`.
- No list-all-profiles — build rosters by join (each viewer contributes their own cell).
- Cross-space profile reads resolve (CT-1667/1687) — badge every participant from
  the profile cell they contributed on join. Snapshot + `cf-avatar` is the
  fallback for self-contained pieces or an offline remote profile space.
- Owner-protected profile *writes* (avatar/elements) are blocked (CT-1665) — a
  pattern that only *displays* identity is unaffected.

### What a spec should capture about identity

Any multi-user spec or design should answer these before build — include them as
an **Identity & Presentation** section in the spec:

1. **Who is the current viewer**, and is it resolved via `#profile` (not typed in)?
2. **How is each person displayed** — `cf-profile-badge` for every participant,
   bound to the profile cell they contributed on join (`cf-avatar` + snapshot only
   as an explicit offline fallback)?
3. **What is shared vs per-user** (`PerSpace` roster/records, `PerUser` "me"
   pointer, `PerSession` form state)?
4. **How is a person identified** for dedup / "is this me" — by cell reference and
   `equals()`, not by display name?
5. **Is any record's ownership/authorship attested** (CFC) or just snapshotted?

## UI State

Default UI-local state to `PerSession<T>`:

- selected room
- selected tab
- open modal
- local filter text
- focused or highlighted item
- one-tab form state that should not follow the user elsewhere

Use `PerUser<T>` only when the value should persist for that user, such as a
profile, durable preference, or draft that should resume in another tab.

For pattern-owned local cells that are not inputs, use scoped constructors:

```ts
// Shown inside a pattern body.
const sharedBoard = new Writable.perSpace(DEFAULT_BOARD);
const displayName = new Writable.perUser("");
const selectedItem = new Writable.perSession<string | null>(null);
```

Plain `new Writable(...)` inherits the containing pattern or factory scope. Use
the scoped constructors when the local cell must have a specific sharing
boundary.

## Private State

A scope is an address, not a label: `PerUser<T>` selects whose instance a read
or write reaches, and a handler may copy what it reads there into shared state.
For a value its person would not want anyone else to see, construct the cell
with the value type `Private<T>`, which labels the value for the person whose
write creates it. Private state is a `PerUser` or `PerSession` cell whose value
type is `Private<T>`:

```ts
// Shown inside a pattern body.
const allergies = new Writable.perUser<Private<string>>("");
const openNote = new Writable.perSession<Private<string>>("");
```

What a person types into a control bound to that cell is stored in their own
instance, which the store serves to no other member of the space, under a
label naming them alone. The label follows the value: a value a `computed()`
or a handler makes from it carries it too, and while the display ceiling is
on, as it is by default, a view shows nothing that carries it to anyone else.

Keep a private value out of shared state. Under the shell's `enforce-strict`
mode, a handler that writes one into a cell its piece made is not refused: the
write commits, the cell takes the label, and from then on it renders for the
writer alone. Everyone else sees it blocked, nothing reports an error, and
writing an unlabeled value over it later does not bring it back. A cell whose
schema declares its own readers refuses the write instead.
`docs/specs/cfc-enforcement-matrix.md`, "Runtime-owned-store derived
admission", describes the route. `cf test --cfc-shell-posture` runs at
`enforce-explicit`, one step below the shell's, where such a write is recorded
and flagged; `--cfc-enforcement-mode enforce-strict` reproduces the shell.

Beyond that refusal, the label is checked where a value is shown and at a
sink that has a ceiling configured. A
labeled value written into shared state is still delivered to the other
members' runtimes, which decline to show it, and no default ceiling keeps a
pattern from passing one to `fetchData` or to a language model. The way to
show a private value to other people is a release its person agrees to, as
[`cf-share-snapshot`](https://github.com/commonfabric/labs/blob/53830d9873f58354fc7d6b4f3c6b6868516e0a8d/docs/common/components/COMPONENTS.md#cf-share-snapshot) makes.

Put `Private<T>` on the type the cell is constructed with and nowhere else.
In handler state, and in the pattern's argument and result types, name the
cell by its scope alone:

```ts
// Shown at module scope.
const clear = handler<void, { allergies: PerUser<Writable<string>> }>(
  (_, { allergies }) => allergies.set(""),
);
```

A result field typed `Private<T>` puts the label on the piece's shared
document, naming whoever created the piece, so every other person's read
through that field carries the creator's label. An argument field declares the
label on a shared document in the same way.
`docs/features/current-principal.md`, "A reader named `CurrentPrincipal`",
says how the reader is bound.

Use `Private<T>` for what a person would be upset to see leak. A chat
composer whose text a send handler posts stays unlabeled `PerUser<T>`.

## Authorization And Admin Roles

Scopes decide which data instance a user sees. They do not decide who may write
a protected value.

If a multi-user pattern has admins, moderators, managers, or protected writes:

1. Keep the shared role registry in `PerSpace<T>`.
2. Run one integrity atom through the whole thing: the roles, the roster the
   roles sit in, and the floor on that roster. A second atom for "who may edit
   the roster" makes every roster change after the first one impossible, for
   the reason given below.
3. Define role names, subjects, and the integrity string beside the owning
   pattern.
4. Reuse `patterns/system/cfc/admin/mod.ts` for the registry shape and lookup
   helpers.
5. Name one reviewed handler in the roster's write contract, and send every
   roster change to it as an event.
6. Keep any per-user switch that reveals the admin controls in `PerUser<T>`,
   and give it no integrity at all. It decides what is on screen. It never
   decides who may write.
7. Check the acting viewer's own role inside the handler, with an empty roster
   as the only opening. Without that check the switch becomes the
   authorization, and any viewer grants themselves admin.
8. Make a role name a profile cell drawn from the pattern's own list of
   people, pinned with `resolveAsCell()`. An event says which row; it never
   supplies the identity.

```ts
// Shown at module scope.
import {
  type ActiveAdminRole,
  adminRegistryEntries,
  type EmptyAdminRegistryValue,
  subjectHasAdminRole,
} from "../../system/cfc/admin/mod.ts";
import {
  type AddIntegrity,
  type Default,
  handler,
  type RequiresIntegrity,
  type Writable,
  type WriteAuthorizedBy,
} from "commonfabric";

const CHAT_ADMIN = "chat-admin" as const;

type ChatAdminRole = ActiveAdminRole<ProfileCell, typeof CHAT_ADMIN>;

// The roster carries three contracts, all naming the same atom.
// `RequiresIntegrity` is the floor: a value landing here has to carry the
// `chat-admin` endorsement, and so does every labeled value read on the way to
// writing it. `AddIntegrity` mints that endorsement on the list itself, which
// is what the floor tests; the endorsement each role carries labels the
// entries and does not reach the list path. `WriteAuthorizedBy` names the one
// handler that may write the roster.
type ChatAdminList = RequiresIntegrity<
  WriteAuthorizedBy<
    AddIntegrity<ChatAdminRole[], readonly [typeof CHAT_ADMIN]>,
    typeof commitChatAdminChange
  >,
  readonly [typeof CHAT_ADMIN]
>;

interface ChatAdminRegistryStoredValue {
  readonly admins?: ChatAdminList;
}
type ChatAdminRegistryValue =
  | ChatAdminRegistryStoredValue
  | Default<EmptyAdminRegistryValue>;
type AdminRegistryCell = Writable<ChatAdminRegistryValue>;

// The switch that reveals the admin controls. Any viewer can turn it on for
// themselves, so it carries no integrity: a self-granted value that claimed
// one would endorse every protected write that consulted it.
type AdminManagerModeCell = Writable<boolean>;

// A row is a name until someone claims it with their own profile. A row with
// no profile can hold no role, because nothing says who it is.
interface ChatParticipant {
  readonly name: string;
  readonly profile?: ProfileCell;
}

const currentUserIsAdmin = (
  registry: AdminRegistryCell,
  profile: ProfileCell,
): boolean =>
  subjectHasAdminRole(adminRegistryEntries(registry), profile);

// Who may change the roster. An empty roster is open, which is what lets the
// first admin exist; after that only an admin may grant one. The per-user
// switch is not part of this answer — it decides whether the controls are on
// screen, and a viewer sets it for themselves.
const actorMayChangeAdmins = (
  registry: AdminRegistryCell,
  actor: ProfileCell,
): boolean =>
  adminRegistryEntries(registry).length === 0 ||
  currentUserIsAdmin(registry, actor);

// The one place the roster is written. Every other part of the pattern reaches
// it by sending an event, so a write from an unreviewed action here, or from
// another pattern holding the registry cell under this schema, is refused by
// the runtime rather than by convention.
const commitChatAdminChange = handler<
  { name: string },
  {
    registry: AdminRegistryCell;
    managerMode: AdminManagerModeCell;
    participants: Writable<ChatParticipant[]>;
    viewerProfile: ProfileCell;
    viewerName: string;
  }
>((
  event,
  { registry, managerMode, participants, viewerProfile, viewerName },
) => {
  if (managerMode.get() !== true) return;
  // Gate on the viewer's resolved name, not on the profile being falsy: an
  // unset optional cell input reads back as a present-but-empty handle, so a
  // falsy test on it never fires.
  if ((viewerName ?? "").trim() === "") return;
  // Pin the terminal cell. A bound alias stored or compared as it stands is
  // "whoever the reader resolves", which is a different person in every
  // runtime.
  const actor = viewerProfile.resolveAsCell();
  if (actor.get() === undefined) return;
  if (!actorMayChangeAdmins(registry, actor)) return;
  // The event says which row to grant to. The identity comes from the row,
  // never from the event, so a role can only name someone the pattern already
  // lists.
  const row = (participants.get() ?? []).findIndex(
    (participant) => participant.name === event.name,
  );
  if (row < 0) return;
  const subject = participants.key(row).key("profile").resolveAsCell();
  const displayName = subject.get()?.name;
  if (!displayName) return;
  const admins: ChatAdminRole[] = adminRegistryEntries(registry);
  if (subjectHasAdminRole(admins, subject)) return;
  registry.key("admins").set([
    ...admins,
    { subject, displayName },
  ] as ChatAdminList);
});
```

Two atoms are the trap here. A floored write may only consume reads that share
a single witness atom for the floor. Deciding whether the acting person may
change the roster means reading the roster, so a floor named on a
`chat-admin-manager` atom over roles that carry `chat-admin` can never be met:
the read carries one atom, the floor demands the other, and nothing carries
both. The first change goes through, because it reads an empty roster and
consumes no labeled read. Every change after that is dropped. The drop is
silent, so a roster that can take one admin and never a second looks exactly
like one that works. A test that changes the roster once cannot tell the
difference. One that changes it twice can.

`patterns/system/cfc/README.md` gives the full set of rules under "Floor An
Admin Registry", with the failure each one produces when it is broken, and says
what choosing a cell rather than a name as the role's subject costs and saves.

For protected writes that must come from reviewed UI, check the shared CFC
helper docs before copying from a demo:

- `patterns/system/cfc/README.md`
- `patterns/system/cfc/INDEX.md`
- `docs/common/ai/cfc-helper-authoring-guide.md`

Shared CFC helpers provide reusable policy structure. The pattern still owns its
domain policy: role names, integrity strings, subjects, trusted surfaces, and
which operations require which integrity.

### The viewer's own access to a space

`spaceAccess(target)` returns what the current principal may do in the space
`target`'s value lives in, as that space's access list grants it: `"OWNER"`,
`"WRITE"`, `"READ"`, or `"none"`. It returns `undefined` when the answer is not
known or not available: the access list has not arrived, the space has no
access list, there is no principal to ask about, or `target` is itself
`undefined`, as a value that cannot be read yet is. Treat `undefined` as "not
known", neither as access nor as "no access". `target` is a cell, and it is
required: to ask about the space the pattern runs in, pass a cell that lives
there.

```tsx
// Shown inside a pattern body.
const board = new Writable.perSpace<string[]>([]);
const canManage = computed(() => spaceAccess(board) === "OWNER");
```

Call it inside `computed()`, `lift()`, or a handler. In a computation the level
is that of whoever is viewing, and each viewer sees their own; in a handler, it
is that of the person who sent the event. Called directly in a pattern body it
throws, because the body builds one graph for every viewer.

It decides what to offer, not what is allowed. A memory server in `enforce`
mode, which is toolshed's default, checks every write against the access list
regardless, and a rule a pattern enforces only by consulting
`spaceAccess(target)` holds among honest runtimes and nowhere else. For a write
that must be refused, use a write policy as described above.
[`space-access.md`](../../features/space-access.md) has the details.

### A space's members

`spaceMembers(target)` returns the principals the access list of `target`'s
space names: `principals` maps each one's DID to its level, `"OWNER"`,
`"WRITE"`, or `"READ"`. The list's `"*"` entry names nobody, so it makes no one
a member; it is reported apart, as `anyone`, the level it grants whoever the
list does not name.

```tsx
// Shown inside a pattern body.
const board = new Writable.perSpace<string[]>([]);
const memberCount = computed(() => {
  const members = spaceMembers(board);
  return members === undefined
    ? undefined
    : Object.keys(members.principals).length;
});
```

Only a viewer the access list grants access gets the list, whether through
their own entry or through `"*"`. Anyone else gets `undefined`, which also
means "not known yet", as it does for `spaceAccess(target)`; the result is never
an empty list. Call it where `spaceAccess(target)` can be called. In a
computation the value is the viewer's own, and updates when the access list
changes.

It lists principals, not people. To show each member by the profiles they
joined with, join the space's roster (see
[Build the roster by join](#build-the-roster-by-join)) to it with
`joinSpaceMembers(roster, members, profileOwnerOf, equalsKey)`, which gives each
member the roster's profiles of their own, and show a member with none by their
DID.
[`space-access.md`](../../features/space-access.md#a-spaces-members) has the
details.

### Granting and revoking access to a space

`grantSpaceAccess(target, principal, level)` sets `principal`'s entry in the
access list of the space `target`'s value lives in to exactly `level`:
`"READ"`, `"WRITE"`, or `"OWNER"`, raising or lowering it.
`revokeSpaceAccess(target, principal)` removes the entry. `target` is a cell in
the space, as for `spaceAccess(target)`.

**A grant exposes everything already in the space.** Adding a member changes
no value's label, so the new member can read what was written before they
were added, not only what comes after. Put data a new member must not see in
another space before granting.

```tsx
// Shown at module scope.
const addMember = handler<
  { member: DID },
  { members: Writable<DID[]> }
>(({ member }, { members }) => {
  grantSpaceAccess(members, member, "WRITE");
  members.addUnique(member);
});
```

Both calls work only in a handler whose event is a trusted gesture, a person's
action on a rendered surface or on a native host's reviewed control
([host embedding, §11](../../features/host-embedding.md#11-policy-record-native-reviewed-acts-count-as-trusted-gestures));
anywhere else, or for an event without one, they throw. The person who sent the
event must hold `OWNER` in the space, which may not be their own Home space,
and `principal` must be a DID other than theirs, the space's own, and `"*"`. A
change that would leave the space with no concrete `OWNER` is refused. Every
refusal throws. A throw the handler lets escape drops its whole transaction, so
its other writes are dropped too; the call throws before staging anything, so a
handler that catches the throw has changed nothing for that call.

Granting a level someone already holds, or revoking an entry that is not
there, does nothing, so a handler that runs again for the same event is safe.
The change to the access list commits on its own, just before the handler's
other writes, so if those fail the change still stands; the handler running
again for the same event repairs that.

Both calls work in a handler the serving loop runs as in one a client runs.
There the change commits when the serving loop commits the handler's run, still
ahead of the handler's other writes. A refusal the call itself cannot see fails
the whole run when the run seals, as a throw the handler lets escape does. A
run the serving loop withdraws before that commit changes nothing, and its
event runs again; that is also what a change to the list made after the run
sealed leads to. A client's speculative echo of a served handler changes
nothing either: the served run makes the change.
[`space-access-changes.md`](../../features/space-access-changes.md) has the
details.

### Naming a space

`spaceOf(target)` returns the DID of the space `target`'s value lives in: the
pattern's own space for a cell there, or a new one for a child a handler just
created with `inSpace()`. Write it into data that has to name a space, such as
an invitation, and have the reader check it with `isWellFormedDID()`.

```tsx
// Shown at module scope.
const Bakery = pattern<{ name: string }>(({ name }) => ({ name }));

const openBakery = handler<
  { baker: DID },
  { invitations: Writable<{ space: DID; baker: DID }[]> }
>(({ baker }, { invitations }) => {
  const bakery = Bakery.inSpace(undefined, {
    grants: { [baker]: "WRITE" as const },
  })({ name: "Cruller Corner" });
  const space = spaceOf(bakery);
  if (space !== undefined) invitations.push({ space, baker });
});
```

Call it where `spaceAccess(target)` can be called. It returns `undefined` for
a `target` of `undefined`, and throughout a run that names a space `inSpace()`
has not resolved yet: the runtime creates the space once that run ends,
discards what it wrote, and runs it again, and that next run gets the DID.
[`space-access.md`](../../features/space-access.md#the-spaces-own-did) has the
details.

`spaceOf(target)` follows the links `target` holds, reading the document each
one names. A pattern that holds cells in other spaces by link, such as a list
of `Cell<unknown>` handles, and needs only each one's space, calls
`spaceOfLink(target)` instead: it returns the space the cell's own link names
and reads nothing there. It returns `undefined` in the same cases `spaceOf()`
does, for a `target` of `undefined` and in a run naming an unresolved
`inSpace()` space.

### Telling a deleted space

`spaceDeleted(target)` returns whether a space is deleted, so a pattern that
keeps a list of spaces can put away an entry whose space is gone. `target` is a
cell, naming the space its value lives in, or the space's own DID.

```tsx
// Shown at module scope.
const SavedRooms = pattern<{ rooms: DID[] }>(({ rooms }) => {
  const live = computed(() =>
    rooms.filter((room) => spaceDeleted(room) !== true)
  );
  return { live };
});
```

`true` means the memory server refuses the space because it is deleted, which it
is for good, and `false` that it admits the runtime there or refuses it for
another reason. `undefined` means there is no answer yet: a computation runs
again once the server answers, and a handler is run again with the answer in
place, unless it runs on the client and its event was sent with
`retries: false`; a handler a serving runtime runs is run again either way. It
is also `undefined`, with no answer from the server coming to run anything
again, when `target` is `undefined`, and on a runtime with no memory server to
ask about the space, such as one that reads the space from a local store. Call
it where `spaceAccess(target)` can be called.
[`space-access.md`](../../features/space-access.md#a-deleted-space) has the
details.

## Mapping Shared Lists

`map` is the normal way to render shared lists. Pass object references or cell
references through handlers instead of inventing lookup ids.

```ts
// Shown for illustration only.
const roomButtons = conversation.rooms.map((room) => (
  <cf-button onClick={selectRoom({ selectedRoom, room })}>
    {room.name}
  </cf-button>
));
```

For editable nested objects, pass a writable item reference and use `.key(...)`
inside the child pattern or handler.

## Per-Viewer Work

Under server execution one runtime derives for every viewer. A computed that
reads user-scoped state, such as the viewer's profile, runs once for each user
who demands it, one that reads session-scoped state runs once for each such
session, and so does everything downstream of either
([cell scopes](../../specs/server-side-execution/v2/scopes.md), §2). Two sessions
of one user share that user's instance and have separate session instances. The
runtime learns what a node reads by running it, so nothing in the source says
which derivations fan out, and a client runtime, which derives only its own
viewer's instances, shows none of the cost.

### Keep the viewer out of shared derivations

A tally of shared votes that also marks which entry is the viewer's turns the
tally, the ranking over it, and every card that reads the ranking into
per-viewer work: five copies of each for five users. Derive shared data from
shared inputs alone, and decide what is the viewer's at the leaf, from one small
per-viewer value:

```tsx
// Shown for illustration only.
// `board.entries` reads nothing of the viewer; `me` is their profile cell.
{board.entries.map((entry) => {
  const outline = computed(() =>
    entry.owner !== undefined && equals(entry.owner, me)
      ? "2px solid currentColor"
      : "none"
  );
  return <span style={{ outline }}>{entry.title}</span>;
})}
```

The lunch poll's self ring (`patterns/apps/lunch-poll/main.tsx`) takes this
shape over rows a `computed()` produced, reading the viewer's per-user profile,
and its pattern test checks that the ring lands on the viewer's own swatch and
no other. A per-session read in the same place can fail to resolve; see
[per-session reads in mapped computations](../../development/debugging/gotchas/persession-read-in-mapped-computed.md),
which also says what does.

The shared derivations then run once per change, and only the comparison at the
leaf runs per viewer. The same holds for any "is this me", "my entry", or "can
I" read: carry the identity-free data through the shared derivations and apply
the viewer's identity where it is displayed or acted on.

## Concurrent Edits Without Clobbering

When several users edit the same shared data at once, a handler written as
read-the-whole-value, change it, write it back will lose writes: the runtime
commits optimistically, and the second commit is rejected because its read of
the value predates the other user's edit. Use the **mergeable** write methods so
concurrent edits combine instead of overwriting each other — the commit carries
the operation ("append this", "add if absent", "add this number", "remove
this"), which the server applies against the current durable value:

- Counter shared across users → `count.increment(1)`, not
  `count.set(count.get() + 1)`.
- Set-like shared list → `list.addUnique(item)`, not a read-then-`push`.
- Append to a shared log/roster → `list.push(item)` (already mergeable).
- Delete from a shared list → `list.removeByValue(item)`, not
  `list.set(list.get().filter(...))`.
- Edit one record of a shared list of records → address it by a stable key with
  `list.elementById(key)` and edit its fields directly, instead of finding it by
  index and rewriting the list; manage its membership with `addUnique` /
  `removeByValue`.

A write whose correctness depends on what it first read (for example "join only
if this name is free") is not made safe this way; keep its explicit `.get()` so
it conflicts-and-retries, or use `addUnique` when the condition is uniqueness.
See [Writable → Mergeable writes](../concepts/types-and-schemas/writable.md#mergeable-writes-for-shared-multi-user-state)
for the full method list and the
[mergeable](../../features/mergeable-collection-writes.md) /
[keyed](../../features/keyed-collection-writes.md) collection-write design
notes. The lunch poll (`patterns/apps/lunch-poll/`) is a worked example: its
votes and options are keyed, mergeable, multi-user state.

## Testing Multi-User Behavior

Use pattern tests for deterministic state transitions and browser/integration
tests for identity behavior. A single runtime (or one page that switches
identities) cannot catch cross-user leaks or fails-to-propagate bugs.

Three escalating options:

1. **Multi-user pattern tests (`cf test`)** — the default for pattern
   authors. Export a `multiUserTest({ setup, participants })` descriptor;
   each participant pattern runs in its own isolated runtime against one
   shared space, coordinating via `{ label }` / `{ await }` markers. See the
   "Multi-User Tests" section of `docs/common/ai/pattern-testing-guide.md`
   and the example `patterns/examples/cfc-group-chat-demo/multi-user.test.tsx`.
2. **Multi-runtime integration harness**
   (`patterns/integration/multi-runtime-harness.ts`): opens an
   existing piece in several worker-isolated runtimes (distinct identities,
   or one identity in two sessions); supports trusted-surface CFC events
   headlessly. It serves the authored patterns tree beside its in-process
   storage server, so a `#profile` wish opens the real create surface and a
   pattern whose identity is a profile cell can be driven without a test seam
   standing in for one. Its storage server checks no access list unless given
   `aclMode`; `enforce`, the mode a deployed toolshed runs, is what a test of
   who may read which space needs. A session's `read()`, `readRaw()`,
   `link()`, `send()`, `set()` and `push()` address the piece the harness
   opened, or, given `piece`, another piece, such as one living in a space of
   its own, at the address `link()` returns for a link to it. See
   `cfc-group-chat-demo-multi-runtime.test.ts`,
   `profile-create-surface-multi-runtime.test.ts`, and
   `space-access-multi-runtime.test.ts`.
3. **Two simultaneous browsers**
   (`cfc-group-chat-demo-two-browsers.test.ts`,
   `lunch-poll-vote.test.ts`): guards the real DOM input binding /
   event-provenance / login stack. The lunch-poll test casts two users' votes
   on one option concurrently and asserts both survive — the mergeable-write
   payoff through the browser.

Expected visibility:

- `PerSpace<T>` data should be visible to every identity in the same space.
- `PerUser<T>` data should be isolated by active user DID.
- `PerSession<T>` data should be isolated by active user DID and browser/runtime
  session.

When a test is not intentionally multi-user, use one identity everywhere: CLI,
browser, FUSE, and browser-driving agents. When a test is intentionally
multi-user, use separate browser sessions and verify each active DID before
debugging missing data.

See:

- `docs/features/shared-identity.md`
- `docs/common/ai/manual-testing-guide.md`
- `docs/development/debugging/gotchas/scoped-cell-pitfalls.md`

## Good Examples

- `patterns/examples/scoped-group-chat/plain-inputs/main.tsx`: data-shaped
  scoped inputs.
- `patterns/examples/scoped-group-chat/writable-inputs/main.tsx`: scoped
  writable aliases for mutation-heavy UI.
- `patterns/examples/scoped-user-directory/`: per-user pointer into a shared
  directory.
- `patterns/showcase/battleship/multiplayer/`: shared match state with per-user
  player identity.
- `patterns/examples/cfc-group-chat-demo/`: multi-user chat with CFC-backed
  authorship and admin-protected room creation.
- `patterns/examples/profile-roster-live-demo/profile-roster-live-demo.tsx`: the
  canonical identity presentation — `#profile` viewer resolution, join stores
  each participant's live profile cell, and **every** member renders with
  `<cf-profile-badge $profile={p.profile}>`. `patterns/showcase/scrabble/main.tsx`
  is the worked multi-user example (object-wrapped roster, per-player live badges).
- `patterns/examples/fair-share/`: the snapshot-fallback style — a
  `cf-profile-badge` "You" card with `cf-avatar` for other members (use only when a
  live profile cell is not stored).

## Checklist

- Shared canonical data is `PerSpace<T>`.
- User-owned durable data is `PerUser<T>`.
- State a person would not want others to see is constructed as `Private<T>`.
- Tab/session-local UI state is `PerSession<T>`.
- Handlers use scoped `Writable` aliases when they need stable cell handles.
- The pattern does not store user ids or session ids to fake isolation.
- Object identity uses references and `equals()`, not synthetic ids.
- Concurrently-edited shared collections and counters use the mergeable writes
  (`push` / `addUnique` / `increment` / `removeByValue` / `elementById`), not
  read-modify-write `set`, so simultaneous edits merge instead of clobbering.
- Every participant is rendered with `cf-profile-badge` bound to their profile cell
  (`cf-avatar` + snapshot only as an offline fallback), never a bare name string.
- The current viewer is resolved via `#profile`, not a self-typed name field.
- Derivations over shared data read no viewer state; what is the viewer's is
  decided at the leaf.
- Rosters are built by join (each viewer contributes their live profile cell); "me"
  is a cell reference, not a name.
- Authorization is modeled with CFC/IFC policy, not scopes.
- `PerAny<T>` is reserved for truly scope-polymorphic inner values.
- Multi-user tests verify the active identity for each browser or CLI session.
