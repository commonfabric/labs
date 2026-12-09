/**
 * Pure untrusted `LunchPoll` ("Where should we eat?") pattern compiled ahead of
 * time by `compilePatternSource()` into a verified `.wasm` `PlanBundle`
 * executed by `PlanBundleRuntime`.
 */

import {
  assert,
  defineHandler,
  defineRelation,
  defineView,
  isNull,
  NAME,
  pattern,
  scan,
  strSplitAt,
  strSplitCount,
  strTrim,
  UI,
  wish,
} from "../src/stdlib/pattern-dsl.ts";

/** Reviewed `<TrustedSurface>` surface identifier for `LunchPoll`. */
export const LUNCH_POLL_SURFACE = "LunchPollBoard";

/** Reviewed `<TrustedSurface>` action identifier for joining `LunchPoll`. */
export const LUNCH_POLL_JOIN_ACTION = "JoinPoll";

/** Reviewed `<TrustedSurface>` action identifier for keyed voting. */
export const LUNCH_POLL_VOTE_ACTION = "CastKeyedVote";

/** Prompt message returned when a viewer without `#profile` tries to join. */
export const JOIN_NEEDS_PROFILE =
  "Join needs a resolved profile — create or pick one first.";

/** Maximum recent restaurant visits displayed in "Recently eaten". */
export const MAX_HISTORY = 8;

/** Candidate restaurant options on the Lunch Poll board. */
export const Options = defineRelation("options", {
  relationId: 20,
  primaryKey: "id",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    id: { kind: "utf8", fieldUid: 200 },
    title: { kind: "utf8", fieldUid: 201 },
    order: { kind: "i64", fieldUid: 202 },
    addedByName: { kind: "utf8", fieldUid: 203 },
  },
});

/**
 * Joined poll participants stamped with kernel `represents-principal` and
 * `authored-by` integrity claims.
 */
export const Users = defineRelation("users", {
  relationId: 21,
  primaryKey: "profileDid",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  stampRepresentsCaller: true,
  columns: {
    profileDid: { kind: "utf8", fieldUid: 210 },
    id: { kind: "utf8", fieldUid: 211 },
    name: { kind: "utf8", fieldUid: 212 },
    color: { kind: "utf8", fieldUid: 213 },
    joinOrder: { kind: "i64", fieldUid: 214 },
  },
});

/**
 * Keyed per-`(profileDid, optionId)` vote tuples stamped with kernel
 * `authored-by` integrity claims.
 */
export const Votes = defineRelation("votes", {
  relationId: 22,
  primaryKey: "voteKey",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    voteKey: { kind: "utf8", fieldUid: 220 },
    profileDid: { kind: "utf8", fieldUid: 221 },
    optionId: { kind: "utf8", fieldUid: 222 },
    voteType: { kind: "utf8", fieldUid: 223 },
    castAt: { kind: "i64", fieldUid: 224 },
  },
});

/** Logged restaurant visits backing "Recently eaten" and "Lunch stats". */
export const History = defineRelation("history", {
  relationId: 23,
  primaryKey: "id",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    id: { kind: "utf8", fieldUid: 230 },
    optionId: { kind: "utf8", fieldUid: 231 },
    title: { kind: "utf8", fieldUid: 232 },
    wentAt: { kind: "utf8", fieldUid: 233 },
    votesJson: { kind: "utf8", fieldUid: 234 },
    seq: { kind: "i64", fieldUid: 235 },
  },
});

/** Space-level metadata relation holding `"hostDid"` for `adminMetaCheck`. */
export const PollMeta = defineRelation("pollMeta", {
  relationId: 24,
  primaryKey: "key",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    key: { kind: "utf8", fieldUid: 240 },
    value: { kind: "utf8", fieldUid: 241 },
  },
});

/** Incremental view over active `Options`. */
export const optionsView = defineView("optionsView", scan(Options), {
  keyLookupColumn: "id",
});

/**
 * Incremental view over joined `Users`, resolving live `#profile` fields from
 * the connected companion profile space.
 */
export const participantsView = defineView("participantsView", scan(Users), {
  keyLookupColumn: "profileDid",
  companionProfileSlots: [
    { didOrCapSlot: 0, targetPrefix: "profile" },
  ],
});

/** Keyed incremental view over `Votes`. */
export const votesView = defineView("votesView", scan(Votes), {
  keyLookupColumn: "voteKey",
});

/** Top-8 incremental view over recent restaurant visits (`MAX_HISTORY`). */
export const recentHistoryView = defineView(
  "recentHistoryView",
  scan(History).topK("seq", "desc", MAX_HISTORY),
);

/** Full incremental view over `History` backing aggregate "Lunch stats". */
export const allHistoryView = defineView("allHistoryView", scan(History), {
  keyLookupColumn: "id",
});

/** Keyed incremental view over `PollMeta`. */
export const metaView = defineView("metaView", scan(PollMeta), {
  keyLookupColumn: "key",
});

/**
 * Joins the caller into the poll after verifying `<TrustedSurface>` attestation
 * and `represents-principal` inside the companion `#profile` space.
 */
