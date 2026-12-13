/** LIFE-39 decisions for lunch-poll. Parameterized cases use their registration template. */
import type { ParityMap } from "./harness.ts";

// Each fixture maps to the shared ballot behavior it exercises. Both
// voters have the same display name. Art and profile setup are separate
// from the roster.
export const decisions: ParityMap = [
  {
    originalTest: "apps/lunch-poll/multi-user.test.tsx",
    status: "covered",
    counterpart: "transfer",
  },
  {
    originalTest:
      "integration/lunch-poll-keyed-votes.test.ts#shows one session's vote to another after it settles",
    status: "covered",
    counterpart: "propagation",
  },
  {
    originalTest:
      "integration/lunch-poll-vote.test.ts#both users' votes on the same option survive, and a second option tallies independently",
    status: "covered",
    counterpart: "independent",
  },
  {
    originalTest: "apps/lunch-poll/host-controls.test.tsx",
    status: "covered",
    counterpart: "host",
  },
  {
    originalTest: "apps/lunch-poll/main.test.tsx",
    status: "covered",
    counterpart: "ballot",
  },
  {
    originalTest: "apps/lunch-poll/participant-identity-card.test.tsx",
    status: "covered",
    counterpart: "roster",
    patternTest: "Lunch Poll distinguishes namesakes",
  },
  {
    originalTest: "apps/lunch-poll/poll-option-card.test.tsx",
    status: "covered",
    counterpart: "option",
  },
  ...[
    "apps/lunch-poll/art-sync.test.tsx",
    "apps/lunch-poll/generated-art.test.tsx",
  ].map((originalTest) => ({
    originalTest,
    status: "dropped" as const,
    reason: "The row poll has no art generator or synchronization worker.",
  })),
  ...[
    "apps/lunch-poll/day-rollover.test.tsx",
    "apps/lunch-poll/lunch-stats.test.tsx",
  ].map((originalTest) => ({
    originalTest,
    status: "dropped" as const,
    reason:
      "The row poll groups votes by UTC day. Local rollover and historical lunch statistics are separate behaviors.",
  })),
  ...[
    "apps/lunch-poll/read-cost.test.tsx",
    "apps/lunch-poll/voter-index.test.ts#compares every member for a subject whose key names none",
    "apps/lunch-poll/voter-index.test.ts#compares only the members the subject's key names",
    "apps/lunch-poll/voter-index.test.ts#keeps apart two members that share a key but are not the same",
    "apps/lunch-poll/voter-index.test.ts#keys no member until the first lookup",
    "apps/lunch-poll/voter-index.test.ts#returns `undefined` for a subject no member is the same as",
    "apps/lunch-poll/voter-index.test.ts#returns a member for a subject the index cannot key",
    "apps/lunch-poll/voter-index.test.ts#returns a member outside the bucket the subject's key names",
    "apps/lunch-poll/voter-index.test.ts#returns a member the index cannot key",
    "apps/lunch-poll/voter-index.test.ts#returns a member whose key differs from the subject's",
    "apps/lunch-poll/voter-index.test.ts#returns the member the subject's key names",
    "integration/lunch-poll-diagnose.test.ts#compactActionSite / names a builtin by the builtin it is",
    "integration/lunch-poll-diagnose.test.ts#compactActionSite / names the authored site a handler id ends in",
    "integration/lunch-poll-diagnose.test.ts#compactActionSite / names the file, line and column of an authored site",
    "integration/lunch-poll-diagnose.test.ts#compactActionSite / names the result sink for a sink on the result",
    "integration/lunch-poll-diagnose.test.ts#compactActionSite / names the symbol of an action with no authored site",
    "integration/lunch-poll-diagnose.test.ts#measures a poll two voters joined, filled, and voted in",
    "integration/lunch-poll-diagnose.test.ts#refuses a case with more voters than users before opening a harness",
    "integration/lunch-poll-diagnose.test.ts#selects the production-size preset while honoring explicit overrides",
    "integration/lunch-poll-diagnose.test.ts#voterIdentity / names a voter by the link that reaches their profile",
    "integration/lunch-poll-diagnose.test.ts#voterIdentity / names a voter by the name on their resolved profile",
    "integration/lunch-poll-diagnose.test.ts#voterIdentity / names no voter for a vote that has none",
    "integration/lunch-poll-diagnose.test.ts#voterIdentity / refuses a voter it cannot name",
    "integration/lunch-poll-diagnose.test.ts#voterIdentity / tells two links apart by the scope they are stored under",
    "integration/lunch-poll-diagnose.test.ts#voterIdentity / tells two links apart when a path segment holds a separator",
    "integration/lunch-poll-keyed-votes.test.ts#keeps a lunch-time burst from becoming a retry storm",
    "integration/lunch-poll-keyed-votes.test.ts#stores a cast vote where another session reaches it by key",
  ].map((originalTest) => ({
    originalTest,
    status: "dropped" as const,
    reason:
      "The row engine indexes principal references directly. The cell identity index, read accounting, burst retries and diagnostic probes are specific to the cell runtime.",
  })),
];
