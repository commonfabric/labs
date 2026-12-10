/**
 * Self-contained `LunchPoll` ("Where should we eat?") pattern compiled ahead of
 * time by `compilePatternSource()` into a verified `.wasm` `PlanBundle`
 * executed by `PlanBundleRuntime` and `SpaceHost` with zero host vote counting,
 * sorting, or winner-picking wrappers.
 */

import {
  assert,
  bindUiState,
  type CompiledViewRef,
  defineHandler,
  defineRelation,
  defineView,
  defineWishRelation,
  type DslColumnSpec,
  i64ToUtf8,
  isNull,
  NAME,
  pattern,
  scan,
  strGraphemeAt,
  strGraphemeCount,
  strSplitAt,
  strSplitCount,
  strTrim,
  UI,
  uiState,
  utf8ToI64,
  viewCount,
} from "../src/stdlib/pattern-dsl.ts";

declare module "../src/stdlib/pattern-dsl.ts" {
  interface DefineWishRelationSpec<
    Cols extends Record<string, DslColumnSpec>,
  > {
    /** Compile-time CFC §8.17 row-skip policy (`"forbidden"` default). */
    readonly skipPolicy?: "forbidden" | "audited";
  }
}

/** Extracts the projected row record type of a `CompiledViewRef<R>`. */
type ViewRow<V> = V extends CompiledViewRef<infer R> ? R : never;

/** Reviewed `<TrustedSurface>` identifier for `LunchPoll` actions. */
export const LUNCH_POLL_SURFACE = "LunchPollSurface";

/** Reviewed `<TrustedSurface>` action identifier for joining `LunchPoll`. */
export const LUNCH_POLL_JOIN_ACTION = "LunchPollJoin";

/** Reviewed `<TrustedSurface>` action identifier for casting keyed votes. */
export const LUNCH_POLL_CAST_VOTE_ACTION = "LunchPollCastVote";

/**
 * Cross-space `#profile` directory imported read-only from `ProfileHome`'s
 * `profileFaces` view.
 */
export const WishedProfiles = defineWishRelation("wishedProfiles", {
  relationId: 19,
  skipPolicy: "audited",
  spaceAlias: "#profile",
  wishQuery: "#profile",
  viewName: "profileFaces",
  primaryKey: "principalDid",
  columns: {
    profileId: "utf8",
    principalDid: "utf8",
    name: "utf8",
    avatar: "utf8",
    bio: "utf8",
  },
});

/**
 * Space metadata relation storing `"hostDid"` and monotonic sequence counters
 * (`"nextOptSeq"`, `"nextVisitSeq"`, `"nextUserSeq"`).
 */
export const PollMeta = defineRelation("pollMeta", {
  relationId: 20,
  primaryKey: "key",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    key: "utf8",
    value: "utf8",
  },
});

/**
 * Joined poll participants stamped with kernel `authored-by` and
 * `represents-principal` integrity claims.
 */
export const Users = defineRelation("users", {
  relationId: 21,
  primaryKey: "profileDid",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  stampRepresentsCaller: true,
  columns: {
    profileDid: "utf8",
    id: "utf8",
    name: "utf8",
    color: "utf8",
    joinOrder: "i64",
  },
});

/** Candidate lunch spots on the board. */
export const Options = defineRelation("options", {
  relationId: 22,
  primaryKey: "id",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    id: "utf8",
    title: "utf8",
    order: "i64",
    addedByName: "utf8",
  },
});

/**
 * Keyed per-`(profileDid, optionId)` vote tuples (`callerDid + ":" + optionId`)
 * stamped with kernel `authored-by` integrity claims.
 */
export const Votes = defineRelation("votes", {
  relationId: 23,
  primaryKey: "voteKey",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    voteKey: "utf8",
    profileDid: "utf8",
    optionId: "utf8",
    voteType: "utf8",
    castAt: "i64",
  },
});

/** Logged restaurant visits backing "Recently eaten" and "Lunch stats". */
export const History = defineRelation("history", {
  relationId: 24,
  primaryKey: "id",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    id: "utf8",
    optionId: "utf8",
    title: "utf8",
    wentAt: "utf8",
    votesSummary: "utf8",
    seq: "i64",
  },
});

/** Per-visit vote snapshot rows scoped to the visited spot. */
export const HistoryVotes = defineRelation("historyVotes", {
  relationId: 25,
  primaryKey: "id",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    id: "utf8",
    historyId: "utf8",
    title: "utf8",
    voterDid: "utf8",
    voteType: "utf8",
  },
});

/**
 * Helper for civil-day rollover inside `.wasm` `TypedSSA`, which converts
 * `(epochMs, tzOffsetMin)` to `"YYYY-MM-DD"` via Howard Hinnant's
 * `civil_from_days` algorithm.
 */
