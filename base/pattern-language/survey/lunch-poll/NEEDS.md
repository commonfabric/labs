# Lunch Poll

[Original board](../../../../patterns/apps/lunch-poll/main.tsx) and
[participant identity card](../../../../patterns/apps/lunch-poll/participant-identity-card.tsx).
The survey source starts after the original current-day selection. It uses typed
space-scoped collections, identity equality, lookup, count, mapping, and stable
ranking. Anyone with read access can see the votes and roster, including a
viewer who has not joined. Ranking sorts by fewer red votes, then more green
votes, and keeps the options' original order on ties. The original
[ranked summary](../../../../patterns/apps/lunch-poll/main.tsx#L1795) renders
swatches. The
[interactive cards](../../../../patterns/apps/lunch-poll/main.tsx#L1901) iterate
the unranked options.

## Authority and state

| Surface                                   | Original behavior                                                                                                                                                                                                                                                   |
| ----------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Join                                      | Requires the current viewer's resolved live profile and a nonblank display name. Pins the terminal profile link and deduplicates across tabs and renames. The first joiner becomes host. Missing identity writes an explanation, while success or replay clears it. |
| Claim host                                | Any participant with a live profile can take over, without the current host or a resolved display-name string.                                                                                                                                                      |
| Cast                                      | Requires live profile and current roster membership. One vote per profile and option. Repeating the same color today deletes it. A click for a stale vote recasts it. The shared clock must have resolved.                                                          |
| Clear own vote                            | Requires the caller's live profile and removes only their own vote. This handler does not check the roster.                                                                                                                                                         |
| Add and remove options, save image, reset | Host only. Image persistence also checks the URL. Option removal deletes keyed votes for the option, and skips legacy votes whose key cannot be resolved. Reset replaces the entire membership list and also deletes addressable vote records.                      |
| Log, remove, and clear visits             | Host only. Log accepts a titled option or free title and a business-date backdate. It holds a snapshot of today's votes, name and option title, and keeps up to 200 entries ordered by visit date when the cap is reached.                                          |

Options, roster, votes, host and visits are shared. Form drafts and pending
confirmations are per session. The current viewer override is an exported
headless test seam, even though the production UI never calls it. LANG-32 and
LANG-42 rule out a replacement verb that accepts caller-asserted identity. Use
authenticated test identities and inject clocks through the test host.

## Needs and gaps

- **Host deletion of other issuers' votes.** LANG-15 makes statement removal
  issuer-only. LANG-44 and DATA-54 keep statements when their target disappears.
  The bakery's Statement vote shape cannot implement host reset or the option
  cascade. Ordinary vote rows with checked attribution and explicit voter/host
  mutation rules are a candidate. The survey still needs evidence that every
  write preserves attribution and that host rules allow actual removal. This
  source exports no vote or administrative mutation.
- **Canonical profile.** LANG-33 supplies the actor, and LANG-34 allows
  attribution through an already-bound row policy. Neither supplies the current
  profile wish, its independently resolving display name, or a way to pin the
  terminal profile link. Principal equality is a candidate projection join. Its
  equivalence to profile-cell identity across profile changes and legacy votes
  still needs evidence.
- **Time and history.** LANG-47 allows dates and buckets but does not settle the
  pending-to-aligned five-minute clock or the original's local-day
  interpretation. The original raw vote output includes old votes when the
  current-day list is empty. The source receives the selection and implements
  neither date selection, raw vote output, nor visit snapshot writes.
- **Legacy and presentation.** Today's cast handler does not check that the
  supplied option ID still names a live option. Requiring a resolved option
  reference changes that legacy case. The winner gate
  [checks the raw current-day count](../../../../patterns/apps/lunch-poll/main.tsx#L1498).
  A dangling vote can make a zero-vote option appear as the winner. A rewrite
  needs a parity ruling for any change to that behavior. Profile badges/setup,
  initials, localized date labels, visit aggregates, and generated art remain
  outside the slice. Initials use Unicode mark, modifier, regional indicator,
  and ZWJ handling, a concrete grapheme need.
