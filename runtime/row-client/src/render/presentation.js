// Client presentation state over authorized projections and scoped read results.
export const formModel = (formKey, saving, fields = {}) => ({
  formKey,
  saving,
  ...fields,
});

function namedMessage(actor, message) {
  const { $key: key, issuer, text } = message;
  return {
    key,
    author: issuer === actor ? "You" : `Member ${issuer.slice(-8)}`,
    shortAuthor: issuer === actor ? "Y" : issuer.slice(-2).toUpperCase(),
    ownMessage: issuer === actor,
    text,
  };
}

export function chatModel(
  view,
  { saving, room, instance, actor, replyRoot, canWrite },
) {
  const replies = new Map();
  const roots = [];
  for (const row of view.messages) {
    if (!row.replyTo) roots.push(row);
    else {
      if (!replies.has(row.replyTo)) replies.set(row.replyTo, []);
      replies.get(row.replyTo).push(row);
    }
  }
  return {
    room,
    canWrite,
    hasMessages: roots.length > 0,
    send: formModel(instance ? `send:${instance}` : "send", saving, {
      label: `Message ${room}`,
    }),
    threads: roots.map((root) => {
      const base = namedMessage(actor, root);
      const rows = replies.get(base.key) ?? [];
      return {
        ...base,
        opened: replyRoot === base.key,
        canWrite,
        replies: replyRoot === base.key
          ? rows.map((row) => namedMessage(actor, row))
          : [],
        replyLabel: rows.length
          ? `${rows.length} ${rows.length === 1 ? "reply" : "replies"}`
          : "Reply",
        reply: formModel(`reply:${instance ?? "general"}:${base.key}`, saving, {
          rootId: base.key,
        }),
      };
    }),
  };
}

const archiveWhen = new Intl.DateTimeFormat(undefined, {
  dateStyle: "medium",
  timeStyle: "short",
});

function dateLabel(value) {
  if (typeof value !== "number" && typeof value !== "string") return "";
  const time = new Date(value);
  return Number.isFinite(time.getTime()) ? archiveWhen.format(time) : "";
}

function topicSnippet(body) {
  const text = typeof body === "string" ? body.replace(/\s+/g, " ").trim() : "";
  const characters = Array.from(text);
  return characters.length > 180
    ? characters.slice(0, 179).join("") + "…"
    : text;
}

function archivalLink(link) {
  let safeUrl;
  if (typeof link.url === "string") {
    try {
      const url = new URL(link.url);
      if (
        ["http:", "https:"].includes(url.protocol) && !url.username &&
        !url.password
      ) {
        safeUrl = url.href;
      }
    } catch {
      // Preserve non-Web addresses as readable text without activating them.
    }
  }
  return {
    $key: link.id,
    linkLabel: link.label || link.url,
    kind: link.kind || "",
    safeUrl,
    hasWebUrl: Boolean(safeUrl),
    linkByline: [link.addedByName, dateLabel(link.addedAt)].filter(Boolean)
      .join(" · "),
  };
}

