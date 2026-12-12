/**
 * How long a FabriChat manager keeps a request's outcome, and how a session
 * learns its starts' outcomes. Recording an outcome dates it, and discards
 * each decided outcome dated more than the retention period ago, and the
 * earliest dated past the count cap; it dates an outcome it finds undated
 * then, and neither dates nor discards a pending one. A session's
 * `startOutcomes` holds the outcomes of its latest starts, latest first, and
 * a start sent again under an id already decided puts its outcome there
 * again.
 */
import { action, assert, pattern, TESTS, Writable } from "commonfabric";
import type { SharedSpaceCatalogStorage } from "../shared-space/shared-space-catalog.ts";
import {
  FabriChatManagerCore,
  OUTCOME_COUNT_CAP,
  OUTCOME_RETENTION_NSEC,
  START_OUTCOMES_KEPT,
} from "./manager.tsx";
import {
  CHAT_START_ACTION,
  CHAT_START_SURFACE,
  type ChatIndexEntry,
  type ChatManagerNotice,
  type ChatProfile,
  type ChatRequestOutcome,
  type ChatStartOutcome,
  epochNsecFromMsec,
  NSEC_PER_MSEC,
  nsecOf,
} from "./schemas.tsx";

const startGesture = { surface: CHAT_START_SURFACE, action: CHAT_START_ACTION };

/** The retention period, in milliseconds. */
const RETENTION_MSEC = Number(OUTCOME_RETENTION_NSEC / NSEC_PER_MSEC);

/** An hour, in milliseconds, the margin either side of the retention period. */
const HOUR_MSEC = 60 * 60 * 1000;

/** A refused outcome dated `msec`. */
const refusedAt = (msec: number): ChatRequestOutcome => ({
  status: "refused",
  reason: "Seeded.",
  at: epochNsecFromMsec(msec),
});

/** The date the outcome under `id` holds, in nanoseconds, if it has one. */
const dateOf = (
  requests: Writable<Record<string, ChatRequestOutcome>>,
  id: string,
): bigint | undefined => {
  const outcome = requests.get()?.[id];
  const at = outcome?.status === "pending" ? undefined : outcome?.at;
  return at === undefined ? undefined : nsecOf(at);
};

/** The fields the outcome `requests` holds under `id` has. */
const fieldsOf = (
  requests: Writable<Record<string, ChatRequestOutcome>>,
  id: string,
): string[] => Object.keys(requests.get()?.[id] ?? {});

/** Whether `requests` holds an outcome under `id`. */
const holds = (
  requests: Writable<Record<string, ChatRequestOutcome>>,
  id: string,
): boolean => requests.get()?.[id] !== undefined;

/** The id of the seeded outcome `index` minutes old in the count-cap case. */
const seedId = (index: number): string =>
  `seed-${String(index).padStart(3, "0")}`;

/** The space numbered `index`. */
const spaceId = (index: number): string => `did:key:z6MkSpace${index}`;

/**
 * The request id the host's adoption of the catalog entry for the space
 * numbered `index` is sent under, at revision `1`.
 */
const adoptionId = (index: number): string =>
  JSON.stringify(["adoptCatalogRoom", spaceId(index), "1"]);

/** A saved catalog entry for the space numbered `index`, at `revision`. */
const entryFor = (index: number, revision: string) => ({
  space: spaceId(index),
  host: "https://example.com",
  kind: "workspace",
  state: "saved",
  revision,
});

/** How many of the outcomes `requests` holds have no adoption's form. */
const countedIn = (
  requests: Writable<Record<string, ChatRequestOutcome>>,
): number =>
  Object.keys(requests.get() ?? {}).filter((id) =>
    !id.startsWith('["adoptCatalogRoom",')
  ).length;

/** The id of the start numbered `index`. */
const startId = (index: number): string =>
  `start-${String(index).padStart(2, "0")}`;

/** The request ids `starts` holds, in its order. */
const idsOf = (starts: readonly ChatStartOutcome[] | undefined): string[] =>
  (starts ?? []).map((start) => start.requestId);

