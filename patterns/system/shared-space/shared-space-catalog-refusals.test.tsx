import {
  action,
  assert,
  handler,
  pattern,
  TESTS,
  Writable,
} from "commonfabric";

import {
  changeSharedSpaceMembershipIn,
  isSharedSpaceCatalog,
  markSharedSpaceDeletedIn,
  markSharedSpaceNoticeIn,
  registerSharedSpaceIn,
  removeSharedSpaceIn,
  retitleSharedSpaceIn,
  type SharedSpaceCatalogStorage,
  type SharedSpaceProfileStorage,
} from "./shared-space-catalog.ts";

const ROOM = "did:key:refusals-room";
const DELETED = "did:key:refusals-deleted";
const MIXED = "did:key:refusals-mixed";
const EXHAUSTED = "did:key:refusals-exhausted";
const PROFILE = "did:key:refusals-profile";
const SENDER = "did:key:refusals-sender";
const HOST = "https://room.example";
// A 272-digit generation plus the 48-character event suffix fills the bound,
// so no next revision fits.
const EXHAUSTED_REVISION =
  "99999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999:evk:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
/** Which catalog operation an attempt runs. */
type Operation =
  | "register"
  | "choose"
  | "mark"
  | "retitle"
  | "remove"
  | "notice";

/** What one attempt returned, or the message of what it threw. */
interface Outcome {
  status?: string;
  reason?: string;
  error?: string;
}

/**
 * Runs one catalog operation from a handler, as Home's handlers do, and
 * records under `label` what it returned or the message of what it threw.
 * `input` is
 * whatever the caller sent, well formed or not, since what is under test is
 * how each operation refuses what it cannot accept. `broken` runs it against
 * a catalog that holds a malformed entry, `stored` against one holding a
 * receipt whose key is longer in code units than in code points, and
 * `profiles` hands a
 * registration a recorder whose records are malformed.
 */
const attempt = handler<
  {
    label: string;
    op: Operation;
    // deno-lint-ignore no-explicit-any
    input: any;
    broken?: boolean;
    stored?: boolean;
    profiles?: boolean;
  },
  {
    catalog: Writable<SharedSpaceCatalogStorage>;
    malformed: Writable<SharedSpaceCatalogStorage>;
    storedCatalog: Writable<SharedSpaceCatalogStorage>;
    records: Writable<SharedSpaceProfileStorage>;
    outcomes: Writable<Record<string, Outcome>>;
  }
>(({ label, op, input, broken, stored, profiles }, {
  catalog,
  malformed,
  storedCatalog,
  records,
  outcomes,
}) => {
  const target = broken ? malformed : stored ? storedCatalog : catalog;
  try {
    if (op === "notice") {
      markSharedSpaceNoticeIn(target, input);
      outcomes.key(label).set({ status: "marked" });
      return;
    }
    const result = op === "register"
      ? registerSharedSpaceIn(
        target,
        input,
        profiles ? { records, standing: () => "live" } : undefined,
      )
      : op === "choose"
      ? changeSharedSpaceMembershipIn(target, input)
      : op === "mark"
      ? markSharedSpaceDeletedIn(target, input)
      : op === "retitle"
      ? retitleSharedSpaceIn(target, input)
      : removeSharedSpaceIn(target, input);
    outcomes.key(label).set(
      "reason" in result
        ? { status: result.status, reason: result.reason }
        : { status: result.status },
    );
  } catch (error) {
    outcomes.key(label).set({
      error: error instanceof Error ? error.message : String(error),
    });
  }
});

/** What the attempt labeled `label` recorded, if it ran. */
const outcomeOf = (
  outcomes: Writable<Record<string, Outcome>>,
  label: string,
): Outcome | undefined => outcomes.get()[label];

