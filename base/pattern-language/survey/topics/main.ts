/** A numbered Topics board, its discussion items, and its search views. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type AuthoredByCurrentUser,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  embed,
  handler,
  nearest,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  type RequiresIntegrity,
  searchText,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

interface Profile {
  principal: Principal;
  displayName: string;
}

type Signature =
  | { kind: "agent"; name: string }
  | { kind: "profile" };

type Author =
  | { kind: "agent"; principal: Principal; name: string }
  | { kind: "profile"; principal: Principal; profile: Profile };

interface Audit {
  by: Author;
  at: number;
}

type AuthoredAudit<Writer> = AuthoredByCurrentUser<
  WriteAuthorizedBy<Audit, Writer>
>;

interface TopicRow {
  number?: number;
  title: string;
  body: string;
  filed: AuthoredAudit<typeof file>;
  titleEdit?: AuthoredAudit<typeof updateTopic>;
  bodyEdit?: AuthoredAudit<typeof updateTopic>;
}

interface Comment {
  topic: TopicRow;
  text: string;
  posted: AuthoredAudit<typeof comment>;
  editedAt?: WriteAuthorizedBy<number, typeof comment>;
  retracted?: AuthoredAudit<typeof comment>;
}

interface LinkItem {
  topic: TopicRow;
  url: string;
  kind: string;
  caption: string;
  posted: AuthoredAudit<typeof link>;
  retracted?: AuthoredAudit<typeof link>;
}

interface Mention {
  source: TopicRow;
  target: TopicRow;
}

interface Filing {
  topics: PerSpace<Default<TopicRow[], []>>;
  lastNumber: PerSpace<Default<number, 0>>;
  filedCount: PerSpace<Default<number, 0>>;
  profile?: RequiresIntegrity<
    Profile,
    readonly [{
      kind: "represents-principal";
      subject: CurrentPrincipal;
    }]
  >;
}

/** Resolves the display signature under Fabric's authenticated principal. */
function authorOf(
  signature: Signature,
  profile: Filing["profile"],
  issuer: Principal,
): Author {
  switch (signature.kind) {
    case "agent": {
      const name = signature.name.trim();
      if (name === "") throw new Error("An agent signature is required.");
      return { kind: "agent", name, principal: issuer };
    }
    case "profile":
      if (
        profile === undefined || profile.principal !== issuer ||
        profile.displayName.trim() === ""
      ) {
        throw new Error("Your profile is unavailable.");
      }
      return { kind: "profile", principal: issuer, profile };
  }
}

const file: (
  state: Filing,
) => Verb<{ title: string; body?: string; signature: Signature }> = handler<
  { title: string; body?: string; signature: Signature },
  Filing
>(
  ({ title, body, signature }, state, { issuer, time }) => {
    const name = title.trim();
    if (name === "") throw new Error("A topic needs a title.");
    const by = authorOf(signature, state.profile, issuer);
    const number = state.lastNumber + 1;
    if (!Number.isSafeInteger(number) || number < 1) {
      throw new Error("The next topic number is unavailable.");
    }
    state.topics.push({
      title: name,
      body: body ?? "",
      number,
      filed: { by, at: time },
    });
    state.lastNumber = number;
    state.filedCount += 1;
  },
);

interface TopicsInput extends Filing {
  topics: WriteAuthorizedBy<Filing["topics"], typeof file>;
  lastNumber: WriteAuthorizedBy<Filing["lastNumber"], typeof file>;
  filedCount: WriteAuthorizedBy<Filing["filedCount"], typeof file>;
  comments: PerSpace<Default<Comment[], []>>;
  links: PerSpace<Default<LinkItem[], []>>;
  mentions: PerSpace<Default<Mention[], []>>;
  shown: PerUser<Private<Default<number, 50>>>;
  query: PerSession<Private<Default<string, "">>>;
  mode: PerSession<Default<"activity" | "words" | "meaning", "activity">>;
  selectedNumber?: PerSession<Private<number>>;
}

type BoundDiscussion = Pick<TopicsInput, "profile"> & {
  topics: TopicRow[];
};

type TopicAction =
  | { kind: "title"; text: string }
  | { kind: "body"; text: string };

type CommentAction =
  | { kind: "add"; text: string }
  | { kind: "edit"; comment: Comment; text: string }
  | { kind: "retract"; comment: Comment };

