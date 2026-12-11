/**
 * Self-contained `LunchPoll` ("Where should we eat?") pattern compiled ahead of
 * time by `compilePatternSource()` into a verified `.wasm` `PlanBundle`
 * executed by `PlanBundleRuntime` and `SpaceHost` with zero host vote counting,
 * sorting, or winner-picking wrappers.
 */

import {
  assert,
  bindUiState,
  capHandleId,
  type CompiledViewRef,
  defineHandler,
  defineRelation,
  defineView,
  defineWishRelation,
  type DslColumnSpec,
  i64ToUtf8,
  isNull,
  mintCap,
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

/** Candidate lunch spots on the board keyed by opaque `of:fid1:...` entity IDs. */
export const Options = defineRelation("options", {
  relationId: 22,
  primaryKey: "id",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    id: "utf8",
    title: "utf8",
    order: "i64",
    addedByDid: "utf8",
    addedByName: "utf8",
  },
});

/**
 * Keyed per-`(profileDid, optionId)` vote tuples
 * (`i64ToUtf8(callerDid.length) + ":" + callerDid + ":" + optionId`) stamped
 * with kernel `authored-by` integrity claims.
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

/** Per-visit vote snapshot rows scoped to the visited spot's `optionId`. */
export const HistoryVotes = defineRelation("historyVotes", {
  relationId: 25,
  primaryKey: "id",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    id: "utf8",
    historyId: "utf8",
    optionId: "utf8",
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
 * Helper for `castVote()`, which builds an injective length-prefixed primary
 * key `<didLen>:<voterDid>:<optionId>` immune to `:` separator collisions.
 */
function makeCanonicalVoteKey(voterDid: string, optionId: string): string {
  return i64ToUtf8(voterDid.length) + ":" + voterDid + ":" + optionId;
}

/**
 * Helper for `removeOption()` and `logVisit()`, which checks whether `voteKey`
 * targets `targetOptionId` without loading tuples for non-matching options.
 */
function voteKeyMatchesOption(
  voteKey: string,
  targetOptionId: string,
): boolean {
  let matched = false;
  if (voteKey.includes(targetOptionId)) {
    const colonIdx = voteKey.indexOf(":");
    if (colonIdx > 0) {
      const didLen = utf8ToI64(voteKey.slice(0, colonIdx));
      if (didLen > 0) {
        const sepIdx = colonIdx + 1 + didLen;
        if (
          voteKey.slice(sepIdx, sepIdx + 1) === ":" &&
          voteKey.slice(sepIdx + 1) === targetOptionId
        ) {
          matched = true;
        }
      } else if (Votes.has(voteKey)) {
        const legacyRow = Votes.get(voteKey);
        if (legacyRow.optionId === targetOptionId) {
          matched = true;
        }
      }
    }
  }
  return matched;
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
      .leftJoin(WishedProfiles, "addedByDid", "principalDid", {
        rightPrefix: "adder",
      })
      .leftJoin(tallies, "id", "optionId")
      .map((row) => {
        const greens = row.greens ?? 0;
        const yellows = row.yellows ?? 0;
        const reds = row.reds ?? 0;
        const totalVotes = row.totalVotes ?? 0;
        const viewerVote = row.viewerVote ?? "";
        const voterChips = row.voterChips ?? "";
        const addedByName = row.adderName.length > 0
          ? row.adderName
          : row.addedByName;
        const clampedOrder = row.order < 0 ? 0 : row.order;
        const orderTie = clampedOrder < 999 ? 999 - clampedOrder : 0;
        const rankScore = (1000 - reds) * 1000000000 +
          greens * 1000000 +
          yellows * 1000 +
          orderTie;
        const isHostViewer = PollMeta.has("hostDid") &&
          PollMeta.get("hostDid").value === viewerDid;
        return {
          id: row.id,
          title: row.title,
          order: row.order,
          addedByName,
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
 * Interactive options board ordered stably by insertion `order` so cards do not
 * jump under the viewer's pointer as votes change.
 */
export const optionsListView = defineView(
  "optionsListView",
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
      .leftJoin(WishedProfiles, "addedByDid", "principalDid", {
        rightPrefix: "adder",
      })
      .leftJoin(tallies, "id", "optionId")
      .map((row) => {
        const greens = row.greens ?? 0;
        const yellows = row.yellows ?? 0;
        const reds = row.reds ?? 0;
        const totalVotes = row.totalVotes ?? 0;
        const viewerVote = row.viewerVote ?? "";
        const voterChips = row.voterChips ?? "";
        const addedByName = row.adderName.length > 0
          ? row.adderName
          : row.addedByName;
        const clampedOrder = row.order < 0 ? 0 : row.order;
        const orderTie = clampedOrder < 999 ? 999 - clampedOrder : 0;
        const rankScore = (1000 - reds) * 1000000000 +
          greens * 1000000 +
          yellows * 1000 +
          orderTie;
        const isHostViewer = PollMeta.has("hostDid") &&
          PollMeta.get("hostDid").value === viewerDid;
        return {
          id: row.id,
          title: row.title,
          order: row.order,
          addedByName,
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
      .topK("order", "asc", 100);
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
      .leftJoin(WishedProfiles, "addedByDid", "principalDid", {
        rightPrefix: "adder",
      })
      .leftJoin(tallies, "id", "optionId")
      .map((row) => {
        const greens = row.greens ?? 0;
        const yellows = row.yellows ?? 0;
        const reds = row.reds ?? 0;
        const totalVotes = row.totalVotes ?? 0;
        const viewerVote = row.viewerVote ?? "";
        const voterChips = row.voterChips ?? "";
        const addedByName = row.adderName.length > 0
          ? row.adderName
          : row.addedByName;
        const clampedOrder = row.order < 0 ? 0 : row.order;
        const orderTie = clampedOrder < 999 ? 999 - clampedOrder : 0;
        const rankScore = (1000 - reds) * 1000000000 +
          greens * 1000000 +
          yellows * 1000 +
          orderTie;
        const isHostViewer = PollMeta.has("hostDid") &&
          PollMeta.get("hostDid").value === viewerDid;
        return {
          id: row.id,
          title: row.title,
          order: row.order,
          addedByName,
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

/** Per-option aggregate visit counts, vote sums, and last visit date. */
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
      groupBy: ["optionId"],
      measures: [
        { name: "title", kind: "max_utf8", valueColumn: "title" },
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
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "title", kind: "utf8" },
      { name: "optionId", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({ callerDid, spaceDid, title, optionId }) => {
    requireHost(callerDid);
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_OPTION_TITLE",
      "Option title cannot be empty",
    );
    const seq = nextCounter("nextOptSeq");
    let resolvedId = capHandleId(mintCap(spaceDid, "lunch-option", "read"));
    if (!isNull(optionId)) {
      const trimmedId = strTrim(optionId);
      if (trimmedId.length > 0) {
        resolvedId = trimmedId;
      }
    }
    assert(
      !Options.has(resolvedId),
      "DUPLICATE_OPTION_ID",
      "Poll option ID already exists",
    );
    const addedBy = WishedProfiles.has(callerDid)
      ? WishedProfiles.get(callerDid).name
      : Users.has(callerDid)
      ? Users.get(callerDid).name
      : "Host";
    Options.set(resolvedId, {
      id: resolvedId,
      title: cleanTitle,
      order: seq,
      addedByDid: callerDid,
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
    const optionSuffix = ":" + optionId;
    let totalDeleted = 0;
    for (let pass = 0; pass < 8; pass++) {
      const prevDeleted = totalDeleted;
      let keysNl = "";
      if (pass === 0) {
        keysNl = Votes.keys("", 500);
      } else if (pass === 1) {
        keysNl = Votes.keys("", 1000);
      } else if (pass === 2) {
        keysNl = Votes.keys("", 1500);
      } else if (pass === 3) {
        keysNl = Votes.keys("", 2000);
      } else if (pass === 4) {
        keysNl = Votes.keys("", 2500);
      } else if (pass === 5) {
        keysNl = Votes.keys("", 3000);
      } else if (pass === 6) {
        keysNl = Votes.keys("", 3500);
      } else {
        keysNl = Votes.keys("", 4000);
      }
      if (keysNl.length === 0) {
        break;
      }
      const count = strSplitCount(keysNl, "\n");
      const startIdx = pass * 500 - prevDeleted;
      if (count <= startIdx) {
        break;
      }
      let remaining = keysNl;
      for (let m = 0; m < 500; m++) {
        const pos = remaining.indexOf(optionSuffix);
        if (pos < 0) {
          break;
        }
        const prefixBeforePos = remaining.slice(0, pos);
        const segs = strSplitCount(prefixBeforePos, "\n");
        const lineHead = strSplitAt(prefixBeforePos, "\n", segs - 1);
        const tail = remaining.slice(pos);
        const nlAfter = tail.indexOf("\n");
        let lineFromPos = tail;
        if (nlAfter >= 0) {
          lineFromPos = tail.slice(0, nlAfter);
          remaining = tail.slice(nlAfter + 1);
        } else {
          remaining = "";
        }
        const vk = lineHead + lineFromPos;
        if (voteKeyMatchesOption(vk, optionId)) {
          Votes.delete(vk);
          totalDeleted = totalDeleted + 1;
        }
        if (remaining.length === 0) {
          break;
        }
      }
      if (count - startIdx < 500) {
        break;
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

    const canonicalKey = makeCanonicalVoteKey(callerDid, optionId);
    let voteKey = canonicalKey;
    if (!isNull(overrideVoteKey)) {
      voteKey = overrideVoteKey;
    }
    assert(
      voteKey === canonicalKey,
      "CFC_VOTE_KEY_MISMATCH",
      "Vote key must match canonical length-prefixed callerDid:optionId",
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
    let removed = 0;
    for (let pass = 0; pass < 8; pass++) {
      let keysNl = "";
      if (pass === 0) {
        keysNl = Votes.keys("", 500);
      } else if (pass === 1) {
        keysNl = Votes.keys("", 1000);
      } else if (pass === 2) {
        keysNl = Votes.keys("", 1500);
      } else if (pass === 3) {
        keysNl = Votes.keys("", 2000);
      } else if (pass === 4) {
        keysNl = Votes.keys("", 2500);
      } else if (pass === 5) {
        keysNl = Votes.keys("", 3000);
      } else if (pass === 6) {
        keysNl = Votes.keys("", 3500);
      } else {
        keysNl = Votes.keys("", 4000);
      }
      if (keysNl.length === 0) {
        break;
      }
      const count = strSplitCount(keysNl, "\n");
      const endIdx = count < 500 ? count : 500;
      const fullEnd = endIdx - (endIdx % 4);
      for (let i = 0; i < fullEnd; i = i + 4) {
        Votes.delete(strSplitAt(keysNl, "\n", i));
        Votes.delete(strSplitAt(keysNl, "\n", i + 1));
        Votes.delete(strSplitAt(keysNl, "\n", i + 2));
        Votes.delete(strSplitAt(keysNl, "\n", i + 3));
      }
      for (let r = fullEnd; r < endIdx; r++) {
        Votes.delete(strSplitAt(keysNl, "\n", r));
      }
      removed = removed + endIdx;
      if (count < 500) {
        break;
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
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "tzOffsetMin", kind: "i64", systemBinding: "tzOffsetMin" },
      { name: "optionId", kind: "utf8" },
      { name: "wentAt", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({ callerDid, spaceDid, nowMs, tzOffsetMin, optionId, wentAt }) => {
    requireHost(callerDid);
    assert(
      Options.has(optionId),
      "OPTION_NOT_FOUND",
      "Poll option not found",
    );
    const opt = Options.get(optionId);
    const seq = nextCounter("nextVisitSeq");
    const historyId = capHandleId(mintCap(spaceDid, "lunch-visit", "read"));
    const today = formatCivilDayKey(nowMs, tzOffsetMin);

    let visitDate = today;
    if (!isNull(wentAt)) {
      const trimmedDate = strTrim(wentAt);
      if (trimmedDate.length > 0) {
        visitDate = trimmedDate;
      }
    }

    const optionSuffix = ":" + optionId;
    let idx = 0;
    let votesSummary = "";
    let prevCount = 0;
    for (let pass = 0; pass < 8; pass++) {
      let keysNl = "";
      if (pass === 0) {
        keysNl = Votes.keys("", 500);
      } else if (pass === 1) {
        keysNl = Votes.keys("", 1000);
      } else if (pass === 2) {
        keysNl = Votes.keys("", 1500);
      } else if (pass === 3) {
        keysNl = Votes.keys("", 2000);
      } else if (pass === 4) {
        keysNl = Votes.keys("", 2500);
      } else if (pass === 5) {
        keysNl = Votes.keys("", 3000);
      } else if (pass === 6) {
        keysNl = Votes.keys("", 3500);
      } else {
        keysNl = Votes.keys("", 4000);
      }
      if (keysNl.length === 0) {
        break;
      }
      const count = strSplitCount(keysNl, "\n");
      if (count <= prevCount) {
        break;
      }
      let remaining = keysNl;
      let lineBase = 0;
      for (let m = 0; m < 500; m++) {
        const pos = remaining.indexOf(optionSuffix);
        if (pos < 0) {
          break;
        }
        const prefixBeforePos = remaining.slice(0, pos);
        const segs = strSplitCount(prefixBeforePos, "\n");
        const matchedLineIdx = lineBase + segs - 1;
        const lineHead = strSplitAt(prefixBeforePos, "\n", segs - 1);
        const tail = remaining.slice(pos);
        const nlAfter = tail.indexOf("\n");
        let lineFromPos = tail;
        if (nlAfter >= 0) {
          lineFromPos = tail.slice(0, nlAfter);
          remaining = tail.slice(nlAfter + 1);
          lineBase = matchedLineIdx + 1;
        } else {
          remaining = "";
          lineBase = matchedLineIdx + 1;
        }
        if (matchedLineIdx >= prevCount) {
          const vk = lineHead + lineFromPos;
          if (voteKeyMatchesOption(vk, optionId) && Votes.has(vk)) {
            const v = Votes.get(vk);
            if (
              v.optionId === optionId &&
              formatCivilDayKey(v.castAt, tzOffsetMin) === today
            ) {
              const hvId = historyId + ":" + i64ToUtf8(idx);
              HistoryVotes.set(hvId, {
                id: hvId,
                historyId,
                optionId,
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
        if (remaining.length === 0) {
          break;
        }
      }
      if (count - prevCount < 500) {
        break;
      }
      prevCount = count;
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
    const prefix = historyId + ":";
    for (let pass = 0; pass < 6; pass++) {
      let hvKeysNl = "";
      if (pass === 0) {
        hvKeysNl = HistoryVotes.keys(prefix, 500);
      } else if (pass === 1) {
        hvKeysNl = HistoryVotes.keys(prefix, 1000);
      } else if (pass === 2) {
        hvKeysNl = HistoryVotes.keys(prefix, 1500);
      } else if (pass === 3) {
        hvKeysNl = HistoryVotes.keys(prefix, 2000);
      } else if (pass === 4) {
        hvKeysNl = HistoryVotes.keys(prefix, 2500);
      } else {
        hvKeysNl = HistoryVotes.keys(prefix, 3000);
      }
      if (hvKeysNl.length === 0) {
        break;
      }
      const hvCount = strSplitCount(hvKeysNl, "\n");
      const endIdx = hvCount < 500 ? hvCount : 500;
      for (let i = 0; i < endIdx; i++) {
        HistoryVotes.delete(strSplitAt(hvKeysNl, "\n", i));
      }
      if (hvCount < 500) {
        break;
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
    let removed = 0;
    for (let pass = 0; pass < 5; pass++) {
      let hKeysNl = "";
      if (pass === 0) {
        hKeysNl = History.keys("", 500);
      } else if (pass === 1) {
        hKeysNl = History.keys("", 1000);
      } else if (pass === 2) {
        hKeysNl = History.keys("", 1500);
      } else if (pass === 3) {
        hKeysNl = History.keys("", 2000);
      } else {
        hKeysNl = History.keys("", 2500);
      }
      if (hKeysNl.length === 0) {
        break;
      }
      const hCount = strSplitCount(hKeysNl, "\n");
      const hEnd = hCount < 500 ? hCount : 500;
      const hFullEnd = hEnd - (hEnd % 4);
      for (let i = 0; i < hFullEnd; i = i + 4) {
        History.delete(strSplitAt(hKeysNl, "\n", i));
        History.delete(strSplitAt(hKeysNl, "\n", i + 1));
        History.delete(strSplitAt(hKeysNl, "\n", i + 2));
        History.delete(strSplitAt(hKeysNl, "\n", i + 3));
      }
      for (let r = hFullEnd; r < hEnd; r++) {
        History.delete(strSplitAt(hKeysNl, "\n", r));
      }
      removed = removed + hEnd;
      if (hCount < 500) {
        break;
      }
    }
    for (let pass = 0; pass < 5; pass++) {
      let hvKeysNl = "";
      if (pass === 0) {
        hvKeysNl = HistoryVotes.keys("", 500);
      } else if (pass === 1) {
        hvKeysNl = HistoryVotes.keys("", 1000);
      } else if (pass === 2) {
        hvKeysNl = HistoryVotes.keys("", 1500);
      } else if (pass === 3) {
        hvKeysNl = HistoryVotes.keys("", 2000);
      } else {
        hvKeysNl = HistoryVotes.keys("", 2500);
      }
      if (hvKeysNl.length === 0) {
        break;
      }
      const hvCount = strSplitCount(hvKeysNl, "\n");
      const hvEnd = hvCount < 500 ? hvCount : 500;
      const hvFullEnd = hvEnd - (hvEnd % 4);
      for (let j = 0; j < hvFullEnd; j = j + 4) {
        HistoryVotes.delete(strSplitAt(hvKeysNl, "\n", j));
        HistoryVotes.delete(strSplitAt(hvKeysNl, "\n", j + 1));
        HistoryVotes.delete(strSplitAt(hvKeysNl, "\n", j + 2));
        HistoryVotes.delete(strSplitAt(hvKeysNl, "\n", j + 3));
      }
      for (let r = hvFullEnd; r < hvEnd; r++) {
        HistoryVotes.delete(strSplitAt(hvKeysNl, "\n", r));
      }
      if (hvCount < 500) {
        break;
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
      <cf-theme>
        <cf-screen data-ui-pattern={LUNCH_POLL_SURFACE}>
          <cf-vstack gap="3">
            <cf-card>
              <cf-vstack gap="3">
                <cf-hstack justify="between" align="center" gap="3">
                  <h1>🍽️ Where should we eat?</h1>
                  <cf-each view={pollStatusView} key="key">
                    {(st: ViewRow<typeof pollStatusView>) => (
                      <cf-badge variant="outline" color="neutral" size="sm">
                        Today: {st.todayDate}
                      </cf-badge>
                    )}
                  </cf-each>
                </cf-hstack>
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
              </cf-vstack>
            </cf-card>

            <cf-card>
              <cf-vstack gap="3">
                <cf-hstack justify="between" align="center" gap="3">
                  <h3>Participants ({viewCount(participantsView)})</h3>
                  <cf-hstack gap="2" align="center">
                    <cf-button
                      color="primary"
                      variant="solid"
                      size="sm"
                      onClick={joinPoll({})}
                    >
                      Join Poll
                    </cf-button>
                    <cf-button
                      color="neutral"
                      variant="outline"
                      size="sm"
                      onClick={claimHost({})}
                    >
                      Claim Host
                    </cf-button>
                  </cf-hstack>
                </cf-hstack>
                <cf-hstack gap="2" align="center" wrap>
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
                      <cf-chip
                        size="sm"
                        color={p.isHost ? "primary" : "neutral"}
                      >
                        {p.avatar ? `${p.avatar} ` : `${p.initials} `}
                        {p.name}
                        {p.isHost ? " 👑" : ""}
                      </cf-chip>
                    )}
                  </cf-each>
                </cf-hstack>
              </cf-vstack>
            </cf-card>

            <cf-card>
              <cf-vstack gap="3">
                <cf-hstack justify="between" align="center" gap="3">
                  <h3>Lunch Spots ({viewCount(rankedOptionsView)})</h3>
                </cf-hstack>
                <cf-vstack gap="3">
                  <cf-each
                    view={optionsListView}
                    key="id"
                    empty={
                      <p className="cf-muted">
                        No lunch spots added yet — the host can add options
                        below.
                      </p>
                    }
                  >
                    {(opt: ViewRow<typeof optionsListView>) => (
                      <cf-card>
                        <cf-vstack gap="2">
                          <cf-hstack justify="between" align="center" gap="3">
                            <cf-vstack
                              gap="1"
                              align="start"
                              className="cf-grow"
                            >
                              <cf-hstack gap="2" align="baseline" wrap>
                                <strong>{opt.title}</strong>
                                <span className="cf-muted">
                                  added by {opt.addedByName}
                                </span>
                              </cf-hstack>
                              {opt.voterChips && (
                                <span className="cf-muted">
                                  {opt.voterChips}
                                </span>
                              )}
                            </cf-vstack>
                            <cf-hstack gap="2" align="center">
                              <cf-button
                                size="sm"
                                color={opt.viewerVote === "green"
                                  ? "primary"
                                  : "neutral"}
                                variant={opt.viewerVote === "green"
                                  ? "solid"
                                  : "outline"}
                                onClick={castVote({
                                  optionId: opt.id,
                                  voteType: "green",
                                })}
                              >
                                🟢 {opt.greens}
                              </cf-button>
                              <cf-button
                                size="sm"
                                color={opt.viewerVote === "yellow"
                                  ? "primary"
                                  : "neutral"}
                                variant={opt.viewerVote === "yellow"
                                  ? "solid"
                                  : "outline"}
                                onClick={castVote({
                                  optionId: opt.id,
                                  voteType: "yellow",
                                })}
                              >
                                🟡 {opt.yellows}
                              </cf-button>
                              <cf-button
                                size="sm"
                                color={opt.viewerVote === "red"
                                  ? "danger"
                                  : "neutral"}
                                variant={opt.viewerVote === "red"
                                  ? "solid"
                                  : "outline"}
                                onClick={castVote({
                                  optionId: opt.id,
                                  voteType: "red",
                                })}
                              >
                                🔴 {opt.reds}
                              </cf-button>
                            </cf-hstack>
                          </cf-hstack>
                          {opt.isHostViewer && (
                            <cf-hstack gap="2" align="center">
                              <cf-button
                                size="sm"
                                color="neutral"
                                variant="outline"
                                onClick={logVisit({ optionId: opt.id })}
                              >
                                ✓ we went here
                              </cf-button>
                              <cf-button
                                size="sm"
                                color="danger"
                                variant="ghost"
                                onClick={removeOption({ optionId: opt.id })}
                              >
                                remove
                              </cf-button>
                            </cf-hstack>
                          )}
                        </cf-vstack>
                      </cf-card>
                    )}
                  </cf-each>
                </cf-vstack>

                <cf-each view={pollStatusView} key="key">
                  {(st: ViewRow<typeof pollStatusView>) =>
                    st.isAdmin && (
                      <cf-hstack gap="2" align="center">
                        <cf-input
                          placeholder="Add a lunch spot (e.g. Ramen Nagi)"
                          value={uiState("newOptionTitle")}
                          oncf-input={bindUiState("newOptionTitle")}
                        />
                        <cf-button
                          color="primary"
                          variant="solid"
                          size="md"
                          onClick={addOption(
                            { title: uiState("newOptionTitle") },
                            { clearUiState: ["newOptionTitle"] },
                          )}
                        >
                          Add Spot
                        </cf-button>
                        <cf-button
                          color="neutral"
                          variant="outline"
                          size="md"
                          onClick={resetVotes({})}
                        >
                          Reset Votes
                        </cf-button>
                      </cf-hstack>
                    )}
                </cf-each>
              </cf-vstack>
            </cf-card>

            <cf-card>
              <cf-vstack gap="2">
                <cf-hstack justify="between" align="center" gap="3">
                  <h3>Recently eaten ({viewCount(recentHistoryView)})</h3>
                  <cf-each view={pollStatusView} key="key">
                    {(st: ViewRow<typeof pollStatusView>) =>
                      st.isAdmin && viewCount(recentHistoryView) > 0 && (
                        <cf-button
                          size="sm"
                          color="danger"
                          variant="ghost"
                          onClick={clearHistory({})}
                        >
                          Clear History
                        </cf-button>
                      )}
                  </cf-each>
                </cf-hstack>
                <cf-each
                  view={recentHistoryView}
                  key="id"
                  empty={<p className="cf-muted">No visits logged yet.</p>}
                >
                  {(visit: ViewRow<typeof recentHistoryView>) => (
                    <cf-hstack justify="between" align="center" gap="3">
                      <cf-vstack gap="1" align="start" className="cf-grow">
                        <cf-hstack gap="2" align="center">
                          <strong>{visit.title}</strong>
                          <cf-badge variant="outline" color="neutral" size="xs">
                            {visit.wentAt}
                          </cf-badge>
                        </cf-hstack>
                        <span className="cf-muted">{visit.votesSummary}</span>
                      </cf-vstack>
                      {visit.isHostViewer && (
                        <cf-button
                          size="sm"
                          color="danger"
                          variant="ghost"
                          onClick={removeHistoryEntry({ historyId: visit.id })}
                        >
                          remove
                        </cf-button>
                      )}
                    </cf-hstack>
                  )}
                </cf-each>
              </cf-vstack>
            </cf-card>

            <cf-card>
              <cf-vstack gap="2">
                <h3>Lunch stats ({viewCount(lunchStatsView)})</h3>
                <cf-each
                  view={lunchStatsView}
                  key="optionId"
                  empty={
                    <p className="cf-muted">
                      Log a visit to see favorite lunch spot stats!
                    </p>
                  }
                >
                  {(stat: ViewRow<typeof lunchStatsView>) => (
                    <cf-hstack justify="between" align="center" gap="3">
                      <cf-hstack gap="2" align="center">
                        <strong>{stat.title}</strong>
                        <cf-badge variant="outline" color="neutral" size="xs">
                          {stat.visits} visits
                        </cf-badge>
                      </cf-hstack>
                      <span className="cf-muted">
                        🟢 {stat.greens} · 🟡 {stat.yellows} · 🔴 {stat.reds}
                        {" "}
                        · last {stat.lastWentAt}
                      </span>
                    </cf-hstack>
                  )}
                </cf-each>
              </cf-vstack>
            </cf-card>
          </cf-vstack>
        </cf-screen>
      </cf-theme>
    ),
    participantsView,
    optionsListView,
    rankedOptionsView,
    pollWinnerView,
    recentHistoryView,
    lunchStatsView,
    pollStatusView,
  };
});