function formatCivilDayKey(epochMs: number, tzOffsetMin: number): string {
  const shiftedMs = epochMs + tzOffsetMin * 60000;
  const days = shiftedMs >= 0
    ? shiftedMs / 86400000
    : (shiftedMs - 86399999) / 86400000;
  const z = days + 719468;
  const era = (z >= 0 ? z : z - 146096) / 146097;
  const doe = z - era * 146097;
  const yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
  const y = yoe + era * 400;
  const doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
  const mp = (5 * doy + 2) / 153;
  const day = doy - (153 * mp + 2) / 5 + 1;
  const month = mp < 10 ? mp + 3 : mp - 9;
  const year = month <= 2 ? y + 1 : y;
  const monthPad = month < 10 ? "0" + i64ToUtf8(month) : i64ToUtf8(month);
  const dayPad = day < 10 ? "0" + i64ToUtf8(day) : i64ToUtf8(day);
  return i64ToUtf8(year) + "-" + monthPad + "-" + dayPad;
}

/**
 * Helper for `participantsView`, which derives 1- or 2-grapheme initials from
 * `rawName` inside `.wasm`.
 */
function computeInitials(rawName: string): string {
  const clean = strTrim(rawName);
  let out = "?";
  if (clean.length > 0) {
    const segCount = strSplitCount(clean, " ");
    let firstWord = "";
    let lastWord = "";
    let wordCount = 0;
    for (let i = 0; i < segCount; i++) {
      const part = strTrim(strSplitAt(clean, " ", i));
      if (part.length > 0) {
        if (wordCount === 0) {
          firstWord = part;
        }
        lastWord = part;
        wordCount = wordCount + 1;
      }
    }
    if (wordCount >= 2) {
      out = strGraphemeAt(firstWord, 0) + strGraphemeAt(lastWord, 0);
    } else if (wordCount === 1) {
      const second = strGraphemeCount(firstWord) > 1
        ? strGraphemeAt(firstWord, 1)
        : "";
      out = strGraphemeAt(firstWord, 0) + second;
    }
  }
  return out;
}

/**
 * Helper for participant badges, which maps zero-based `order` onto an 8-color
 * warm palette inside `.wasm`.
 */
function paletteColorForOrder(order: number): string {
  const idx = order >= 0 ? order % 8 : 0;
  let color = "#d97706";
  if (idx === 1) {
    color = "#059669";
  } else if (idx === 2) {
    color = "#2563eb";
  } else if (idx === 3) {
    color = "#db2777";
  } else if (idx === 4) {
    color = "#7c3aed";
  } else if (idx === 5) {
    color = "#ea580c";
  } else if (idx === 6) {
    color = "#0d9488";
  } else if (idx === 7) {
    color = "#4f46e5";
  }
  return color;
}

/**
 * Helper for sequence allocation inside `.wasm`, which reads and increments a
 * `1`-based counter in `PollMeta`.
 */
function nextCounter(metaKey: string): number {
  const cur = PollMeta.has(metaKey)
    ? utf8ToI64(PollMeta.get(metaKey).value)
    : 1;
  PollMeta.set(metaKey, {
    key: metaKey,
    value: i64ToUtf8(cur + 1),
  });
  return cur;
}

/**
 * Helper for host-only mutations, which asserts `callerDid` matches
 * `PollMeta.get("hostDid").value`.
 */
function requireHost(callerDid: string): void {
  assert(
    PollMeta.has("hostDid") && PollMeta.get("hostDid").value === callerDid,
    "CFC_INTEGRITY_FLOOR_UNMET",
    "Only the Lunch Poll host can perform this action",
  );
}

/**
 * Helper for `joinPoll` and `castVote`, which registers `callerDid` in `Users`
 * when not yet present and seeds `"hostDid"` on the first join.
 */
function ensureParticipantJoined(callerDid: string): void {
  if (!Users.has(callerDid)) {
    const seq = nextCounter("nextUserSeq");
    const prof = WishedProfiles.get(callerDid);
    const trimmedName = strTrim(prof.name);
    const resolvedName = trimmedName.length > 0 ? trimmedName : callerDid;
    const order = seq - 1;
    Users.set(callerDid, {
      profileDid: callerDid,
      id: "user-" + i64ToUtf8(seq),
      name: resolvedName,
      color: paletteColorForOrder(order),
      joinOrder: order,
    });
  }
  if (!PollMeta.has("hostDid") || PollMeta.get("hostDid").value.length === 0) {
    PollMeta.set("hostDid", {
      key: "hostDid",
      value: callerDid,
    });
  }
}

/**
 * Joined participants enriched live with cross-space `#profile` names, avatars,
 * initials, and host markers.
 */