export function topicModel(
  view,
  { actor, saving, selectedTopic, canWrite, search, topicDetail },
) {
  const all = view.topics;
  const matches = search?.hits?.map(({ key, ...hit }) => ({
    ...hit,
    $key: key,
  }));
  const displayed = matches ?? all;
  const supplemental = (view.referencedTopics ?? []).map(({ key, ...row }) => ({
    ...row,
    $key: key,
  }));
  const loaded = topicDetail?.topic;
  const matchingDetail = loaded?.key === selectedTopic && loaded
    ? { ...loaded, $key: loaded.key }
    : undefined;
  const waitingForDetail = topicDetail?.key === selectedTopic &&
    Boolean(topicDetail?.loading || topicDetail?.error);
  const current = matchingDetail;
  const searchNotice = search?.error ??
    (search?.loading
      ? "Searching…"
      : matches
      ? `${matches.length} ${matches.length === 1 ? "match" : "matches"}`
      : "");
  const item = ({ $key: key, number, title }) => ({
    key,
    label: `#${number} ${title}`,
    routeNumber: String(number),
  });
  const model = {
    detailScreen: selectedTopic !== undefined,
    searchQuery: search?.query ?? "",
    file: formModel("file", saving),
    searchForm: formModel("topic-search", saving || Boolean(search?.loading)),
    searching: Boolean(search),
    searchNotice,
    topicNotice: waitingForDetail ? topicDetail.error ?? "Loading topic…" : "",
    canWrite,
    emptyNotice: search ? "No matching topics." : "No topics have been filed.",
    hasTopics: displayed.length > 0,
    rows: displayed.map((topic) => {
      const archived = topic.archive?.commentCount;
      const local = topic.activity?.commentCount;
      const count = archived === undefined && local === undefined
        ? undefined
        : (archived ?? 0) + (local ?? 0);
      const comments = Number.isSafeInteger(count) && count >= 0
        ? `${count} ${count === 1 ? "comment" : "comments"}`
        : "";
      const author = topic.archive?.authorName;
      return {
        ...item(topic),
        badge: `#${topic.number}`,
        cardTitle: topic.title,
        snippet: topicSnippet(topic.body ?? topic.snippet),
        cardMeta: [
          comments,
          author ? "by " + author : "",
          dateLabel(
            topic.activity?.lastActivityAt ?? topic.archive?.lastActivityAt,
          ),
        ]
          .filter(Boolean).join(" · "),
        selected: topic.$key === current?.$key,
      };
    }),
    detail: [],
  };
  if (current) {
    const key = current.$key;
    const linked = new Set(
      view.references.filter(({ sourceId }) => sourceId === key)
        .map(({ targetId }) => targetId),
    );
    const references = [...all, ...supplemental].filter(({ $key }) =>
      linked.has($key)
    ).map(item);
    for (const mention of current.archive?.mentions ?? []) {
      if (linked.has(mention.key)) continue;
      linked.add(mention.key);
      references.push(item({ ...mention, $key: mention.key }));
    }
    const backlinks = (current.archive?.backlinks ?? []).map((backlink) =>
      item({ ...backlink, $key: backlink.key })
    );
    const choices = all.filter(({ $key }) => $key !== key && !linked.has($key))
      .map(item);
    model.detail.push({
      key,
      title: item(current).label,
      body: current.body,
      heading: current.title,
      badge: `#${current.number}`,
      byline: [
        current.archive?.authorName
          ? "Started by " + current.archive.authorName
          : "",
        dateLabel(current.archive?.createdAt ?? current.discussion?.createdAt),
      ].filter(Boolean).join(" · "),
      hasDiscussion: Boolean(current.discussion) ||
        Array.isArray(current.archive?.comments),
      canComment: canWrite && Boolean(current.discussion),
      comments: [
        ...(current.archive?.comments ?? []).map((comment) => ({
          $key: "archive:" + comment.id,
          commentBody: comment.body,
          commentAuthor: comment.authorName || "",
          canManage: false,
          commentId: "",
          commentTopicId: key,
          commentTime: dateLabel(comment.createdAt),
        })),
        ...(current.discussion?.comments ?? []).map((comment) => ({
          $key: "local:" + comment.id,
          commentBody: comment.body,
          commentAuthor: comment.issuer === actor ? "You" : "Local member",
          commentId: comment.id,
          commentTopicId: key,
          canManage: canWrite && comment.issuer === actor &&
            current.discussion.canManageComments,
          editLabel: comment.editedAt
            ? "Edited " + dateLabel(comment.editedAt)
            : "",
          commentTime: dateLabel(comment.createdAt),
        })),
      ],
      archiveLinks: (current.archive?.links ?? []).map(archivalLink),
      backlinks,
      hasBacklinks: backlinks.length > 0,
      references,
      hasReferences: references.length > 0,
      canReference: canWrite && choices.length > 0,
      addReference: formModel(`ref:${key}`, saving, { sourceId: key, choices }),
    });
  }
  return model;
}

const projected = ({ key, ...row }) => ({ ...row, $key: key });

export const authoredModels = {
  fabrichat(view, context) {
    const model = chatModel(view, context);
    const threads = model.threads.map((
      {
        key,
        author,
        shortAuthor,
        ownMessage,
        text,
        opened,
        replyLabel,
        replies,
      },
    ) => ({
      $key: key,
      author,
      shortAuthor,
      ownMessage,
      text,
      opened,
      replyLabel,
      threadPreview: `Replying to: ${topicSnippet(text)}`,
      replies: replies.map(projected),
    }));
    return {
      room: model.room,
      hasMessages: model.hasMessages,
      messageLabel: model.send.label,
      threads,
      threadPanel: threads.filter((thread) => thread.opened),
    };
  },
  topics(view, context) {
    const model = topicModel(view, context);
    const detail = model.detail.map((row) => ({
      $key: row.key,
      title: row.title,
      body: row.body,
      heading: row.heading,
      badge: row.badge,
      byline: row.byline,
      hasDiscussion: row.hasDiscussion,
      canComment: row.canComment,
      comments: row.comments,
      archiveLinks: row.archiveLinks,
      backlinks: row.backlinks.map(projected),
      hasBacklinks: row.hasBacklinks,
      references: row.references.map(projected),
      choices: row.addReference.choices.map(projected),
      hasReferences: row.hasReferences,
      canReference: row.canReference,
    }));
    return {
      detailScreen: model.detailScreen,
      searchQuery: model.searchQuery,
      searching: model.searching,
      searchNotice: model.searchNotice,
      topicNotice: model.topicNotice,
      emptyNotice: model.emptyNotice,
      hasTopics: model.hasTopics,
      moreCards: !model.searching && view.topicPaging?.more === true,
      fewerCards: !model.searching && view.topicPaging?.fewer === true,
      rows: model.rows.map(projected),
      detail,
    };
  },
};
