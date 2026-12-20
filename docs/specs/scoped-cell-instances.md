# Scoped instances

A field's scope selects the partition that holds its rows. For example, a
board can keep its cards in space scope, each person's preferred sort order
in user scope, and an unfinished filter in session scope.

| Scope | Partitions | What another session sees |
| --- | --- | --- |
| Space | One per space | The same cards, subject to read policy |
| User | One per user in the space | The same user's sort order |
| Session | One per session, held on the client | Its own filter |

Each partition has its own sequence numbers. Scope determines storage and
addressing. A value keeps its label when copied across scopes, and a field
that needs confidentiality declares a policy.

[Data model, DATA-23 through DATA-26 and DATA-67](compiled-row-runtime/05-data-model.md#scopes)
defines these rules.