export const participantsView = defineView(
  "participantsView",
  {
    params: [
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  ({ viewerDid }) =>
    scan(Users)
      .leftJoin(WishedProfiles, "profileDid", "principalDid", {
        rightPrefix: "live",
      })
      .map((u) => {
        const disp = u.liveName.length > 0 ? u.liveName : u.name;
        const hostDid = PollMeta.has("hostDid")
          ? PollMeta.get("hostDid").value
          : "";
        return {
          id: u.id,
          profileDid: u.profileDid,
          name: disp,
          avatar: u.liveAvatar,
          initials: computeInitials(disp),
          color: u.color,
          joinOrder: u.joinOrder,
          isHost: hostDid === u.profileDid,
          isViewer: viewerDid === u.profileDid,
        };
      })
      .topK("joinOrder", "asc", 100),
);

/**
 * Incremental ranked options board ordered by fewest reds, most greens, most
 * yellows, and earliest insertion order for the viewer's local civil day.
 */
export const rankedOptionsView = defineView(
  "rankedOptionsView",
  {
    params: [
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "tzOffsetMin", kind: "i64", systemBinding: "tzOffsetMin" },
    ],
  },
  ({ viewerDid, nowMs, tzOffsetMin }) => {
    const tallies = scan(Votes)
      .filter(
        (v) =>
          formatCivilDayKey(v.castAt, tzOffsetMin) ===
            formatCivilDayKey(nowMs, tzOffsetMin),
      )
      .leftJoin(WishedProfiles, "profileDid", "principalDid", {
        rightPrefix: "live",
      })
      .map((v) => {
        const voterName = v.liveName.length > 0
          ? v.liveName
          : Users.has(v.profileDid)
          ? Users.get(v.profileDid).name
          : v.profileDid;
        const icon = v.voteType === "green"
          ? "🟢"
          : v.voteType === "yellow"
          ? "🟡"
          : "🔴";
        const avatarPart = v.liveAvatar.length > 0 ? v.liveAvatar + " " : "";
        return {
          optionId: v.optionId,
          greenOne: v.voteType === "green" ? 1 : 0,
          yellowOne: v.voteType === "yellow" ? 1 : 0,
          redOne: v.voteType === "red" ? 1 : 0,
          viewerVotePart: v.profileDid === viewerDid ? v.voteType : "",
          voterChip: icon + " " + avatarPart + voterName,
        };
      })
      .aggregate({
        groupBy: ["optionId"],
        measures: [
          { name: "greens", kind: "sum_i64", valueColumn: "greenOne" },
          { name: "yellows", kind: "sum_i64", valueColumn: "yellowOne" },
          { name: "reds", kind: "sum_i64", valueColumn: "redOne" },
          { name: "totalVotes", kind: "count" },
          {
            name: "viewerVote",
            kind: "max_utf8",
            valueColumn: "viewerVotePart",
          },
          {
            name: "voterChips",
            kind: "string_agg",
            valueColumn: "voterChip",
            separator: " · ",
          },
        ],
      });

    return scan(Options)
      .leftJoin(tallies, "id", "optionId")
      .map((row) => {
        const greens = row.greens ?? 0;
        const yellows = row.yellows ?? 0;
        const reds = row.reds ?? 0;
        const totalVotes = row.totalVotes ?? 0;
        const viewerVote = row.viewerVote ?? "";
        const voterChips = row.voterChips ?? "";
        const rankScore = (1000 - reds) * 1000000000 +
          greens * 1000000 +
          yellows * 1000 +
          (1000 - row.order);
        const isHostViewer = PollMeta.has("hostDid") &&
          PollMeta.get("hostDid").value === viewerDid;
        return {
          id: row.id,
          title: row.title,
          order: row.order,
          addedByName: row.addedByName,
          greens,
          yellows,
          reds,
          totalVotes,
          viewerVote,
          voterChips,
          rankScore,
          isHostViewer,
        };
      })
      .topK("rankScore", "desc", 100);
  },
);

/**
 * Current leading lunch spot among options with at least one vote cast today
 * (`0` or `1` row).
 */
export const pollWinnerView = defineView(
  "pollWinnerView",
  {
    params: [
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "tzOffsetMin", kind: "i64", systemBinding: "tzOffsetMin" },
    ],
  },
  ({ viewerDid, nowMs, tzOffsetMin }) => {
    const tallies = scan(Votes)
      .filter(
        (v) =>
          formatCivilDayKey(v.castAt, tzOffsetMin) ===
            formatCivilDayKey(nowMs, tzOffsetMin),
      )
      .leftJoin(WishedProfiles, "profileDid", "principalDid", {
        rightPrefix: "live",
      })
      .map((v) => {
        const voterName = v.liveName.length > 0
          ? v.liveName
          : Users.has(v.profileDid)
          ? Users.get(v.profileDid).name
          : v.profileDid;
        const icon = v.voteType === "green"
          ? "🟢"
          : v.voteType === "yellow"
          ? "🟡"
          : "🔴";
        const avatarPart = v.liveAvatar.length > 0 ? v.liveAvatar + " " : "";
        return {
          optionId: v.optionId,
          greenOne: v.voteType === "green" ? 1 : 0,
          yellowOne: v.voteType === "yellow" ? 1 : 0,
          redOne: v.voteType === "red" ? 1 : 0,
          viewerVotePart: v.profileDid === viewerDid ? v.voteType : "",
          voterChip: icon + " " + avatarPart + voterName,
        };
      })
      .aggregate({
        groupBy: ["optionId"],
        measures: [
          { name: "greens", kind: "sum_i64", valueColumn: "greenOne" },
          { name: "yellows", kind: "sum_i64", valueColumn: "yellowOne" },
          { name: "reds", kind: "sum_i64", valueColumn: "redOne" },
          { name: "totalVotes", kind: "count" },
          {
            name: "viewerVote",
            kind: "max_utf8",
            valueColumn: "viewerVotePart",
          },
          {
            name: "voterChips",
            kind: "string_agg",
            valueColumn: "voterChip",
            separator: " · ",
          },
        ],
      });

    return scan(Options)
      .leftJoin(tallies, "id", "optionId")
      .map((row) => {
        const greens = row.greens ?? 0;
        const yellows = row.yellows ?? 0;
        const reds = row.reds ?? 0;
        const totalVotes = row.totalVotes ?? 0;
        const viewerVote = row.viewerVote ?? "";
        const voterChips = row.voterChips ?? "";
        const rankScore = (1000 - reds) * 1000000000 +
          greens * 1000000 +
          yellows * 1000 +
          (1000 - row.order);
        const isHostViewer = PollMeta.has("hostDid") &&
          PollMeta.get("hostDid").value === viewerDid;
        return {
          id: row.id,
          title: row.title,
          order: row.order,
          addedByName: row.addedByName,
          greens,
          yellows,
          reds,
          totalVotes,
          viewerVote,
          voterChips,
          rankScore,
          isHostViewer,
        };
      })
      .filter((r) => r.totalVotes > 0)
      .topK("rankScore", "desc", 1);
  },
);

