// Client presentation state over authorized projections and scoped read results.
import { formatTimestamp, textExcerpt } from "./template.js";
export const formModel = (formKey, saving, fields = {}) => ({
  formKey,
  saving,
  ...fields,
});

const quickReactions = ["👍", "❤️", "😂", "😮", "😢", "🎉"];

function namedMessage(actor, message, counts, deriveChoices) {
  const { $key: key, issuer, text } = message;
  const reactions = [];
  const reactionChoices = [];
  for (const emoji of deriveChoices ? quickReactions : []) {
    const actors = counts?.get(emoji);
    const count = actors?.size ?? 0;
    const own = actors?.has(actor) ?? false;
    const description = count
      ? `, ${count} ${count === 1 ? "reaction" : "reactions"}`
      : "";
    (count ? reactions : reactionChoices).push({
      $key: emoji,
      messageId: key,
      emoji,
      own,
      label: `${own ? "Remove" : "Add"} ${emoji} reaction${description}`,
      display: count ? `${emoji} ${count}` : emoji,
    });
  }
  return {
    key,
    issuer,
    memberInitials: issuer.slice(-2).toUpperCase(),
    text,
    reactions,
    reactionChoices,
  };
}

export function chatModel(
  view,
  {
    saving,
    instance,
    actor,
    replyRoot,
    canWrite,
    authoredGroupedChoices,
  },
) {
  const replies = new Map();
  const main = [];
  const crossPosts = new Set((view.mainReplies ?? []).map((row) => row.$key));
  const reactions = new Map();
  for (
    const { messageId, emoji, issuer } of authoredGroupedChoices
      ? []
      : view.reactions ?? []
  ) {
    if (!reactions.has(messageId)) reactions.set(messageId, new Map());
    const group = reactions.get(messageId);
    if (!group.has(emoji)) group.set(emoji, new Set());
    group.get(emoji).add(issuer);
  }
  const present = (row) =>
    namedMessage(actor, row, reactions.get(row.$key), !authoredGroupedChoices);
  for (const row of view.messages) {
    if (!row.replyTo || crossPosts.has(row.$key)) main.push(row);
    if (row.replyTo) {
      if (!replies.has(row.replyTo)) replies.set(row.replyTo, []);
      replies.get(row.replyTo).push(row);
    }
  }
  return {
    canWrite,
    hasMessages: main.length > 0,
    threads: main.map((message) => {
      const base = present(message);
      const rootKey = message.replyTo || base.key;
      const rows = replies.get(rootKey) ?? [];
      return {
        ...base,
        rootKey,
        alsoToMain: view.replyPlacement?.[0]?.alsoToMain === true,
        opened: replyRoot === rootKey,
        canWrite,
        replies: replyRoot === base.key ? rows.map(present) : [],
        replyLabel: message.replyTo
          ? "Open thread"
          : rows.length
          ? `${rows.length} ${rows.length === 1 ? "reply" : "replies"}`
          : "Reply",
        reply: formModel(`reply:${instance ?? "general"}:${base.key}`, saving, {
          rootId: base.key,
        }),
      };
    }),
  };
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
    $key: "archive:" + link.id,
    canRetractLink: false,
    linkId: "",
    linkTopicId: "",
    linkLabel: link.label || link.url,
    kind: link.kind || "",
    safeUrl,
    hasWebUrl: Boolean(safeUrl),
    linkByline: [link.addedByName, formatTimestamp(link.addedAt)].filter(
      Boolean,
    )
      .join(" · "),
  };
}

