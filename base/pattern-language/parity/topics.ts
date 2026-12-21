/** LIFE-39 decisions for topics. Parameterized cases use their registration template. */
import type { ParityMap } from "./harness.ts";

// Card navigation and cold opening use mounted controls after reload. The
// mention picker supplies numbered targets. Shell and prose editor
// internals are outside these counterparts.
export const decisions: ParityMap = [
  {
    originalTest:
      "integration/topic-board-child-contract.test.ts#carries the updated comment count on the board's index row",
    status: "covered",
    counterpart: "count",
  },
  {
    originalTest:
      "integration/topic-board-paging.test.ts#shows the next cards in every session of the user who presses Show more, and to no other user, until that user presses Show fewer",
    status: "covered",
    counterpart: "preference",
  },
  {
    originalTest: "apps/topics/activity-scalars.test.tsx",
    status: "covered",
    counterpart: "activity",
  },
  {
    originalTest: "apps/topics/listing.test.tsx",
    status: "covered",
    counterpart: "listing",
  },
  {
    originalTest: "apps/topics/multi-user.test.tsx",
    status: "covered",
    counterpart: "authors",
    patternTest: "Topics attributes each filing to its author",
  },
  {
    originalTest: "apps/topics/naming.test.tsx",
    status: "covered",
    counterpart: "naming",
  },
  {
    originalTest: "apps/topics/topics-rejections.test.tsx",
    status: "covered",
    counterpart: "validation",
    patternTest: "Topics rejects a filing from a stranger",
  },
  {
    originalTest: "apps/topics/topics.test.tsx",
    status: "covered",
    counterpart: "board",
  },
  {
    originalTest:
      "integration/topic-board-child-contract.test.ts#drops only the retracted edge on unmention, leaving the other standing",
    status: "covered",
    counterpart: "unmention",
  },
  {
    originalTest:
      "integration/topic-board-child-contract.test.ts#gives each mentioned topic its own inbound edge, and is not symmetric",
    status: "covered",
    counterpart: "directed",
    patternTest: "Topics rejects a self-mention without adding an edge",
  },
  {
    originalTest:
      "integration/topic-board-child-contract.test.ts#leaves the body-update stamps unset on a topic filed with a body",
    status: "covered",
    counterpart: "initialBody",
  },
  {
    originalTest:
      "integration/topic-board-child-contract.test.ts#lists one row per topic, claiming no edges before any mention",
    status: "covered",
    counterpart: "noEdges",
  },
  {
    originalTest:
      "integration/topic-board-child-contract.test.ts#records a self-mention without earning the topic an inbound edge",
    status: "dropped",
    reason:
      "The picker excludes the selected topic. Both mention handlers refuse a self-mention before recording an edge.",
  },
  {
    originalTest:
      "integration/topic-board-child-contract.test.ts#wires a filed topic to the board's collection, so a sibling's mention becomes an inbound reference",
    status: "covered",
    counterpart: "backlink",
  },
  {
    originalTest:
      "integration/topic-board-demo.test.ts#opens a topic from its card, follows its backlink, and adds a comment the thread shows",
    status: "covered",
    counterpart: "navigate",
  },
  {
    originalTest:
      "integration/topic-retraction-controls.test.ts#retracts the record the reader sees at that row, and stamps rather than removes it",
    status: "covered",
    counterpart: "retract",
  },
  {
    originalTest: "apps/topics/card-paging.test.tsx",
    status: "covered",
    counterpart: "page",
  },
  {
    originalTest: "apps/topics/render-shape.test.tsx",
    status: "covered",
    counterpart: "shape",
  },
  {
    originalTest: "apps/topics/view-identity.test.tsx",
    status: "covered",
    counterpart: "identity",
  },
  {
    originalTest:
      "integration/topics-navigation.test.ts#opens a topic after a cold browser load without scheduler handlers",
    status: "covered",
    counterpart: "cold",
  },
  ...[
    "apps/topics/author-migration-multi-user.test.tsx",
    "apps/topics/author-migration.test.tsx",
    "apps/topics/state-version.test.tsx",
    "integration/topic-author-migration.test.ts#`keeps the legacy placeholder ${JSON.stringify(placeholder)} unattributed`",
    "integration/topic-author-migration.test.ts#`saves a title while an unresolved ${field} leaves migration incomplete`",
    "integration/topic-author-migration.test.ts#`upgrades without a stored creator name and with ${comments.length} comments`",
    "integration/topic-author-migration.test.ts#`waits for a linked ${field} name before completing any author writes`",
    "integration/topic-author-migration.test.ts#activity-scalars step / `waits for a linked ${field} while a verb saves, then keeps both values`",
    "integration/topic-author-migration.test.ts#activity-scalars step / `waits for an unresolved whole ${field} array while a verb saves, then keeps both values`",
    "integration/topic-author-migration.test.ts#fills explicitly undefined structured authors",
    "integration/topic-author-migration.test.ts#fills partial structured authors without replacing their other fields",
    "integration/topic-author-migration.test.ts#keeps the author step pending while a title handler saves over an unresolved comments array",
    "integration/topic-author-migration.test.ts#leaves completion and author fields untouched until a linked comment arrives",
    "integration/topic-author-migration.test.ts#preserves comment links and completion after reopening from stored source",
    "integration/topic-author-migration.test.ts#preserves non-string legacy values without manufacturing authors",
    "integration/topic-author-migration.test.ts#upgrades version zero to the current version without any result read",
    "integration/topic-author-migration.test.ts#waits for an unresolved whole comments array before completing any author writes",
  ].map((originalTest) => ({
    originalTest,
    status: "dropped" as const,
    reason:
      "There is no legacy author or state-version importer on the interactive board.",
  })),
  ...[
    "apps/topics/backlinks-error.test.tsx",
    "apps/topics/topic.test.tsx",
  ].map((originalTest) => ({
    originalTest,
    status: "dropped" as const,
    reason:
      "The board links topics directly. It has no disconnected child board or prose editor that resolves embedded references.",
  })),
  ...[
    "apps/topics/collection-budget.test.tsx",
  ].map((originalTest) => ({
    originalTest,
    status: "dropped" as const,
    reason: "The board has no cell collection read budget to measure.",
  })),
  ...[
    "integration/topic-board-fixture.test.ts#crossrefTargets / returns as many citations as were asked for",
    "integration/topic-board-fixture.test.ts#crossrefTargets / returns citations for every topic inside the citing window",
    "integration/topic-board-fixture.test.ts#crossrefTargets / returns citations for the newest topic, which the board lists first",
    "integration/topic-board-fixture.test.ts#crossrefTargets / returns distinct targets",
    "integration/topic-board-fixture.test.ts#crossrefTargets / returns every earlier topic when asked for more than exist",
    "integration/topic-board-fixture.test.ts#crossrefTargets / returns nothing for a topic older than the citing window",
    "integration/topic-board-fixture.test.ts#crossrefTargets / returns nothing for the first topic, which has nothing to cite",
    "integration/topic-board-fixture.test.ts#crossrefTargets / returns nothing when no topic is asked to cite",
    "integration/topic-board-fixture.test.ts#crossrefTargets / returns only earlier topics",
    "integration/topic-board-fixture.test.ts#crossrefTargets / spreads citations across everything earlier",
    "integration/topic-board-fixture.test.ts#topicTitle / orders titles by index under a plain string sort",
    "integration/topic-board-fixture.test.ts#topicTitle / returns a distinct title for each of the first thousand indices",
    "integration/topic-board-fixture.test.ts#topicTitle / returns a title carrying the index, zero-padded to four digits",
    "integration/topic-board-seed.test.ts#`persists the same topics and citation targets with ${demand} demand`",
    "integration/topic-board-session.test.ts#instance members / openTopic() / opens the newest seeded topic when a topic without citations is listed first",
  ].map((originalTest) => ({
    originalTest,
    status: "dropped" as const,
    reason:
      "Seed generation and linked fixture sessions belong to the original board driver.",
  })),
  ...[
    "integration/topic-create-onscreen.test.ts#times one more topic on a rendered board against an unrendered one",
    "integration/topics-browser-measurement.test.ts#measureTopicsReads() / attributes the runs of an operation that does run, under the same declaration, or refuses the sample where a served page runs no lift",
    "integration/topics-browser-measurement.test.ts#measureTopicsReads() / counts a run carrying no source location apart, and waives it only when declared, or refuses the declared sample too where a served page runs no lift",
    "integration/topics-browser-measurement.test.ts#measureTopicsReads() / returns a run with reads of each named lift, attributed to its own implementation, over opening a topic and returning to the board, or refuses the sample where a served page runs no lift",
    "integration/topics-browser-measurement.test.ts#measureTopicsReads() / returns a sample recording no authored runs for an operation declared to run nothing, or refuses the sample where a served page runs no lift, whatever the declaration",
    "integration/topics-browser-measurement.test.ts#measureTopicsReads() / throws for a run whose source location cannot be parsed, even under the declaration",
    "integration/topics-browser-measurement.test.ts#measureTopicsReads() / throws for an operation that demands nothing",
    "integration/topics-browser-measurement.test.ts#measureTopicsReads() / throws naming pattern coverage for a page whose worker collects it",
    "integration/topics-browser-measurement.test.ts#measureTopicsReads() / throws the operation's own error and leaves no sample in the page",
    "integration/topics-browser-measurement.test.ts#measureTopicsReads() / throws when the runtime client is replaced during the operation, after turning telemetry and read accounting off on the client it enabled them on",
    "integration/topics-browser-measurement.test.ts#timeTopicsOperation() / returns a sample with accounting turned off, delivering no run marker to telemetry a caller left on",
    "integration/topics-browser-measurement.test.ts#timeTopicsOperation() / returns a zero-run sample only when the operation declares it may run nothing",
    "integration/topics-browser-measurement.test.ts#timeTopicsOperation() / throws the operation's own error, ends the interval, and leaves no sample in the page",
    "integration/topics-browser-measurement.test.ts#timeTopicsOperation() / throws when the runtime client is replaced during the operation",
    "integration/topics-navigation-helpers.test.ts#clickCardOpenLink() / clicks the Open link on the card showing the title, asking no other card's link",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / asks a labelled link that has resolved nothing to resolve, then clicks it",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / asks no other labelled link to resolve, through the click and its revalidation",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / asks only the first of several links with the same label to resolve",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / clicks the chosen link once revalidation has asked a newly shown link with its label",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / clicks the labelled link that replaced the chosen one once the replacement's resolution lands",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / does not take a navigation to the same piece in another space for the click's",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / fails within the wait's bound, naming the link, when the click's lookup never settles",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / keeps a replacement in the resolved space and scope",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / passes over a link whose resolution found nothing, to the next match",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / reports the clicked link's navigation when another link's finishes after the click",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / reports the navigation its click made, not one dispatched before it",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / reports what the click opened when the link moves after it was chosen",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / resolves again a link whose first resolution was superseded by a new source",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / returns the destination resolved for this click, not one an earlier interaction left",
    "integration/topics-navigation-helpers.test.ts#clickCellLink() / revalidates after a surviving link's box settles",
  ].map((originalTest) => ({
    originalTest,
    status: "dropped" as const,
    reason:
      "This headless board selects topics in place. Shell link navigation, worker telemetry and browser timings require the original browser driver.",
  })),
];