/** Recent restaurant visits ordered newest-first. */
export const recentHistoryView = defineView(
  "recentHistoryView",
  {
    params: [
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  ({ viewerDid }) =>
    scan(History)
      .map((h) => ({
        ...h,
        isHostViewer: PollMeta.has("hostDid") &&
          PollMeta.get("hostDid").value === viewerDid,
      }))
      .topK("seq", "desc", 20),
);

/** Per-place aggregate visit counts, vote sums, and last visit date. */
export const lunchStatsView = defineView(
  "lunchStatsView",
  scan(History)
    .leftJoin(
      scan(HistoryVotes)
        .map((hv) => ({
          historyId: hv.historyId,
          g: hv.voteType === "green" ? 1 : 0,
          y: hv.voteType === "yellow" ? 1 : 0,
          r: hv.voteType === "red" ? 1 : 0,
        }))
        .aggregate({
          groupBy: ["historyId"],
          measures: [
            { name: "gSum", kind: "sum_i64", valueColumn: "g" },
            { name: "ySum", kind: "sum_i64", valueColumn: "y" },
            { name: "rSum", kind: "sum_i64", valueColumn: "r" },
          ],
        }),
      "id",
      "historyId",
    )
    .aggregate({
      groupBy: ["title"],
      measures: [
        { name: "visits", kind: "count" },
        { name: "greens", kind: "sum_i64", valueColumn: "gSum" },
        { name: "yellows", kind: "sum_i64", valueColumn: "ySum" },
        { name: "reds", kind: "sum_i64", valueColumn: "rSum" },
        { name: "lastWentAt", kind: "max_utf8", valueColumn: "wentAt" },
      ],
    })
    .topK("visits", "desc", 50),
);

/** Viewer status summary over `PollMeta` (`"hostDid"`). */
export const pollStatusView = defineView(
  "pollStatusView",
  {
    params: [
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "tzOffsetMin", kind: "i64", systemBinding: "tzOffsetMin" },
    ],
  },
  ({ viewerDid, nowMs, tzOffsetMin }) =>
    scan(PollMeta)
      .filter((m) => m.key === "hostDid")
      .map((m) => ({
        key: m.key,
        todayDate: formatCivilDayKey(nowMs, tzOffsetMin),
        hostDid: m.value,
        isJoined: Users.has(viewerDid),
        isAdmin: m.value === viewerDid,
        hasProfile: WishedProfiles.has(viewerDid),
      }))
      .topK("key", "asc", 1),
);

/**
 * Joins `callerDid` into the poll after verifying `<TrustedSurface>`
 * attestation and `#profile` representation in `WishedProfiles`.
 */
export const joinPoll = defineHandler(
  "joinPoll",
  {
    trustedSurface: {
      surfaceId: LUNCH_POLL_SURFACE,
      actionId: LUNCH_POLL_JOIN_ACTION,
    },
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
    ],
    returnType: "utf8",
  },
  ({ callerDid }) => {
    assert(
      WishedProfiles.has(callerDid),
      "CFC_REPRESENTATION_REQUIRED",
      "Create a #profile before joining Lunch Poll",
    );
    ensureParticipantJoined(callerDid);
    return callerDid;
  },
);

