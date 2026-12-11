---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record of a local rendered comparison of Lunch Poll and Home."
---

# Lunch Poll and Home browser parity

The original Lunch Poll was captured at 1024 × 768 in a disposable
Toolshed with enforced access control and the 50 ms socket relay.
The compiled screenshot used a disposable native server at the same
viewport and with the same counts. Both had 10 joined voters, 10 options
and 18 votes, with nine green votes on each of the first two options.
The original used Place 1 and Place 2, while the compiled seed used
Noodles and Salad. This was a rendered comparison, with no latency
claim.

The original shows the poll question, participant chips, a highlighted top
choice and a separate compact options summary. The compiled screen now shows
the same question, joined and option counts, and a top-choice panel containing
the leader's tally when votes exist. The leaderboard uses the authoritative or
locally predicted projection already driving the ranked rows. At this viewport
the top-choice banner begins roughly 280 pixels from the top in both screenshots.
The compiled first screen has three complete interactive rows. The original
first screen shows its compact read-only summary, with the interactive cards
below. The authored screen keeps the fork's ranked interactive list.

The original Home default is its Spaces tab, with the Profile in a separate
tab. We captured both after their CSS transitions. The compiled Home now
presents Rooms first and keeps the editable profile alongside the picker.
The public General room and personal room entry have distinct controls. The
tested personal room opened under its creator's identity and was refused to
another profile. A compiled personal room and the original managed space
exercise different host authority.

The display changes left both executable plans unchanged. The browser checked
the poll's empty-leader state, a predicted leader during a held request,
convergence and receipt refusal, as well as Home profile retention and
private-room routing. The current compiled frame does not have the original
poll's day rollover, named profile badges or per-voter swatches, host
settings, option artwork, or visit history. The Home fixture does not
expose the original's multi-profile switcher, managed-space settings,
favorites, Self, agent-runs, chat directory or social-space surfaces.

The original reproduction commands are in the
[Lunch Poll browser control](../../../../patterns/integration/m0-lunch-poll.md)
and [Home browser observations](../../../../patterns/integration/m0-home.md).
