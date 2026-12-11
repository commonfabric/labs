# FabriChat room and message rows

[Room](../../../patterns/system/fabrichat/room.tsx),
[records and writers](../../../patterns/system/fabrichat/room-records.tsx), and
[message row](../../../patterns/system/fabrichat/message-row.tsx). The survey
source projects text, quotation, and thread markers from one row, including the
distinction between deleted and obliterated bodies. It uses a tagged body,
optional references, and pure derivations. Reply count remains a room list fact.
The source exports no message mutation.

## Authority and state

- The platform checks room-space access. Sending, editing, deleting and reacting
  depend on a live profile and the room's real WRITE or OWNER grant. The visible
  rights use the selected profile's verified owner. The handler checks the
  authenticated actor against current authored-by integrity and can reach a
  different verdict.
- Only a live message's author can edit or ordinarily delete it. Owners cannot
  edit or ordinarily delete someone else's message. An author can obliterate in
  a direct room. An OWNER can obliterate when the room permits it. Delete
  retains authorship unless configured as obliteration. Both remove content and
  reactions and keep a tombstone. An obliterated row has no original author.
- A supplied target, thread root, and quote must belong to the room. A thread
  member cannot become a root. A file must belong to the room's file store. An
  add deduplicates by the selected profile and emoji on the target. A person
  using two profiles can react under each. Retraction checks both reaction
  membership and authenticated authorship.
- Room member admission, manager join, direct/group/container distinctions,
  thread and room title mutations, and access offers have separate admission
  conditions. A catalog receipt does not confer a standing grant.

Room content and shared rendering facts belong to the space. Editor and emoji
picker state and active editor selections survive across a viewer's sessions.
Keep separate main-list and thread-list occurrences. Owned state follows its
occurrence through reorder under DATA-31.

## Needs and gaps

### Trusted actions and authorship in the playable rewrite

The original declares eight reviewed surfaces in
[its schemas](../../../patterns/system/fabrichat/schemas.tsx). The compiled demo
checks the session, room and actor for supported operations. Its ordinary send
endpoint has no reviewed-surface requirement. The full original contract remains
open for all eight surfaces. M8.6 is waiting for the CFC rulings on gesture
assurance and the browser render boundary.

| What the user does                                             | What the original binds                                                                                          |
| -------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| Send in the room, post in a thread or reply to a message       | Four writers share the send action and composer surface.                                                         |
| Edit, delete or obliterate a message                           | Each action has its own reviewed surface and permitted writer.                                                   |
| Add or remove a reaction                                       | Two distinct actions share the reaction surface. The policy applies to the reaction at its position in the list. |
| Start a conversation, add a member or retitle a room or thread | Start, add-member and retitle each have a reviewed surface.                                                      |

The original also labels a stored message with the author of its current
version. Its [message row](../../../patterns/system/fabrichat/message-row.tsx)
passes the body and author-profile cells to `cf-cfc-authorship`. The component
checks their labels together. The compiled byline displays the recorded sender
without checking those labels. A browser activation check on Remove member
provides neither a message authorship observation nor reviewed write evidence.

### Other language and workload gaps

- LANG-33 gives the actor but gives authored code no typed way to inspect the
  current room-space grant, the canonical profile, and the target's current
  writer integrity. A caller's profile, a client-selected viewer, or a rendered
  availability flag cannot stand in for those facts.
- Typed references admit equality and membership lookup (LANG-10, LANG-30). The
  room keys local association maps on those references. A plain-evaluation
  adapter has to preserve identity when a reply refers to its root. Navigation,
  quote and heterogeneous provider interfaces also pass links without needing to
  read the target. The open opaque-reference problem affects all three. A
  reference to a known room collection cannot be built from a client string in a
  rewrite.
- Composer file adds/removes use idempotent outcome receipts and can arrive
  after the next action. Admission, offers and manager updates cross spaces.
  LANG-41 and LANG-66 describe effects but do not define the type, its protected
  surface, its result correlation or the relevant authority. The source omits
  those verbs, attachments, reactions, mixed provider rows, browser controls and
  room windowing.

- **Current Unicode and display aids.** The room accepts one RGI emoji by a
  regular expression with the Unicode sets flag, outside the flags the standard
  library table specifies. Its same-name display disambiguator exposes a
  six-character suffix of an attested principal, explicitly forbidden by
  LANG-81. Both are concrete gaps. A host-provided safe label or agreed new
  display rule needs a separate decision.