export default pattern(() => {
  const profile = Writable.of<ChatProfile>({ name: "Tester" });

  // Retention: outcomes dated either side of the period, a pending one, and
  // one undated, as an outcome recorded without a date is.
  const aged = Writable.of<Record<string, ChatRequestOutcome>>({});
  const agedManager = FabriChatManagerCore({
    myProfile: profile,
    sessionProfile: profile,
    sharedSpaceCatalog: Writable.of<SharedSpaceCatalogStorage>({
      entries: {},
      offers: {},
    }),
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests: aged,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  });
  const action_seed_aged = action(() => {
    const now = Date.now();
    aged.set({
      expired: refusedAt(now - RETENTION_MSEC - HOUR_MSEC),
      current: refusedAt(now - RETENTION_MSEC + HOUR_MSEC),
      pending: { status: "pending" },
      undated: { status: "refused", reason: "Seeded." },
    });
  });

  // The count cap: as many outcomes as it allows, a minute apart, the
  // newest a minute old, and beside them outcomes under adoptions' ids, older
  // than all of those: of entries the catalog holds at that revision (one
  // past the retention period), of an entry it holds at another revision,
  // and of a space it doesn't list.
  const capped = Writable.of<Record<string, ChatRequestOutcome>>({});
  const cappedManager = FabriChatManagerCore({
    myProfile: profile,
    sessionProfile: profile,
    sharedSpaceCatalog: Writable.of<SharedSpaceCatalogStorage>({
      entries: {
        [spaceId(0)]: entryFor(0, "1"),
        [spaceId(1)]: entryFor(1, "1"),
        [spaceId(2)]: entryFor(2, "1"),
        [spaceId(3)]: entryFor(3, "2"),
      },
      offers: {},
    }),
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests: capped,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  });
  const action_seed_capped = action(() => {
    const now = Date.now();
    capped.set({
      ...Object.fromEntries(
        Array.from({ length: OUTCOME_COUNT_CAP }, (_, index) => [
          seedId(index),
          refusedAt(now - (index + 1) * 60 * 1000),
        ]),
      ),
      [adoptionId(0)]: refusedAt(now - RETENTION_MSEC + HOUR_MSEC),
      [adoptionId(1)]: refusedAt(now - RETENTION_MSEC + HOUR_MSEC),
      [adoptionId(2)]: refusedAt(now - RETENTION_MSEC - HOUR_MSEC),
      [adoptionId(3)]: refusedAt(now - RETENTION_MSEC + HOUR_MSEC),
      [adoptionId(4)]: refusedAt(now - RETENTION_MSEC + HOUR_MSEC),
    });
  });

  // Starts, each refused without creating a room: one more than a session's
  // `startOutcomes` holds.
  const started = Writable.of<Record<string, ChatRequestOutcome>>({});
  const startManager = FabriChatManagerCore({
    myProfile: profile,
    sessionProfile: profile,
    sharedSpaceCatalog: Writable.of<SharedSpaceCatalogStorage>({
      entries: {},
      offers: {},
    }),
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests: started,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  });
  const action_start_many = action(() => {
    for (let index = 0; index <= START_OUTCOMES_KEPT; index++) {
      startManager.openDirect.send({
        requestId: startId(index),
        counterpart: "not a principal",
      });
    }
  });

  return {
    [TESTS]: [
      { action: action_seed_aged },
      { assertion: assert(() => holds(aged, "expired")) },
      {
        action: agedManager.delivered,
        event: { requestId: "aged-trigger" },
      },
      {
        assertion: assert(() =>
          holds(aged, "aged-trigger") && !holds(aged, "expired") &&
          holds(aged, "current") &&
          holds(aged, "pending")
        ),
      },
      // The undated outcome is dated as of the record that found it, and so
      // ages out a full retention period from then; a pending one is left
      // undated.
      {
        assertion: assert(() =>
          dateOf(aged, "undated") !== undefined &&
          dateOf(aged, "undated") === dateOf(aged, "aged-trigger") &&
          !fieldsOf(aged, "pending").includes("at") &&
          fieldsOf(aged, "pending").includes("status")
        ),
      },
      // An act that is no start shows nothing to the session.
      {
        assertion: assert(() => (agedManager.startOutcomes ?? []).length === 0),
      },

      { action: action_seed_capped },
      {
        assertion: assert(() =>
          countedIn(capped) === OUTCOME_COUNT_CAP &&
          holds(capped, adoptionId(2))
        ),
      },
      {
        action: cappedManager.delivered,
        event: { requestId: "capped-trigger" },
      },
      {
        assertion: assert(() =>
          countedIn(capped) === OUTCOME_COUNT_CAP &&
          holds(capped, "capped-trigger") &&
          !holds(capped, seedId(OUTCOME_COUNT_CAP - 1)) &&
          holds(capped, seedId(OUTCOME_COUNT_CAP - 2)) &&
          holds(capped, seedId(0))
        ),
      },
      // The outcomes marking entries the catalog holds aren't counted against
      // the cap, which would otherwise have discarded them first, but one
      // past the retention period is discarded; those under adoptions' ids
      // that mark no entry the catalog holds are counted, and, oldest,
      // discarded.
      {
        assertion: assert(() =>
          holds(capped, adoptionId(0)) && holds(capped, adoptionId(1)) &&
          !holds(capped, adoptionId(2)) && !holds(capped, adoptionId(3)) &&
          !holds(capped, adoptionId(4))
        ),
      },

      { action: action_start_many },
      {
        assertion: assert(() =>
          idsOf(startManager.startOutcomes).length === START_OUTCOMES_KEPT &&
          idsOf(startManager.startOutcomes)[0] ===
            startId(START_OUTCOMES_KEPT) &&
          idsOf(startManager.startOutcomes)[START_OUTCOMES_KEPT - 1] ===
            startId(1) &&
          !idsOf(startManager.startOutcomes).includes(startId(0)) &&
          holds(started, startId(0))
        ),
      },
      {
        assertion: assert(() =>
          startManager.startOutcomes?.[0]?.outcome.status === "refused" &&
          dateOf(started, startId(START_OUTCOMES_KEPT)) !== undefined
        ),
      },
      // The first start, sent again under its id, is shown its outcome again,
      // and creates nothing.
      {
        action: startManager.openDirect,
        event: { requestId: startId(0), counterpart: "not a principal" },
        trustedUi: startGesture,
      },
      {
        assertion: assert(() =>
          idsOf(startManager.startOutcomes)[0] === startId(0) &&
          idsOf(startManager.startOutcomes).length === START_OUTCOMES_KEPT &&
          startManager.startOutcomes?.[0]?.outcome.status === "refused"
        ),
      },
    ],
  };
});