/** Transfers host (`IsAdmin`) authority to a participant. */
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
      Users.has(callerDid) || WishedProfiles.has(callerDid),
      "CFC_REPRESENTATION_REQUIRED",
      "Join the poll or create a #profile before claiming host",
    );
    if (!Users.has(callerDid) && WishedProfiles.has(callerDid)) {
      ensureParticipantJoined(callerDid);
    }
    PollMeta.set("hostDid", {
      key: "hostDid",
      value: callerDid,
    });
    return callerDid;
  },
);

/** Host-only handler adding a candidate restaurant option inside `.wasm`. */
export const addOption = defineHandler(
  "addOption",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "title", kind: "utf8" },
      { name: "optionId", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({ callerDid, title, optionId }) => {
    requireHost(callerDid);
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_OPTION_TITLE",
      "Option title cannot be empty",
    );
    const seq = nextCounter("nextOptSeq");
    let resolvedId = "opt-" + i64ToUtf8(seq);
    if (!isNull(optionId)) {
      const trimmedId = strTrim(optionId);
      if (trimmedId.length > 0) {
        resolvedId = trimmedId;
      }
    }
    const addedBy = WishedProfiles.has(callerDid)
      ? WishedProfiles.get(callerDid).name
      : Users.has(callerDid)
      ? Users.get(callerDid).name
      : "Host";
    Options.set(resolvedId, {
      id: resolvedId,
      title: cleanTitle,
      order: seq,
      addedByName: addedBy,
    });
    return resolvedId;
  },
);

/**
 * Host-only handler removing an option and all votes referencing `optionId`
 * inside `.wasm`.
 */
export const removeOption = defineHandler(
  "removeOption",
  {
    maxFuel: 50_000,
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "optionId", kind: "utf8" },
    ],
    returnType: "bool",
  },
  ({ callerDid, optionId }) => {
    requireHost(callerDid);
    if (!Options.has(optionId)) {
      return false;
    }
    Options.delete(optionId);
    const keysNl = Votes.keys("", 2000);
    const count = strSplitCount(keysNl, "\n");
    for (let i = 0; i < count; i++) {
      const vk = strSplitAt(keysNl, "\n", i);
      if (vk.length > 0 && Votes.has(vk)) {
        if (Votes.get(vk).optionId === optionId) {
          Votes.delete(vk);
        }
      }
    }
    return true;
  },
);

/**
 * Keyed `O(1)` vote cast, recast, and same-day same-color toggle clear with
 * anti-spoofing, `#profile` representation, and `authored-by` checks inside
 * `.wasm`.
 */
