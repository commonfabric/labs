# Lunch Poll

The [original poll](../../../../patterns-legacy/apps/lunch-poll/main.tsx) and
[participant card](../../../../patterns-legacy/apps/lunch-poll/participant-identity-card.tsx)
share the roster, options, votes, host and visit history with readers. A reader
can see the results before joining.

## Constructs used

| Kind                 | Source use                                                                                                                                                                                                                                                                     |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Rows and references  | Profile links, roster statements, host link, options, votes, and visits. A vote is found by the pair of references to its profile and option. Visit snapshots are arrays of records with a profile reference, a name, an option title and a color.                             |
| Types and policy     | Literal color union, optional fields, defaulted shared collections, protected roster writer, represented profile, required profile integrity and vote-mark authorship. Session drafts and confirmations have a structured confidentiality clause.                              |
| Context and handlers | Compare issuer and profile principal. Stamp votes and visits from context and evaluate the view against its context day. Use state-bound handlers, reference checks, field assignments, append, removal and move operations.                                                   |
| Derived reads        | Equality, membership, lookup, filtering, counting, mapping, numeric comparison and stable sorting. Preserve option order in the controls, rank by fewer reds then more greens, and keep ties in collection order. Suppress the winner when the current-day vote count is zero. |
| Views                | JSX headings, lists, poll controls, host controls and text input. A row action sends the option reference. A host draft receives a typed component payload.                                                                                                                    |

## Authority and behavior

- A reader with space access sees the board, roster, vote marks and rankings.
  The underlying policies still govern reads of each source field. A reader can
  join using a resolved profile and nonblank name. Joining twice under the same
  profile adds one entry. The first joiner becomes host.
- A participant with a resolved profile can claim host. Casting requires roster
  membership and a live option reference. Repeating today's color removes that
  vote. A stale vote is recast. Clearing targets the caller's own vote and
  requires a resolved profile even when the caller has no roster entry.
- A current host can add and remove options, persist a validated image, reset
  the ballot, and log, remove or clear visits. Removing an option removes its
  votes. Reset removes all vote occurrences. A visit records the current day's
  matching votes and retains up to 200 visits, keeping the latest by `loggedAt`
  when the cap is exceeded.

## Decided without the specification

- Use ordinary rows for votes and reserve statements for roster entries. Keep
  the vote's author profile and option fixed after creation. Only the voter
  changes a mark. Removing the vote writes its membership and all its fields.
  Each field names the handlers that can cast or clear a vote, remove its
  option, or reset the poll. Removing a vote does not stamp a new mark.
- Use the context's UTC day for vote selection. The actor, vote timestamp and
  visit's `loggedAt` come from the handler context.
- Require a live option on cast and accept only HTTP and HTTPS URLs for a
  picture, which an option shows as a link. The original permits legacy dangling
  option identifiers and uses platform URL parsing and normalization.

## Specification problems found

- LANG-33 and LANG-34 supply the principal and specify attribution through a
  proven binding. The authoring module lacks the canonical profile wish, pinned
  terminal-profile binding and resolution state. The fixture takes a typed
  binding and applies a read requirement. A principal alone can have multiple
  selectable profiles. LANG-91 specifies withholding but the authoring module
  lacks guards to render independent profile setup UI when the binding is
  unavailable.
- LANG-15 and LANG-44 leave statements with their issuers, including after a
  target disappears. Statement-shaped votes would prevent host reset and
  cleanup. LANG-120 lets the vote fields name all four handlers with
  `WritePolicyAnyOf`. The declaration does not distinguish removing a vote from
  changing its mark. The handlers enforce that distinction.
- LANG-47 and the context types provide a date and event time. The shared
  pending-to-aligned local five-minute clock, old raw-vote fallback, uncast
  timestamps and unaddressable legacy votes need a time and migration binding.
  The fixture preserves stale typed votes in its raw export.
- Backdating is pending. The original takes a host-entered date draft or an
  explicit `wentAt` argument and uses it for the displayed visit date and
  retention. Under L.1 the survey logs at the event's context time and orders
  retention by that time. Preserving a separate historical lunch date would need
  a user-entered business date field and a rule for how it affects the history
  display.
- LANG-56 leaves an event with captured row arguments underspecified in
  TypeScript. The fixture uses a closure or the component's typed payload.
  Releasing a private draft at submission needs a reviewed-boundary contract.
  The form submits the input payload. Draft clearing on successful submit and
  clearing confirmations remain open.
- The standard library lacks pinned grapheme segmentation and a portable URL
  parser. Profile badges, initials, localized visit labels, visit statistics and
  generated art are outside this authored surface. Image persistence is
  included. Image generation needs a repeatable sink and the original
  host-controlled keep action.
