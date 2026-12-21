/** LIFE-39 decisions for home. Parameterized cases use their registration template. */
import type { ParityMap } from "./harness.ts";

// The directory exposes membership through tabs and denies a visitor the
// whole view. Catalog checks concern those visible rows and owner actions.
export const decisions: ParityMap = [
  {
    originalTest:
      "integration/home-profile-reload-durability.test.ts#a profile created before a reload survives the reload",
    status: "dropped",
    reason:
      "Profile creation runs in a separate space. Registration and default selection persist across Home sessions in the callback tests. Those tests cannot reproduce a browser reload during profile creation.",
  },
  {
    originalTest:
      "integration/home-profile-reload-durability.test.ts#the most recent of several rapid creates survives a following reload",
    status: "dropped",
    reason:
      "Profile creation runs in a separate space. Registration and default selection persist across Home sessions in the callback tests. Those tests cannot reproduce a browser reload during profile creation.",
  },
  {
    originalTest:
      "integration/home-profile.test.ts#creates a profile from the home Profile tab without a cross-space write error",
    status: "covered",
    counterpart: "create",
  },
  {
    originalTest:
      "integration/home-profile.test.ts#creates a second profile from the picker (multi-profile append)",
    status: "covered",
    counterpart: "append",
  },
  {
    originalTest:
      "integration/home-profile.test.ts#moves the default from one profile to another",
    status: "covered",
    counterpart: "choose",
  },
  {
    originalTest:
      "integration/home-rehydration-churn.test.ts#a profile created in the post-reload window is durable",
    status: "dropped",
    reason:
      "Profile creation runs in a separate space. Registration and default selection persist across Home sessions in the callback tests. Those tests cannot reproduce a browser reload during profile creation.",
  },
  {
    originalTest:
      "integration/home-profile.test.ts#creates a profile by pressing Enter in the field (keyboard submit)",
    status: "dropped",
    reason:
      "Home delegates profile creation to the shell. The Profile tab has no name field to submit with Enter.",
  },
  {
    originalTest:
      "integration/home-profile.test.ts#lets an owner edit a non-default profile",
    status: "covered",
    counterpart: "edit",
  },
  {
    originalTest:
      "integration/home-shared-space-catalog.test.ts#`leaves a deleted room out of \\`rooms\\` and lists it under \\`deletedRooms\\` with serving ${serving}`",
    status: "covered",
    counterpart: "deleted",
  },
  {
    originalTest:
      "integration/home-shared-space-catalog.test.ts#`reports denied Home access separately from an empty collection with serving ${serving}`",
    status: "covered",
    counterpart: "ownerOnly",
  },
  {
    originalTest:
      "integration/home-shared-space-catalog.test.ts#shows a row for every entry once its tab is selected",
    status: "covered",
    counterpart: "list",
    patternTest: "Home separates saved, deleted and other rooms",
  },
  {
    originalTest: "system/home/home-refusal-notice.test.tsx",
    status: "covered",
    counterpart: "notice",
  },
  {
    originalTest: "system/home/home-shared-space-catalog.test.tsx",
    status: "covered",
    counterpart: "archive",
  },
  {
    originalTest: "system/home/home.test.tsx",
    status: "covered",
    counterpart: "directory",
  },
  ...[
    "integration/home-interface-schemas.test.ts#keeps authored observation fields, requiredness and literal choices in the host projections",
    "integration/home-interface-upgrade.test.ts#description + suffix",
    "integration/home-rehydration-churn.test.ts#reloading a populated home re-commits nothing already-durable",
    "integration/profile-before-home.test.ts#creates a profile through a wish before Home exists, after which Home opens and lists it",
  ].map((originalTest) => ({
    originalTest,
    status: "dropped" as const,
    reason:
      "Home registers references to profile spaces. It has no host schema upgrade, pre-Home wish or cell rehydration instrumentation.",
  })),
  ...[
    "integration/home-private-inbox.test.ts#gives a Home shown without its header menu a private inbox, and points its profile at it",
    "integration/home-shared-space-catalog.test.ts#`advances revisions exactly and refuses unsupported counters with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`distinguishes an unfinished catalog read from a synchronized empty catalog with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`keeps offer identities and explicit choices immutable with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`preserves concurrent registrations and refuses competing choices with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`records a space the memory server refuses as deleted, and leaves a live one and a deleted one as they are with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`refuses Home replacement without resetting its catalog or navigation with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`refuses malformed stored fields and scalar roots with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`refuses to join or accept a deleted room, and leaves its entry as it is, with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`rejects malformed optional fields in a linked event payload with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`rejects malformed registration values with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`removes only an entry no receipt names, at its observed revision, with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`replaces a deleted direct room on the next \\`openDirect\\` and keeps the deleted one under \\`deletedRooms\\` with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`retains constructor state across new Home source and a fresh replica with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`retains extensions and future states with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`retires a profile whose space is deleted, the one \\`#profile\\` returns, and keeps it retired with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`returns durable operation receipts separately from current membership with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`settles ${scenario} against withheld peer writes with client execution`",
    "integration/home-shared-space-catalog.test.ts#`takes a room the memory server merely refuses for no deleted room, with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#`writes shared records through command bindings without reading Home's private collection with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#answers a retitle's outcome and keeps the entry's revision",
    "integration/home-shared-space-catalog.test.ts#appends no event to Home when every profile points at the inbox Home holds",
    "integration/home-shared-space-catalog.test.ts#confirms a held serving registration only after its wave commits",
    "integration/home-shared-space-catalog.test.ts#holds the same number of serving nodes for one entry and for three while its tab is hidden",
    "integration/home-shared-space-catalog.test.ts#keeps an old revision stale when an invocation ID is admitted again",
    "integration/home-shared-space-catalog.test.ts#keeps the counterpart of a forgotten direct room the manager held only through the catalog",
    "integration/home-shared-space-catalog.test.ts#refuses a choice based on an optimistic transition that loses to a peer",
    "integration/home-shared-space-catalog.test.ts#refuses a malformed retitle and leaves the title",
    "integration/home-shared-space-catalog.test.ts#with a `PersonalSpace` stamp on catalog storage / `creates a group from a session brought up before or after the stamp with serving ${serving}`",
    "integration/home-shared-space-catalog.test.ts#with a `PersonalSpace` stamp on catalog storage / `starts a first direct chat with serving ${serving}`",
  ].map((originalTest) => ({
    originalTest,
    status: "dropped" as const,
    reason:
      "The local directory has no private inbox protocol, revision-checked command receipts, remote room lifecycle or concurrent catalog synchronization.",
  })),
];
