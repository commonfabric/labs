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

export function topicModel(
  view,
  { saving, selectedTopic, canWrite, search, topicDetail },
) {
  const all = view.topics.toSorted((left, right) => right.number - left.number);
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
  const matchingDetail = loaded?.key === selectedTopic ? loaded : undefined;
  const waitingForDetail = topicDetail?.key === selectedTopic &&
    Boolean(topicDetail?.loading || topicDetail?.error);
  const current = matchingDetail
    ? { ...matchingDetail, $key: matchingDetail.key }
    : waitingForDetail
    ? undefined
    : displayed.find(({ $key }) => $key === selectedTopic) ??
      all.find(({ $key }) => $key === selectedTopic) ?? displayed[0];
  const searchNotice = search?.error ??
    (search?.loading
      ? "Searching…"
      : matches
      ? `${matches.length} ${matches.length === 1 ? "match" : "matches"}`
      : "");
  const item = ({ $key: key, number, title }) => ({
    key,
    label: `#${number} ${title}`,
  });
  const model = {
    file: formModel("file", saving),
    searchForm: formModel("topic-search", saving || Boolean(search?.loading)),
    searching: Boolean(search),
    searchNotice,
    topicNotice: waitingForDetail ? topicDetail.error ?? "Loading topic…" : "",
    canWrite,
    emptyNotice: search ? "No matching topics." : "No topics have been filed.",
    hasTopics: displayed.length > 0,
    rows: displayed.map((topic) => ({
      ...item(topic),
      selected: topic === current,
    })),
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
    const choices = all.filter(({ $key }) => $key !== key && !linked.has($key))
      .map(item);
    model.detail.push({
      key,
      title: item(current).label,
      body: current.body,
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
      { key, author, text, opened, replyLabel, replies },
    ) => ({
      $key: key,
      author,
      text,
      opened,
      replyLabel,
      replies: replies.map(projected),
    }));
    return {
      room: model.room,
      hasMessages: model.hasMessages,
      messageLabel: model.send.label,
      threads,
    };
  },
  topics(view, context) {
    const model = topicModel(view, context);
    const detail = model.detail.map((row) => ({
      $key: row.key,
      title: row.title,
      body: row.body,
      references: row.references.map(projected),
      choices: row.addReference.choices.map(projected),
      hasReferences: row.hasReferences,
      canReference: row.canReference,
    }));
    return {
      searching: model.searching,
      searchNotice: model.searchNotice,
      topicNotice: model.topicNotice,
      emptyNotice: model.emptyNotice,
      hasTopics: model.hasTopics,
      rows: model.rows.map(projected),
      detail,
    };
  },
};
