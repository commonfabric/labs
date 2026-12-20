# Topics

References are the [original board](../../../../patterns/apps/topics/main.tsx)
and [topic](../../../../patterns/apps/topics/topic.tsx).

## Constructs used

| Kind                 | Source use                                                                                                                                                                                                                                                                      |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Rows and references  | Topics with an optional permanent number, comments and links with typed topic references, explicit mention edges, and tagged agent or profile signatures. Audit records hold the principal and event time and distinguish filing, editing and retraction.                       |
| Types and policy     | Defaulted space collections and counters, position-specific audit writer bindings, a represented profile binding, and private user or session controls. Absence of a row or field is distinct from an unavailable read.                                                         |
| Context and handlers | File the topic with a number and advance both counters in one event. Stamp actions with issuer and time, validate a live target by reference, restrict actions to their topic, and retain audit data on edits and retractions. Retract links by reference or newest active URL. |
| Derived reads        | Equality, natural-key lookup, stable sort and slices, maps for activity and comment counts, and selected detail and backlinks. Filter retracted items from the live detail.                                                                                                     |
| Search               | Text search over weighted title and body with prefix matching and spans. Use a demand-driven embedding query and nearest-vector search with cosine distance. Keep search and activity windows separate from the filing listing.                                                 |

## Authority and behavior

- The board's space policy and source labels govern listing, search, counts,
  backlinks and read-through of individual topics. A private backlink remains a
  labeled dependency. The source uses strict reads. A refused contributor gives
  no basis to report a count of the remaining rows.
- An agent passes a display signature. Fabric supplies the authenticated
  principal and the signature grants no access. The browser path uses a resolved
  profile. Both create a topic and advance guarded counters. A topic holding a
  backlink read gains no writer authority over board membership.
- `file` owns the filing audit, `updateTopic` owns the title and body edit
  audits, `comment` owns the comment posting and retraction audits, and `link`
  owns the link posting and retraction audits. Each audit position names its
  writer and carries the acting principal's authorship. The comment edit
  timestamp also names `comment` as its writer.
- Edits, comments, links and retractions use the actor's write authority. The
  original allows an admitted agent to edit a live comment of another author.
  Such an edit keeps the author and posting time. Foreign, missing and already
  retracted targets fail. Explicit mentions are reference edits distinct from
  the editor's prose mention records.

## Decided without the specification

- Use the number as a typed business field and the topic row as the stored
  reference. Backlinks list up to 200 distinct board sources in filing order,
  excluding the selected topic itself. Numbered topics sort by number, followed
  by unnumbered legacy topics in collection order.
- Preserve collection order on equal activity timestamps. The original SQL uses
  the member link as its tie-break.
- Start at 50 cards in the original per-user scope. Keep search and selection in
  session scope. Text search weights title two and body one. Semantic search
  uses cosine distance and the spec's sample embedding sink binding.

## Specification problems found

- The authoring package lacks an opaque reference, typed publication of numbered
  routes, and a handler result typed to a created row and its number. The
  original returns a narrow result and routes it without expanding the topic.
  The fixture uses lookup and a projected listing. Sources that are still
  working or refused need LANG-92 guards.
- LANG-50 and DATA-28 prescribe comparison and occurrence order. The original
  card tie-break needs a portable order on opaque row references. The authoring
  package also lacks a typed indexed cursor.
- The authoring types lack canonical profile resolution, a typed legacy number
  and author backfill, and the original independently bound topic permissions
  when the source lives outside the board. The browser editor's session draft,
  prose mention extraction for existing tokens, Markdown snippets and
  source-specific editor bindings need additional authoring forms. The survey
  derives backlinks from explicit mention edges. The original also indexes
  references extracted from prose and link items.
- The embedding declaration returns a response with a pending Boolean and an
  optional result. VIEW-79 and LANG-92 require unavailable reasons separate from
  optional values, including on each source vector. The fixture exposes the
  query response. Its settled arrays cannot express pending corpus vectors or
  distinguish a sink refusal from absence. SEARCH-32 still requires the sink's
  CFC ceiling to admit every submitted text.
- The row-set skip declaration is missing. The fixture uses the restrictive
  default. Placement of an unavailable reason and a private backlink's label
  across selection, ordering and counts depends on LABEL-39 through LABEL-43 and
  the open questions on row existence and strict windows.