export const joinPoll = defineHandler(
  "joinPoll",
  {
    trustedSurface: {
      surfaceId: LUNCH_POLL_SURFACE,
      actionId: LUNCH_POLL_JOIN_ACTION,
    },
    representsCallerCheck: {
      companionProfileSpace: "#profile",
    },
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "participantId", kind: "utf8" },
      { name: "name", kind: "utf8" },
      { name: "color", kind: "utf8" },
      { name: "joinOrder", kind: "i64" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, participantId, name, color, joinOrder }) => {
    if (Users.has(callerDid)) {
      return "already_joined";
    }
    const cleanName = strTrim(name);
    assert(
      cleanName.length > 0,
      "EMPTY_PARTICIPANT_NAME",
      "Participant display name cannot be empty",
    );
    Users.set(callerDid, {
      profileDid: callerDid,
      id: participantId,
      name: cleanName,
      color,
      joinOrder,
    });
    if (!PollMeta.has("hostDid")) {
      PollMeta.set("hostDid", {
        key: "hostDid",
        value: callerDid,
      });
    }
    return "joined";
  },
);

/** Transfers `IsAdmin` host authority to a joined participant. */
export const claimHost = defineHandler(
  "claimHost",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
    ],
    returnType: "utf8",
  },
  ({ callerDid }) => {
    assert(
      Users.has(callerDid),
      "NOT_JOINED",
      "Join the poll before claiming host",
    );
    PollMeta.set("hostDid", {
      key: "hostDid",
      value: callerDid,
    });
    return callerDid;
  },
);

/** Host verb (`IsAdmin` via `adminMetaCheck`): adds a new restaurant option. */
export const addOption = defineHandler(
  "addOption",
  {
    adminMetaCheck: {
      relation: PollMeta,
      metaKey: "hostDid",
      slot: "value",
    },
    requiredIntegFloor: ["IsAdmin"],
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "optionId", kind: "utf8" },
      { name: "title", kind: "utf8" },
      { name: "order", kind: "i64" },
      { name: "addedByName", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, optionId, title, order, addedByName }) => {
    assert(
      Users.has(callerDid),
      "NOT_JOINED",
      "Principal has not joined the poll",
    );
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_OPTION_TITLE",
      "Option title cannot be empty",
    );
    const trimmedBy = strTrim(addedByName);
    const resolvedAddedBy = trimmedBy.length > 0 ? trimmedBy : "Host";
    Options.set(optionId, {
      id: optionId,
      title: cleanTitle,
      order,
      addedByName: resolvedAddedBy,
    });
    return optionId;
  },
);

/**
 * Host verb (`IsAdmin` via `adminMetaCheck`): removes an option and its keyed
 * votes while leaving `History` intact.
 */
export const removeOption = defineHandler(
  "removeOption",
  {
    adminMetaCheck: {
      relation: PollMeta,
      metaKey: "hostDid",
      slot: "value",
    },
    requiredIntegFloor: ["IsAdmin"],
    maxFuel: 50_000,
    params: [
      { name: "optionId", kind: "utf8" },
      { name: "voteKeysNl", kind: "utf8", optional: true },
    ],
    returnType: "bool",
  },
  ({ optionId, voteKeysNl }) => {
    if (!Options.has(optionId)) {
      return false;
    }
    Options.delete(optionId);
    if (!isNull(voteKeysNl)) {
      const count = strSplitCount(voteKeysNl, "\n");
      for (let i = 0; i < count; i++) {
        const vk = strSplitAt(voteKeysNl, "\n", i);
        if (vk.length > 0) {
          Votes.delete(vk);
        }
      }
    }
    return true;
  },
);

/**
 * Keyed single-tuple vote cast, recast, and same-color toggle clear enforcing
 * `claimedVoterDid === callerDid` and `voteKey === canonicalVoteKey` inside
 * `.wasm` `SsaVm`.
 */
export const castVote = defineHandler(
  "castVote",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "claimedVoterDid", kind: "utf8" },
      { name: "voteKey", kind: "utf8" },
      { name: "optionId", kind: "utf8" },
      { name: "voteType", kind: "utf8" },
      { name: "prevVoteType", kind: "utf8", optional: true },
      { name: "prevVoterDid", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({
    callerDid,
    nowMs,
    claimedVoterDid,
    voteKey,
    optionId,
    voteType,
    prevVoteType,
    prevVoterDid,
  }) => {
    const canonicalVoteKey = '["' + callerDid + '","' + optionId + '"]';
    assert(
      claimedVoterDid === callerDid && voteKey === canonicalVoteKey,
      "CFC_AUTHORSHIP_VIOLATION",
      "Principal cannot forge or mutate a vote keyed for another voter",
    );
    assert(
      voteType === "green" || voteType === "yellow" || voteType === "red",
      "INVALID_VOTE_COLOR",
      "Vote color must be green, yellow, or red",
    );
    if (!isNull(prevVoterDid)) {
      assert(
        prevVoterDid === callerDid,
        "CFC_AUTHORSHIP_VIOLATION",
        "Principal cannot overwrite a vote authored by another voter",
      );
    }
    if (!isNull(prevVoteType)) {
      if (prevVoteType === voteType) {
        Votes.delete(voteKey);
        return "cleared";
      }
      Votes.set(voteKey, {
        voteKey,
        profileDid: callerDid,
        optionId,
        voteType,
        castAt: nowMs,
      });
      return "recast";
    }
    Votes.set(voteKey, {
      voteKey,
      profileDid: callerDid,
      optionId,
      voteType,
      castAt: nowMs,
    });
    return "cast";
  },
);