export const castVote = defineHandler(
  "castVote",
  {
    trustedSurface: {
      surfaceId: LUNCH_POLL_SURFACE,
      actionId: LUNCH_POLL_CAST_VOTE_ACTION,
    },
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "tzOffsetMin", kind: "i64", systemBinding: "tzOffsetMin" },
      { name: "optionId", kind: "utf8" },
      { name: "voteType", kind: "utf8" },
      { name: "claimedVoterDid", kind: "utf8", optional: true },
      { name: "overrideVoteKey", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({
    callerDid,
    nowMs,
    tzOffsetMin,
    optionId,
    voteType,
    claimedVoterDid,
    overrideVoteKey,
  }) => {
    assert(
      voteType === "green" || voteType === "yellow" || voteType === "red",
      "INVALID_VOTE_COLOR",
      "Vote color must be green, yellow, or red",
    );
    if (!isNull(claimedVoterDid)) {
      assert(
        claimedVoterDid === callerDid,
        "CFC_VOTER_SPOOF_DENIED",
        "Principal cannot cast a vote claiming another voter DID",
      );
    }
    assert(
      WishedProfiles.has(callerDid),
      "CFC_REPRESENTATION_REQUIRED",
      "Create a #profile before voting in Lunch Poll",
    );
    ensureParticipantJoined(callerDid);
    assert(
      Options.has(optionId),
      "OPTION_NOT_FOUND",
      "Poll option not found",
    );

    const canonicalKey = callerDid + ":" + optionId;
    let voteKey = canonicalKey;
    if (!isNull(overrideVoteKey)) {
      voteKey = overrideVoteKey;
    }
    assert(
      voteKey === canonicalKey,
      "CFC_VOTE_KEY_MISMATCH",
      "Vote key must match canonical callerDid:optionId",
    );

    if (Votes.has(voteKey)) {
      const prev = Votes.get(voteKey);
      assert(
        Votes.authorOf(voteKey) === callerDid && prev.profileDid === callerDid,
        "CFC_AUTHORSHIP_VIOLATION",
        "Principal cannot mutate a vote authored by another voter",
      );
      if (
        formatCivilDayKey(prev.castAt, tzOffsetMin) ===
          formatCivilDayKey(nowMs, tzOffsetMin) &&
        prev.voteType === voteType
      ) {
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

/** Host-only handler clearing all votes on the board inside `.wasm`. */
export const resetVotes = defineHandler(
  "resetVotes",
  {
    maxFuel: 50_000,
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
    ],
    returnType: "i64",
  },
  ({ callerDid }) => {
    requireHost(callerDid);
    const keysNl = Votes.keys("", 5000);
    const count = strSplitCount(keysNl, "\n");
    let removed = 0;
    for (let i = 0; i < count; i++) {
      const vk = strSplitAt(keysNl, "\n", i);
      if (vk.length > 0) {
        Votes.delete(vk);
        removed = removed + 1;
      }
    }
    return removed;
  },
);

/**
 * Host-only handler recording a completed restaurant visit and snapshotting
 * today's votes for `optionId` into `HistoryVotes` and `History`.
 */
export const logVisit = defineHandler(
  "logVisit",
  {
    maxFuel: 50_000,
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "tzOffsetMin", kind: "i64", systemBinding: "tzOffsetMin" },
      { name: "optionId", kind: "utf8" },
      { name: "wentAt", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({ callerDid, nowMs, tzOffsetMin, optionId, wentAt }) => {
    requireHost(callerDid);
    assert(
      Options.has(optionId),
      "OPTION_NOT_FOUND",
      "Poll option not found",
    );
    const opt = Options.get(optionId);
    const seq = nextCounter("nextVisitSeq");
    const historyId = "visit-" + i64ToUtf8(seq);
    const today = formatCivilDayKey(nowMs, tzOffsetMin);

    let visitDate = today;
    if (!isNull(wentAt)) {
      const trimmedDate = strTrim(wentAt);
      if (trimmedDate.length > 0) {
        visitDate = trimmedDate;
      }
    }

    const keysNl = Votes.keys("", 2000);
    const count = strSplitCount(keysNl, "\n");
    let idx = 0;
    let votesSummary = "";
    for (let i = 0; i < count; i++) {
      const vk = strSplitAt(keysNl, "\n", i);
      if (vk.length > 0 && Votes.has(vk)) {
        const v = Votes.get(vk);
        if (
          v.optionId === optionId &&
          formatCivilDayKey(v.castAt, tzOffsetMin) === today
        ) {
          const hvId = historyId + ":" + i64ToUtf8(idx);
          HistoryVotes.set(hvId, {
            id: hvId,
            historyId,
            title: opt.title,
            voterDid: v.profileDid,
            voteType: v.voteType,
          });
          idx = idx + 1;

          const voterName = WishedProfiles.has(v.profileDid)
            ? WishedProfiles.get(v.profileDid).name
            : Users.has(v.profileDid)
            ? Users.get(v.profileDid).name
            : v.profileDid;
          const icon = v.voteType === "green"
            ? "🟢"
            : v.voteType === "yellow"
            ? "🟡"
            : "🔴";
          const chip = icon + " " + voterName;
          votesSummary = votesSummary.length > 0
            ? votesSummary + " · " + chip
            : chip;
        }
      }
    }
    if (votesSummary.length === 0) {
      votesSummary = "No votes cast";
    }

    History.set(historyId, {
      id: historyId,
      optionId,
      title: opt.title,
      wentAt: visitDate,
      votesSummary,
      seq,
    });
    return historyId;
  },
);

/** Host-only handler removing one `History` visit and its `HistoryVotes` rows. */
export const removeHistoryEntry = defineHandler(
  "removeHistoryEntry",
  {
    maxFuel: 50_000,
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "historyId", kind: "utf8" },
    ],
    returnType: "bool",
  },
  ({ callerDid, historyId }) => {
    requireHost(callerDid);
    History.delete(historyId);
    const hvKeysNl = HistoryVotes.keys(historyId + ":", 500);
    const hvCount = strSplitCount(hvKeysNl, "\n");
    for (let i = 0; i < hvCount; i++) {
      const hvk = strSplitAt(hvKeysNl, "\n", i);
      if (hvk.length > 0) {
        HistoryVotes.delete(hvk);
      }
    }
    return true;
  },
);

/** Host-only handler clearing all `History` and `HistoryVotes` rows. */
export const clearHistory = defineHandler(
  "clearHistory",
  {
    maxFuel: 50_000,
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
    ],
    returnType: "i64",
  },
  ({ callerDid }) => {
    requireHost(callerDid);
    const hKeysNl = History.keys("", 2000);
    const hCount = strSplitCount(hKeysNl, "\n");
    let removed = 0;
    for (let i = 0; i < hCount; i++) {
      const hk = strSplitAt(hKeysNl, "\n", i);
      if (hk.length > 0) {
        History.delete(hk);
        removed = removed + 1;
      }
    }
    const hvKeysNl = HistoryVotes.keys("", 5000);
    const hvCount = strSplitCount(hvKeysNl, "\n");
    for (let j = 0; j < hvCount; j++) {
      const hvk = strSplitAt(hvKeysNl, "\n", j);
      if (hvk.length > 0) {
        HistoryVotes.delete(hvk);
      }
    }
    return removed;
  },
);

/** Default `LunchPoll` pattern module exporting views and Cozy Lunch Poll UI. */
export default pattern(() => {
  return {
    [NAME]: "Where should we eat?",
    [UI]: (
      <div className="cf-screen" data-ui-pattern={LUNCH_POLL_SURFACE}>
        <div className="cf-stack">
          <div className="cf-card">
            <div className="cf-stack">
              <div className="cf-row cf-row-between">
                <h1>🍽️ Where should we eat?</h1>
                <cf-each view={pollStatusView} key="key">
                  {(st: ViewRow<typeof pollStatusView>) => (
                    <span className="cf-pill">
                      Today: {st.todayDate}
                    </span>
                  )}
                </cf-each>
              </div>
              <cf-each
                view={pollWinnerView}
                key="id"
                empty={
                  <div className="cf-banner cf-banner-muted">
                    No votes cast today yet — tap 🟢, 🟡, or 🔴 on any spot
                    below!
                  </div>
                }
              >
                {(w: ViewRow<typeof pollWinnerView>) => (
                  <div className="cf-banner cf-banner-success">
                    <strong>🏆 Today's pick: {w.title}</strong>
                    <span>
                      {" "}
                      — 🟢 {w.greens} · 🟡 {w.yellows} · 🔴 {w.reds}
                    </span>
                  </div>
                )}
              </cf-each>
            </div>
          </div>

          <div className="cf-card">
            <div className="cf-stack">
              <div className="cf-row cf-row-between">
                <h3>Participants ({viewCount(participantsView)})</h3>
                <div className="cf-row">
                  <button
                    type="button"
                    className="cf-btn cf-btn-primary cf-btn-sm"
                    onClick={joinPoll({})}
                  >
                    Join Poll
                  </button>
                  <button
                    type="button"
                    className="cf-btn cf-btn-sm"
                    onClick={claimHost({})}
                  >
                    Claim Host
                  </button>
                </div>
              </div>
              <div className="cf-row">
                <cf-each
                  view={participantsView}
                  key="profileDid"
                  empty={
                    <span className="cf-muted">
                      No participants joined yet — create a #profile and join!
                    </span>
                  }
                >
                  {(p: ViewRow<typeof participantsView>) => (
                    <span className="cf-pill">
                      {p.avatar ? `${p.avatar} ` : `${p.initials} `}
                      {p.name}
                      {p.isHost ? " 👑" : ""}
                    </span>
                  )}
                </cf-each>
              </div>
            </div>
          </div>

          <div className="cf-card">
            <div className="cf-stack">
              <div className="cf-row cf-row-between">
                <h3>Lunch Spots ({viewCount(rankedOptionsView)})</h3>
              </div>
              <cf-each
                view={rankedOptionsView}
                key="id"
                empty={
                  <p className="cf-muted">
                    No lunch spots added yet — the host can add options below.
                  </p>
                }
              >
                {(opt: ViewRow<typeof rankedOptionsView>) => (
                  <div className="cf-card">
                    <div className="cf-stack">
                      <div className="cf-row cf-row-between">
                        <div className="cf-stack">
                          <div className="cf-row">
                            <strong>{opt.title}</strong>
                            <span className="cf-muted">
                              added by {opt.addedByName}
                            </span>
                          </div>
                          {opt.voterChips && (
                            <span className="cf-muted">{opt.voterChips}</span>
                          )}
                        </div>
                        <div className="cf-row">
                          <button
                            type="button"
                            className={opt.viewerVote === "green"
                              ? "cf-btn cf-btn-primary cf-btn-sm"
                              : "cf-btn cf-btn-sm"}
                            onClick={castVote({
                              optionId: opt.id,
                              voteType: "green",
                            })}
                          >
                            🟢 {opt.greens}
                          </button>
                          <button
                            type="button"
                            className={opt.viewerVote === "yellow"
                              ? "cf-btn cf-btn-primary cf-btn-sm"
                              : "cf-btn cf-btn-sm"}
                            onClick={castVote({
                              optionId: opt.id,
                              voteType: "yellow",
                            })}
                          >
                            🟡 {opt.yellows}
                          </button>
                          <button
                            type="button"
                            className={opt.viewerVote === "red"
                              ? "cf-btn cf-btn-primary cf-btn-sm"
                              : "cf-btn cf-btn-sm"}
                            onClick={castVote({
                              optionId: opt.id,
                              voteType: "red",
                            })}
                          >
                            🔴 {opt.reds}
                          </button>
                        </div>
                      </div>
                      {opt.isHostViewer && (
                        <div className="cf-row">
                          <button
                            type="button"
                            className="cf-btn cf-btn-sm"
                            onClick={logVisit({ optionId: opt.id })}
                          >
                            ✓ we went here
                          </button>
                          <button
                            type="button"
                            className="cf-btn cf-btn-sm"
                            onClick={removeOption({ optionId: opt.id })}
                          >
                            remove
                          </button>
                        </div>
                      )}
                    </div>
                  </div>
                )}
              </cf-each>

              <cf-each view={pollStatusView} key="key">
                {(st: ViewRow<typeof pollStatusView>) =>
                  st.isAdmin && (
                    <div className="cf-row">
                      <input
                        className="cf-input"
                        placeholder="Add a lunch spot (e.g. Ramen Nagi)"
                        value={uiState("newOptionTitle")}
                        onChange={bindUiState("newOptionTitle")}
                      />
                      <button
                        type="button"
                        className="cf-btn cf-btn-primary"
                        onClick={addOption(
                          { title: uiState("newOptionTitle") },
                          { clearUiState: ["newOptionTitle"] },
                        )}
                      >
                        Add Spot
                      </button>
                      <button
                        type="button"
                        className="cf-btn"
                        onClick={resetVotes({})}
                      >
                        Reset Votes
                      </button>
                    </div>
                  )}
              </cf-each>
            </div>
          </div>

          <div className="cf-card">
            <div className="cf-stack">
              <div className="cf-row cf-row-between">
                <h3>Recently eaten ({viewCount(recentHistoryView)})</h3>
                <cf-each view={pollStatusView} key="key">
                  {(st: ViewRow<typeof pollStatusView>) =>
                    st.isAdmin && viewCount(recentHistoryView) > 0 && (
                      <button
                        type="button"
                        className="cf-btn cf-btn-sm"
                        onClick={clearHistory({})}
                      >
                        Clear History
                      </button>
                    )}
                </cf-each>
              </div>
              <cf-each
                view={recentHistoryView}
                key="id"
                empty={<p className="cf-muted">No visits logged yet.</p>}
              >
                {(visit: ViewRow<typeof recentHistoryView>) => (
                  <div className="cf-row cf-row-between">
                    <div className="cf-stack">
                      <div className="cf-row">
                        <strong>{visit.title}</strong>
                        <span className="cf-pill">{visit.wentAt}</span>
                      </div>
                      <span className="cf-muted">{visit.votesSummary}</span>
                    </div>
                    {visit.isHostViewer && (
                      <button
                        type="button"
                        className="cf-btn cf-btn-sm"
                        onClick={removeHistoryEntry({ historyId: visit.id })}
                      >
                        remove
                      </button>
                    )}
                  </div>
                )}
              </cf-each>
            </div>
          </div>

          <div className="cf-card">
            <div className="cf-stack">
              <h3>Lunch stats ({viewCount(lunchStatsView)})</h3>
              <cf-each
                view={lunchStatsView}
                key="title"
                empty={
                  <p className="cf-muted">
                    Log a visit to see favorite lunch spot stats!
                  </p>
                }
              >
                {(stat: ViewRow<typeof lunchStatsView>) => (
                  <div className="cf-row cf-row-between">
                    <div className="cf-row">
                      <strong>{stat.title}</strong>
                      <span className="cf-pill">{stat.visits} visits</span>
                    </div>
                    <span className="cf-muted">
                      🟢 {stat.greens} · 🟡 {stat.yellows} · 🔴 {stat.reds}{" "}
                      · last {stat.lastWentAt}
                    </span>
                  </div>
                )}
              </cf-each>
            </div>
          </div>
        </div>
      </div>
    ),
    participantsView,
    rankedOptionsView,
    pollWinnerView,
    recentHistoryView,
    lunchStatsView,
    pollStatusView,
  };
});
