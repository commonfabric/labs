# FabriChat room and message rows

References are the [room](../../../../patterns/system/fabrichat/room.tsx),
[stored records and writers](../../../../patterns/system/fabrichat/room-records.tsx),
[message row](../../../../patterns/system/fabrichat/message-row.tsx), and
[reviewed surfaces](../../../../patterns/system/fabrichat/schemas.tsx).

## Constructs used

| Kind                  | Source use                                                                                                                                                                                                                                                    |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Rows and references   | Shared messages and thread titles, typed root and quote references, author profile, and reaction rows. A tagged body separates plain text, a heterogeneous minimum, a deleted body and an obliterated body.                                                   |
| Types and policy      | Defaulted space, user and session fields, user-clause confidentiality on personal state, optional values distinct from tombstones, and an author field prohibited on obliterated rows.                                                                        |
| Context and handlers  | Viewer's principal for the personal reaction indication. State-bound handlers for draft input, quote choice, thread selection, per-occurrence detail state and the latest-message window. Quote and root handlers validate targets against current room rows. |
| Derived reads         | Equality, optional and tagged-union narrowing, membership, lookup, filtering, counting, mapping, a map keyed by root reference, and a suffix window. Root, quoted message and reply retain their distinct roles.                                              |
| Views and composition | Separate main and thread application sites for the message row. Thread drafts belong to the root's applied sub-pattern. JSX maps stored or filtered rows without an author-supplied key.                                                                      |

## Authority and behavior

- Room access and the fields' labels govern reading. A reader can open a
  readable room before joining. A catalog receipt grants no room membership or
  write authority. The original checks a live selected profile and actual WRITE
  or OWNER for sending, editing, deleting and reacting. Send and react can be
  the first successful act for join-on-write. Manager join, direct offers,
  explicit membership and container placement each have separate admission
  conditions.
- Edit and ordinary delete require live content and the actor's current
  authored-by evidence. OWNER alone permits neither. An author can obliterate in
  a direct room. An OWNER can obliterate while room policy permits it.
  `messageRight` denies edits, deletions and obliterations for both tombstones.
  Ordinary deletion retains the author, and obliteration removes the author.
  Both keep the time and reply location and remove content, attachments and
  reactions. Display rights use the selected profile's verified owner.
- Send and reply check room membership of their targets. A thread member cannot
  start another thread. A thread quote names its root or one of its replies. A
  main composer can only quote a live main-list message. Files belong to the
  room's file store and obey its limit and retention policy. Reactions
  deduplicate by profile and emoji. Retraction checks membership and the actor's
  authored-by evidence on the reaction.
- The original room and thread retitles require a reviewed `ChatRetitle` gesture
  on `ChatRetitleSurface`, an authenticated principal with write access in
  either room kind, and nonblank trimmed title text. A room title is fixed when
  the chat uses its containing space's name or lacks writable title storage. A
  thread retitle targets a message in the room that is itself outside any
  thread. An explicit root or the composer's open thread can name that message,
  and it can have zero replies.
- This source changes personal draft and display state. The exported
  `messageRight` expresses the decision table over trusted observations without
  wiring it to a verb. Shared send, edit, delete, obliterate, react, retitle,
  membership and offer verbs remain unbound pending the evidence below.

## Decided without the specification

- Open the latest 30 messages and extend the window by 30 up to 100. The
  original also has addressed windows, anchors and per-room limits.
- Keep separate message occurrences for the main and thread panes. Keep drafts
  and detail state in user scope and the window and main composer visibility in
  session scope. The fixture does not coordinate the original's single active
  editor. Its personal reaction indicator uses principal equality where the
  original can distinguish selected profiles.
- A live message can display a text attachment stored in a separate row. The
  main and thread windows look up the attachment by message reference. A quote
  includes only the body text. Each reader can expand it independently in the
  two panes.
- Display tombstones uniformly. A verified byline needs a joint read check. A
  rich body uses its declared minimum.

## Specification problems found

- LANG-33 supplies actor and time. Its context lacks room WRITE or OWNER,
  canonical profile, current authored-by, and selected-profile-owner
  observations. LANG-91's integrity guard has no authoring export. An event
  field cannot supply this evidence. User-clause confidentiality on a personal
  draft needs the creator of the scoped state row, which can differ from the
  creator of the room instance.
- The authoring module lacks the reviewed write and multiple complete writer
  contracts of the original. Eight surfaces need these contracts across send,
  edit, delete, obliterate, react/unreact, start conversation, add member, and
  retitle. Authorship annotations on message bodies and reactions are pending
  those writer bindings. Reaction evidence protects the element's membership and
  current content. A verified byline needs to check the body and the
  author-profile reference together.
- LANG-41 and LANG-66 describe effects but supply no capability or correlated
  receipts for uploading and removing attachments, explicit admission, access
  offers, placement, and manager acknowledgment. The source has no host-supplied
  domain decision standing in for these operations.
- LANG-84 describes mounting a member of a kind the room does not name. The JSX
  declarations have no corresponding instance expression or opaque reference.
  Legacy messages also need a migration path preserving reply placement and
  tombstone identity.
- Single-RGI-emoji validation needs the Unicode sets flag, omitted from the
  language table. The original same-name suffix uses text from an attested
  principal, excluded by LANG-81. The fixture only displays stored emoji text
  and keeps principals opaque.