type LinkAction =
  | { kind: "add"; url: string; linkKind: string; caption: string }
  | { kind: "retract"; link: LinkItem }
  | { kind: "retractUrl"; url: string };

/** Resolves a mutation target inside the board's typed collection. */
function requireTopic(topics: TopicRow[], target: TopicRow): TopicRow {
  const row = topics.find((topic) => topic === target);
  if (row === undefined) throw new Error("Topic unavailable.");
  return row;
}

const updateTopic: (
  state: BoundDiscussion,
) => Verb<{ topic: TopicRow; action: TopicAction; signature: Signature }> =
  handler<
    { topic: TopicRow; action: TopicAction; signature: Signature },
    BoundDiscussion
  >(({ topic, action, signature }, state, { issuer, time }) => {
    const target = requireTopic(state.topics, topic);
    const by = authorOf(signature, state.profile, issuer);
    switch (action.kind) {
      case "title": {
        const title = action.text.trim();
        if (title === "") throw new Error("A topic needs a title.");
        target.title = title;
        target.titleEdit = { by, at: time };
        break;
      }
      case "body":
        target.body = action.text;
        target.bodyEdit = { by, at: time };
        break;
    }
  });

const comment: (
  state: BoundDiscussion & Pick<TopicsInput, "comments">,
) => Verb<{ topic: TopicRow; action: CommentAction; signature: Signature }> =
  handler<
    { topic: TopicRow; action: CommentAction; signature: Signature },
    BoundDiscussion & Pick<TopicsInput, "comments">
  >(({ topic, action, signature }, state, { issuer, time }) => {
    const target = requireTopic(state.topics, topic);
    const by = authorOf(signature, state.profile, issuer);
    if (action.kind === "add") {
      const text = action.text.trim();
      if (text === "") throw new Error("A comment needs text.");
      state.comments.push({ topic: target, text, posted: { by, at: time } });
      return;
    }
    const existing = state.comments.find((row) =>
      row === action.comment && row.topic === target
    );
    if (existing === undefined || existing.retracted !== undefined) {
      throw new Error("Choose a live comment on this topic.");
    }
    if (action.kind === "retract") {
      existing.retracted = { by, at: time };
    } else {
      const text = action.text.trim();
      if (text === "") throw new Error("A comment needs text.");
      existing.text = text;
      existing.editedAt = time;
    }
  });

const link: (
  state: BoundDiscussion & Pick<TopicsInput, "links">,
) => Verb<{ topic: TopicRow; action: LinkAction; signature: Signature }> =
  handler<
    { topic: TopicRow; action: LinkAction; signature: Signature },
    BoundDiscussion & Pick<TopicsInput, "links">
  >(({ topic, action, signature }, state, { issuer, time }) => {
    const target = requireTopic(state.topics, topic);
    const by = authorOf(signature, state.profile, issuer);
    if (action.kind === "add") {
      const url = action.url.trim();
      if (!/^https?:\/\/[^/\s]+[^\s]*$/i.test(url)) {
        throw new Error("A link needs an HTTP or HTTPS URL.");
      }
      state.links.push({
        topic: target,
        url,
        kind: action.linkKind,
        caption: action.caption,
        posted: { by, at: time },
      });
      return;
    }
    const existing = action.kind === "retract"
      ? state.links.find((row) => row === action.link && row.topic === target)
      : state.links.findLast((row) =>
        row.topic === target && row.url === action.url.trim() &&
        row.retracted === undefined
      );
    if (existing === undefined || existing.retracted !== undefined) {
      throw new Error("Choose a live link on this topic.");
    }
    existing.retracted = { by, at: time };
  });

const mention = handler<
  { source: TopicRow; target: TopicRow; include: boolean },
  BoundDiscussion & Pick<TopicsInput, "mentions">
>(({ source, target, include }, state) => {
  const from = requireTopic(state.topics, source);
  const to = requireTopic(state.topics, target);
  const existing = state.mentions.find((row) =>
    row.source === from && row.target === to
  );
  if (include && existing === undefined) {
    state.mentions.push({ source: from, target: to });
  }
  if (!include && existing !== undefined) state.mentions.remove(existing);
});

const setSearch = handler<
  { text: string; mode: TopicsInput["mode"] },
  Pick<TopicsInput, "query" | "mode">