/** Host verb (`IsAdmin` via `adminMetaCheck`): clears a batch of votes. */
export const resetVotes = defineHandler(
  "resetVotes",
  {
    adminMetaCheck: {
      relation: PollMeta,
      metaKey: "hostDid",
      slot: "value",
    },
    requiredIntegFloor: ["IsAdmin"],
    maxFuel: 50_000,
    params: [
      { name: "voteKeysNl", kind: "utf8", optional: true },
    ],
    returnType: "i64",
  },
  ({ voteKeysNl }) => {
    let removed = 0;
    if (!isNull(voteKeysNl)) {
      const count = strSplitCount(voteKeysNl, "\n");
      for (let i = 0; i < count; i++) {
        const vk = strSplitAt(voteKeysNl, "\n", i);
        if (vk.length > 0) {
          Votes.delete(vk);
          removed = removed + 1;
        }
      }
    }
    return removed;
  },
);

/**
 * Host verb (`IsAdmin` via `adminMetaCheck`): logs a completed visit into
 * `History` ("Recently eaten").
 */
export const logVisit = defineHandler(
  "logVisit",
  {
    adminMetaCheck: {
      relation: PollMeta,
      metaKey: "hostDid",
      slot: "value",
    },
    requiredIntegFloor: ["IsAdmin"],
    params: [
      { name: "historyId", kind: "utf8" },
      { name: "optionId", kind: "utf8" },
      { name: "wentAt", kind: "utf8" },
      { name: "votesJson", kind: "utf8" },
      { name: "seq", kind: "i64" },
    ],
    returnType: "utf8",
  },
  ({ historyId, optionId, wentAt, votesJson, seq }) => {
    assert(
      Options.has(optionId),
      "OPTION_NOT_FOUND",
      "Poll option not found",
    );
    const opt = Options.get(optionId);
    History.set(historyId, {
      id: historyId,
      optionId,
      title: opt.title,
      wentAt,
      votesJson,
      seq,
    });
    return opt.title;
  },
);

/** Host verb (`IsAdmin` via `adminMetaCheck`): removes a single visit entry. */
export const removeHistoryEntry = defineHandler(
  "removeHistoryEntry",
  {
    adminMetaCheck: {
      relation: PollMeta,
      metaKey: "hostDid",
      slot: "value",
    },
    requiredIntegFloor: ["IsAdmin"],
    params: [
      { name: "historyId", kind: "utf8" },
    ],
    returnType: "bool",
  },
  ({ historyId }) => {
    if (!History.has(historyId)) {
      return false;
    }
    History.delete(historyId);
    return true;
  },
);

/** Host verb (`IsAdmin` via `adminMetaCheck`): clears all visit history. */
export const clearHistory = defineHandler(
  "clearHistory",
  {
    adminMetaCheck: {
      relation: PollMeta,
      metaKey: "hostDid",
      slot: "value",
    },
    requiredIntegFloor: ["IsAdmin"],
    maxFuel: 50_000,
    params: [
      { name: "historyIdsNl", kind: "utf8", optional: true },
    ],
    returnType: "i64",
  },
  ({ historyIdsNl }) => {
    let removed = 0;
    if (!isNull(historyIdsNl)) {
      const count = strSplitCount(historyIdsNl, "\n");
      for (let i = 0; i < count; i++) {
        const hid = strSplitAt(historyIdsNl, "\n", i);
        if (hid.length > 0) {
          History.delete(hid);
          removed = removed + 1;
        }
      }
    }
    return removed;
  },
);

/** Default `LunchPoll` pattern module exporting reviewed UI and companion edges. */
export default pattern(() => {
  const profileWish = wish({ query: "#profile" });
  const nowClock = wish({ query: "#now/300" });

  return {
    [NAME]: "Where should we eat?",
    [UI]: (
      <cf-theme>
        <cf-screen
          data-ui-pattern={LUNCH_POLL_SURFACE}
          data-ui-action={LUNCH_POLL_JOIN_ACTION}
        >
          <h1>Where should we eat?</h1>
          <cf-profile-badge variant="full" />
          <cf-input placeholder="Add restaurant option" />
          <cf-button data-ui-action={LUNCH_POLL_JOIN_ACTION}>
            Join Poll
          </cf-button>
          <cf-button data-ui-action={LUNCH_POLL_VOTE_ACTION}>
            Cast Vote
          </cf-button>
        </cf-screen>
      </cf-theme>
    ),
    profileWish,
    nowClock,
    optionsView,
    participantsView,
    votesView,
    recentHistoryView,
    allHistoryView,
    metaView,
  };
});
