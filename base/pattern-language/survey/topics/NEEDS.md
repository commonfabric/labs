# Topics

[Original board](../../../../patterns/apps/topics/main.tsx) and
[Topic](../../../../patterns/apps/topics/topic.tsx). The survey source describes
per-user page controls and the board's activity key. It uses a defaulted
per-user writable, state-bound handlers, fallback selection and numerical
comparisons. The limit starts at 50 and persists across the same user's tabs.
The draft is session-scoped in the original. No filing or topic-editing verb is
introduced by this slice.

## Authority and state

- CLI create takes a nonblank title and agent display name. It preserves the
  initial body's whitespace and uses Fabric's identity for its write authority.
  The agent name in the event is a display signature. Browser create requires
  the viewer's canonical profile. Both allocate the permanent board-local
  number, add membership, update the count, and return or expose the created
  topic in the one transaction.
- The guard on board writes permits only the two creator handlers. A child
  holding the board for mentions and backlinks cannot append to it. A names
  write at the new number does not read other topics.
- Comments and links have structured authors and stable references. Their write
  paths reject missing, foreign and already-retracted targets where applicable.
  Retraction preserves a record and its audit facts. Explicit mentions are
  reference updates apart from signed content mutations. Prose mentions are
  derived and must change with the text.
- The full listing puts unnumbered legacy topics last, in filing order. The card
  list orders by last activity, falls back to creation, and breaks ties by the
  member link. Loading or refusing the board is not equivalent to a settled
  empty list.

## Needs and gaps

- **Transporting an unread reference.** Numeric slugs, the published index, and
  editor mention candidates carry opaque topic links. Reading the board copies
  the scalars it offers but reads through no topic. A typed natural-key lookup
  under LANG-20 is useful, yet the published numbered path still needs a source
  way to map to an opaque reference without dynamic field names, assuming a
  grant, or expanding a referenced topic. The unresolved LANG opaque-handle
  contract is load-bearing here.
- **Total ordering.** LANG-50 permits a field comparator, and DATA-28 gives
  collection order. The original card SQL breaks equal activity times with
  member_cf_link. A stable array sort on activity alone breaks ties in
  collection order. They match only with evidence that the orders coincide.
  Identity cannot be inspected as text under the proposed language. This slice
  exposes the activity key and paging, without choosing a different order.
- **Queries and typed edit surfaces.** A LANG-60 parameterized closure is a
  candidate for backlinks. It still needs the provider's permission, the
  original refused/pending behavior, maintained mirrored fields, and the
  opaque/direct distinction. Continued parity needs Markdown editor behavior,
  protected event surfaces, recorded agent and profile authority, and card
  snippet/date formatting. This source does not supply those contracts or the
  transactional filing/index path.