export default pattern(() => {
  // Offer IDs well within their own 320-character bound, each control character
  // of which escapes to six characters in the key `[SENDER, id]` makes. The
  // first makes a key of 1,024 code points, the most a receipt or notice mark
  // is filed under, and the second one of 1,025.
  const idAtKeyBound = "\u0001".repeat(165) + "abcd";
  const idPastKeyBound = "\u0001".repeat(165) + "abcde";
  // An ID whose key is 1,026 UTF-16 code units but 978 code points, since each
  // emoji is two units, so it is within the bound, which counts code points as
  // storage does.
  const idWideKey = "\u0001".repeat(150) +
    "\u{1F600}".repeat(48);

  const catalog = new Writable<SharedSpaceCatalogStorage>({
    entries: {
      [ROOM]: {
        space: ROOM,
        host: HOST,
        kind: "loom",
        state: "saved",
        revision: "1:room",
      },
      // A state this writer does not understand, which a membership choice
      // and a deletion mark both leave alone.
      [DELETED]: {
        space: DELETED,
        host: HOST,
        kind: "loom",
        state: "deleted",
        revision: "2:deleted",
      },
      // A last action that disagrees with the entry's state.
      [MIXED]: {
        space: MIXED,
        host: HOST,
        kind: "loom",
        state: "saved",
        revision: "2:mixed",
        lastAction: {
          id: "old",
          expectedRevision: "1:mixed",
          state: "archived",
        },
      },
      // A revision whose next one would not fit.
      [EXHAUSTED]: {
        space: EXHAUSTED,
        host: HOST,
        kind: "loom",
        state: "saved",
        revision: EXHAUSTED_REVISION,
      },
    },
    offers: {},
  });
  // A stored host that is not a bare origin makes the whole catalog invalid.
  const malformed = new Writable<SharedSpaceCatalogStorage>({
    entries: {
      [ROOM]: {
        space: ROOM,
        host: "ftp://room.example",
        kind: "loom",
        state: "saved",
        revision: "1:room",
      },
    },
    offers: {},
  });
  const stored = new Writable<SharedSpaceCatalogStorage>({
    entries: {
      [ROOM]: {
        space: ROOM,
        host: HOST,
        kind: "loom",
        state: "saved",
        revision: "1:room",
      },
    },
    offers: {
      [JSON.stringify([SENDER, idWideKey])]: {
        from: SENDER,
        id: idWideKey,
        space: ROOM,
        host: HOST,
        kind: "loom",
      },
    },
  });
  // Records keyed by space are an object; a list is not.
  const records = new Writable<SharedSpaceProfileStorage>([]);
  const outcomes = new Writable<Record<string, Outcome>>({});
  const run = attempt({
    catalog,
    malformed,
    storedCatalog: stored,
    records,
    outcomes,
  });

  const registration = { space: ROOM, host: HOST, kind: "loom" };
  const notAnOffer = "not an offer";

  const action_register_refusals = action(() => {
    run.send({
      label: "offer-without-sender",
      op: "register",
      input: { ...registration, offer: { from: "not-a-did", id: "x" } },
    });
    run.send({
      label: "offer-not-object",
      op: "register",
      input: { ...registration, offer: notAnOffer },
    });
    run.send({
      label: "host-not-http",
      op: "register",
      input: { ...registration, host: "ftp://room.example" },
    });
    run.send({
      label: "host-unparsable",
      op: "register",
      input: { ...registration, host: "http://[room" },
    });
    run.send({
      label: "catalog-malformed",
      op: "register",
      input: registration,
      broken: true,
    });
    run.send({
      label: "profile-records-malformed",
      op: "register",
      input: { ...registration, profile: PROFILE },
      profiles: true,
    });
  });
  const assert_register_refusals = assert(() =>
    outcomeOf(outcomes, "offer-without-sender")?.error ===
      "Catalog offer requires a sender DID and stable ID." &&
    outcomeOf(outcomes, "offer-not-object")?.error ===
      "Invalid shared-space offer identity." &&
    outcomeOf(outcomes, "host-not-http")?.error ===
      "Space host must contain only an HTTP or HTTPS origin." &&
    outcomeOf(outcomes, "host-unparsable")?.error ===
      "Invalid space host URL." &&
    outcomeOf(outcomes, "catalog-malformed")?.error ===
      "The shared-space catalog is unavailable or malformed." &&
    outcomeOf(outcomes, "profile-records-malformed")?.error ===
      "The records of the profile acting in each social space are " +
        "unavailable or malformed."
  );

  const action_choice_refusals = action(() => {
    run.send({
      label: "choice-invalid",
      op: "choose",
      input: {
        space: "not-a-did",
        id: "a",
        expectedRevision: "1:room",
        state: "archived",
      },
    });
    run.send({
      label: "choice-unsupported",
      op: "choose",
      input: {
        space: DELETED,
        id: "b",
        expectedRevision: "2:deleted",
        state: "saved",
      },
    });
    run.send({
      label: "choice-mixed",
      op: "choose",
      input: {
        space: MIXED,
        id: "c",
        expectedRevision: "2:mixed",
        state: "archived",
      },
    });
  });
  const assert_choice_refusals = assert(() => {
    const invalid = outcomeOf(outcomes, "choice-invalid");
    const unsupported = outcomeOf(outcomes, "choice-unsupported");
    const mixed = outcomeOf(outcomes, "choice-mixed");
    return invalid?.error === "Invalid shared-space membership action." &&
      unsupported?.status === "conflict" &&
      unsupported.reason === "unsupported-state" &&
      mixed?.status === "conflict" && mixed.reason === "action";
  });

  const action_other_refusals = action(() => {
    run.send({
      label: "mark-invalid",
      op: "mark",
      input: { space: "not-a-did", expectedRevision: "1:room" },
    });
    run.send({
      label: "mark-deleted",
      op: "mark",
      input: { space: DELETED, expectedRevision: "2:deleted" },
    });
    // A mark the catalog could not record is refused before the server is
    // asked whether the space is deleted, while one it could record is
    // refused because the server does not say so.
    run.send({
      label: "mark-exhausted",
      op: "mark",
      input: { space: EXHAUSTED, expectedRevision: EXHAUSTED_REVISION },
    });
    run.send({
      label: "mark-live",
      op: "mark",
      input: { space: ROOM, expectedRevision: "1:room" },
    });
    run.send({
      label: "retitle-invalid",
      op: "retitle",
      input: { space: "not-a-did", title: "Room" },
    });
    run.send({
      label: "removal-invalid",
      op: "remove",
      input: { space: ROOM, expectedRevision: "" },
    });
  });
  const assert_other_refusals = assert(() => {
    const invalidMark = outcomeOf(outcomes, "mark-invalid");
    const deletedMark = outcomeOf(outcomes, "mark-deleted");
    const exhaustedMark = outcomeOf(outcomes, "mark-exhausted");
    const liveMark = outcomeOf(outcomes, "mark-live");
    const invalidRetitle = outcomeOf(outcomes, "retitle-invalid");
    const invalidRemoval = outcomeOf(outcomes, "removal-invalid");
    return invalidMark?.error === "Invalid shared-space deletion mark." &&
      deletedMark?.status === "conflict" &&
      deletedMark.reason === "unsupported-state" &&
      exhaustedMark?.status === "conflict" &&
      exhaustedMark.reason === "unsupported-revision" &&
      liveMark?.status === "conflict" &&
      liveMark.reason === "not-deleted" &&
      invalidRetitle?.error === "Invalid shared-space retitle." &&
      invalidRemoval?.error === "Invalid shared-space removal.";
  });

  // A notice mark with a negative `sharedAt` is refused, while a well-formed
  // one is recorded.
  const action_notice_marks = action(() => {
    run.send({
      label: "notice-invalid",
      op: "notice",
      input: { from: SENDER, id: "refused", sharedAt: -1 },
    });
    run.send({
      label: "notice-valid",
      op: "notice",
      input: { from: SENDER, id: "accepted", sharedAt: 5 },
    });
  });
  const assert_notice_marks = assert(() => {
    const notices = catalog.get().notices ?? {};
    return outcomeOf(outcomes, "notice-invalid")?.error ===
        "Invalid shared-space notice mark." &&
      outcomeOf(outcomes, "notice-valid")?.status === "marked" &&
      notices[JSON.stringify([SENDER, "accepted"])] === 5 &&
      Object.keys(notices).length === 1;
  });

  // A registration or a notice mark whose key has more code points than the
  // bound is refused before anything is written, and one whose key is at it,
  // or within it in code points while past it in code units, is filed.
  const action_offer_key_bound = action(() => {
    run.send({
      label: "offer-key-past-bound",
      op: "register",
      input: {
        ...registration,
        offer: { from: SENDER, id: idPastKeyBound },
      },
    });
    run.send({
      label: "offer-key-at-bound",
      op: "register",
      input: { ...registration, offer: { from: SENDER, id: idAtKeyBound } },
    });
    run.send({
      label: "notice-key-past-bound",
      op: "notice",
      input: { from: SENDER, id: idPastKeyBound, sharedAt: 7 },
    });
    run.send({
      label: "notice-key-at-bound",
      op: "notice",
      input: { from: SENDER, id: idAtKeyBound, sharedAt: 7 },
    });
    run.send({
      label: "offer-key-wide",
      op: "register",
      input: { ...registration, offer: { from: SENDER, id: idWideKey } },
    });
    run.send({
      label: "notice-key-wide",
      op: "notice",
      input: { from: SENDER, id: idWideKey, sharedAt: 7 },
    });
  });
  const assert_offer_key_bound = assert(() => {
    const atBound = JSON.stringify([SENDER, idAtKeyBound]);
    const pastBound = JSON.stringify([SENDER, idPastKeyBound]);
    const wide = JSON.stringify([SENDER, idWideKey]);
    const { offers, notices } = catalog.get();
    return [...atBound].length === 1024 && [...pastBound].length === 1025 &&
      wide.length === 1026 && [...wide].length === 978 &&
      outcomeOf(outcomes, "offer-key-past-bound")?.error ===
        "Catalog offer requires a sender DID and stable ID." &&
      outcomeOf(outcomes, "offer-key-at-bound")?.status === "existing" &&
      outcomeOf(outcomes, "notice-key-past-bound")?.error ===
        "Invalid shared-space notice mark." &&
      outcomeOf(outcomes, "notice-key-at-bound")?.status === "marked" &&
      outcomeOf(outcomes, "offer-key-wide")?.status === "existing" &&
      outcomeOf(outcomes, "notice-key-wide")?.status === "marked" &&
      offers[atBound]?.id === idAtKeyBound && offers[wide]?.id === idWideKey &&
      Object.keys(offers).length === 2 &&
      notices?.[atBound] === 7 && notices?.[wide] === 7 &&
      notices?.[pastBound] === undefined;
  });

  // A stored receipt whose key is longer in code units than in code points
  // reads, and its offer registered again is found there.
  const action_replay_stored_wide_key = action(() => {
    run.send({
      label: "offer-key-wide-replayed",
      op: "register",
      input: {
        ...registration,
        offer: { from: SENDER, id: idWideKey },
      },
      stored: true,
    });
  });
  const assert_stored_wide_key = assert(() => {
    const key = JSON.stringify([SENDER, idWideKey]);
    return key.length === 1026 && [...key].length === 978 &&
      isSharedSpaceCatalog(stored.get()) &&
      stored.get().offers[key]?.id === idWideKey &&
      outcomeOf(outcomes, "offer-key-wide-replayed")?.status ===
        "existing";
  });

  // None of the refusals wrote anything.
  const assert_catalog_unchanged = assert(() => {
    const entries = catalog.get().entries;
    return Object.keys(entries).length === 4 &&
      entries[ROOM]?.state === "saved" &&
      entries[ROOM]?.revision === "1:room" &&
      entries[DELETED]?.state === "deleted" &&
      entries[MIXED]?.revision === "2:mixed" &&
      entries[EXHAUSTED]?.state === "saved" &&
      entries[EXHAUSTED]?.revision === EXHAUSTED_REVISION &&
      Object.keys(catalog.get().offers).length === 0;
  });

  return {
    [TESTS]: [
      { action: action_register_refusals },
      { assertion: assert_register_refusals },
      { action: action_choice_refusals },
      { assertion: assert_choice_refusals },
      { action: action_other_refusals },
      { assertion: assert_other_refusals },
      { assertion: assert_catalog_unchanged },
      { action: action_notice_marks },
      { assertion: assert_notice_marks },
      { action: action_offer_key_bound },
      { assertion: assert_offer_key_bound },
      { action: action_replay_stored_wide_key },
      { assertion: assert_stored_wide_key },
    ],
  };
});