>(({ text, mode }, state) => {
  state.query = text;
  state.mode = mode;
});

const changeWindow = handler<
  { direction: "more" | "less" },
  Pick<TopicsInput, "shown">
>(
  ({ direction }, state) => {
    state.shown = Math.max(50, state.shown + (direction === "more" ? 50 : -50));
  },
);

const selectTopic = handler<
  { number?: number },
  Pick<TopicsInput, "selectedNumber">
>(
  ({ number }, state) => {
    state.selectedNumber = number;
  },
);

/** Orders numbered topics ahead of legacy topics in the filing index. */
function byNumber(a: TopicRow, b: TopicRow): number {
  if (a.number === undefined) return b.number === undefined ? 0 : 1;
  if (b.number === undefined) return -1;
  return a.number - b.number;
}

/** Projects filed topics, an activity window, and demand-driven search. */
export const Topics = pattern((state: PatternState<TopicsInput>) => {
  const {
    topics,
    comments,
    links,
    mentions,
    filedCount,
    shown,
    selectedNumber,
  } = state;
  const query = state.query.trim();
  const selected = selectedNumber === undefined
    ? undefined
    : topics.find((topic) => topic.number === selectedNumber);
  const filingOrder = topics.toSorted(byNumber);
  const backlinkSources = new Set(
    selected === undefined
      ? []
      : mentions.filter((row) =>
        row.target === selected && row.source !== row.target
      ).map((row) => row.source),
  );
  const mentionedBy = backlinkSources.size === 0 ? [] : Array.from(
    new Set(filingOrder.filter((topic) => backlinkSources.has(topic))),
  ).slice(0, 200);
  const commentCounts = new Map<TopicRow, number>();
  const latest = new Map<TopicRow, number>();
  for (const row of comments) {
    if (row.retracted === undefined) {
      commentCounts.set(row.topic, (commentCounts.get(row.topic) ?? 0) + 1);
    }
    const last = Math.max(
      row.retracted?.at ?? 0,
      row.editedAt ?? 0,
      row.posted.at,
    );
    latest.set(row.topic, Math.max(latest.get(row.topic) ?? 0, last));
  }
  for (const row of links) {
    const last = row.retracted?.at ?? row.posted.at;
    latest.set(row.topic, Math.max(latest.get(row.topic) ?? 0, last));
  }

  const cards = topics.map((topic) => ({
    topic,
    title: topic.title,
    commentCount: commentCounts.get(topic) ?? 0,
    lastActivityAt: Math.max(
      topic.filed.at,
      topic.titleEdit?.at ?? 0,
      topic.bodyEdit?.at ?? 0,
      latest.get(topic) ?? 0,
    ),
  }));
  const activity = state.mode === "activity" || query === ""
    ? cards.toSorted((a, b) => b.lastActivityAt - a.lastActivityAt).slice(
      0,
      shown,
    )
    : [];
  const textHits = state.mode === "words" && query !== ""
    ? searchText(topics, query, {
      fields: (row) => [row.title, row.body],
      weights: [2, 1],
      prefix: true,
    }).slice(0, shown)
    : [];
  const vectorQuery = state.mode === "meaning" && query !== ""
    ? embed({ sink: "embedder", text: query })
    : undefined;
  const vectors = vectorQuery === undefined || vectorQuery.result === undefined
    ? []
    : nearest(
      topics,
      (topic) =>
        embed({ sink: "embedder", text: topic.title + "\n" + topic.body })
          .result,
      vectorQuery.result,
      { metric: "cosine" },
    ).slice(0, shown);

  return {
    filedCount,
    listing: filingOrder.map((topic) => ({
      topic,
      number: topic.number,
      title: topic.title,
      filedAt: topic.filed.at,
    })),
    activity,
    textHits,
    vectorQuery,
    vectors,
    selected,
    comments: selected === undefined
      ? []
      : comments.filter((row) =>
        row.topic === selected && row.retracted === undefined
      ),
    links: selected === undefined
      ? []
      : links.filter((row) =>
        row.topic === selected && row.retracted === undefined
      ),
    mentionedBy,
    file: file(state),
    updateTopic: updateTopic(state),
    comment: comment(state),
    link: link(state),
    mention: mention(state),
    setSearch: setSearch(state),
    changeWindow: changeWindow(state),
    selectTopic: selectTopic(state),
  };
});