export function topicModel(
  view,
  {
    actor,
    saving,
    selectedTopic,
    canWrite,
    search,
    topicDetail,
    fresh,
    authoredItemView,
    authoredItemChildren,
    authoredItemPreview,
    authoredItemContext,
    authoredPublicWindow,
    authoredArchiveChildren,
  },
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
  const detailError = topicDetail?.key === selectedTopic
    ? topicDetail?.error
    : undefined;
  const waitingForDetail = typeof selectedTopic === "string" && !detailError &&
    loaded?.key !== selectedTopic;
  const linkPreview = topicDetail?.key === selectedTopic
    ? topicDetail?.link
    : undefined;
  const boardRow = waitingForDetail && fresh && !detailError
    ? authoredItemView
      ? linkPreview
      : all.find(({ $key }) => $key === selectedTopic) ??
        matches?.find(({ $key }) => $key === selectedTopic) ??
        (linkPreview?.body !== undefined ? linkPreview : undefined) ??
        supplemental.find(({ $key }) => $key === selectedTopic) ??
        linkPreview
    : undefined;
  const preview = boardRow && {
    $key: boardRow.$key,
    number: boardRow.number,
    title: boardRow.title,
    body: boardRow.body ?? boardRow.snippet,
  };
  const current = waitingForDetail || detailError
    ? preview
    : loaded?.key === selectedTopic && loaded
    ? { ...loaded, $key: loaded.key }
    : undefined;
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
    ...(!authoredItemView && {
      detailScreen: selectedTopic !== undefined,
      topicNotice: detailError ??
        (waitingForDetail && !preview ? "Loading topic…" : ""),
    }),
    searchQuery: search?.query ?? "",
    file: formModel("file", saving),
    searchForm: formModel("topic-search", saving || Boolean(search?.loading)),
    searching: Boolean(search),
    searchNotice,
    canWrite,
    emptyNotice: search ? "No matching topics." : "No topics have been filed.",
    hasTopics: displayed.length > 0,
    rows: authoredPublicWindow ? [] : displayed.map((topic) => {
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
        snippet: textExcerpt(topic.body ?? topic.snippet, 180),
        cardMeta: [
          comments,
          author ? "by " + author : "",
          formatTimestamp(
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
      (preview ? [] : view.references).filter(({ sourceId }) =>
        sourceId === key
      )
        .map(({ targetId }) => targetId),
    );
    const references = [...all, ...supplemental].filter(({ $key }) =>
      linked.has($key)
    ).map(item);
    for (const mention of current.mentions ?? current.archive?.mentions ?? []) {
      if (linked.has(mention.key)) continue;
      linked.add(mention.key);
      references.push(item({ ...mention, $key: mention.key }));
    }
    const incoming = current.backlinks ?? current.archive?.backlinks ?? [];
    const backlinks = authoredItemPreview
      ? undefined
      : incoming.map((backlink) => item({ ...backlink, $key: backlink.key }));
    const choices = all.filter(({ $key }) => $key !== key && !linked.has($key))
      .map(item);
    model.detail.push({
      key,
      ...(!authoredItemView && {
        title: item(current).label,
        body: current.body,
        heading: current.title,
        badge: `#${current.number}`,
      }),
      ...(!authoredItemPreview && {
        bodyParts: (current.bodyParts ?? []).map((part) => ({
          $key: part.key,
          text: part.text,
          link: Number.isSafeInteger(part.number) && part.number > 0,
          routeNumber: String(part.number ?? ""),
        })),
      }),
      hasBodyParts: Boolean(current.bodyParts?.length),
      ...(!authoredItemContext && {
        byline: [
          current.archive?.authorName
            ? "Started by " + current.archive.authorName
            : current.authorship
            ? "Started by " + current.authorship
            : "",
          formatTimestamp(
            current.archive?.createdAt ?? current.discussion?.createdAt,
          ),
        ].filter(Boolean).join(" · "),
        canEdit: canWrite && current.canEdit === true,
        hasDiscussion: Boolean(current.discussion) ||
          Array.isArray(current.archive?.comments),
        canComment: canWrite && Boolean(current.discussion),
        canAddLink: !preview && canWrite && current.webLinks?.canAdd === true,
        moreWebLinks: current.webLinks?.more === true,
        moreBacklinks: current.moreBacklinks === true,
        moreMentions: current.moreMentions === true,
      }),
      ...(!authoredItemChildren && {
        comments: [
          ...(current.archive?.comments ?? []).map((comment) => ({
            $key: "archive:" + comment.id,
            commentBody: comment.body,
            commentAuthor: comment.authorName || "",
            canManage: false,
            commentId: "",
            commentTopicId: key,
            commentTime: formatTimestamp(comment.createdAt),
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
              ? "Edited " + formatTimestamp(comment.editedAt)
              : "",
            commentTime: formatTimestamp(comment.createdAt),
          })),
        ],
      }),
      archiveLinks: [
        ...(!authoredArchiveChildren ? current.archive?.links ?? [] : []).map(
          archivalLink,
        ),
        ...(!authoredItemContext ? current.webLinks?.links ?? [] : []).map((
          link,
        ) => ({
          ...archivalLink({
            ...link,
            addedByName: link.issuer === actor ? "You" : "Local member",
          }),
          $key: "local:" + link.id,
          canRetractLink: !preview && canWrite && link.issuer === actor,
          linkId: link.id,
          linkTopicId: key,
        })),
      ],
      backlinks,
      hasBacklinks: incoming.length > 0,
      references,
      hasReferences: references.length > 0,
      canReference: !preview && canWrite && choices.length > 0,
      addReference: formModel(`ref:${key}`, saving, { sourceId: key, choices }),
    });
  }
  return model;
}

const projected = ({ key, ...row }) => ({ ...row, $key: key });

export const authoredModels = {
  fabrichat(view, context) {
    const model = chatModel(view, context);
    const threadPresentation = (
      {
        key,
        issuer,
        memberLabel,
        memberInitials,
        text,
        opened,
        replyLabel,
        rootKey,
        alsoToMain,
        replies,
        reactionChoices,
        reactions,
      },
    ) => ({
      $key: key,
      issuer,
      memberLabel,
      memberInitials,
      text,
      opened,
      replyLabel,
      rootKey,
      alsoToMain,
      replies: replies.map(projected),
      reactionChoices,
      reactions,
    });
    const threads = model.threads.map(threadPresentation);
    const selected = context.selectedRelated &&
      chatModel(context.selectedRelated, context).threads.find((row) =>
        row.key === context.replyRoot
      );
    return {
      ...(context.legacyRoomLabel && {
        room: context.legacyRoomLabel,
        hasFileDirectory: context.filesAvailable,
        messageLabel: `Message ${context.legacyRoomLabel}`,
      }),
      hasMessages: model.hasMessages,
      messageEdits: view.messageEdits ?? [],
      selectedMessageEdits: context.selectedRelated?.messageEdits ??
        (context.relatedCollection ? [] : view.messageEdits ?? []),
      threads,
      threadPanel: context.relatedCollection
        ? selected ? [threadPresentation(selected)] : []
        : threads.filter((thread) =>
          thread.opened && thread.$key === thread.rootKey
        ),
    };
  },
  topics(view, context) {
    const model = topicModel(view, context);
    const detail = model.detail.map((row) => ({
      $key: row.key,
      title: row.title,
      body: row.body,
      bodyParts: row.bodyParts,
      hasBodyParts: row.hasBodyParts,
      heading: row.heading,
      badge: row.badge,
      byline: row.byline,
      canEdit: row.canEdit,
      hasDiscussion: row.hasDiscussion,
      canComment: row.canComment,
      comments: row.comments,
      archiveLinks: row.archiveLinks,
      canAddLink: row.canAddLink,
      moreWebLinks: row.moreWebLinks,
      backlinks: row.backlinks?.map(projected),
      hasBacklinks: row.hasBacklinks,
      moreBacklinks: row.moreBacklinks,
      moreMentions: row.moreMentions,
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
