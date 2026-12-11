// Client presentation state over authorized projections and scoped read results.
export const formModel = (formKey, saving, fields = {}) => ({
  formKey,
  saving,
  ...fields,
});

const quickReactions = ["👍", "❤️", "😂", "😮", "😢", "🎉"];

function namedMessage(actor, message, counts, reactionOpen) {
  const { $key: key, issuer, text } = message;
  return {
    key,
    author: issuer === actor ? "You" : `Member ${issuer.slice(-8)}`,
    shortAuthor: issuer === actor ? "Y" : issuer.slice(-2).toUpperCase(),
    ownMessage: issuer === actor,
    text,
    reactionOpen,
    reactions: quickReactions.flatMap((emoji) => {
      const actors = counts?.get(emoji);
      const count = actors?.size ?? 0;
      if (!count && !reactionOpen) return [];
      const own = actors?.has(actor) ?? false;
      const description = count
        ? `, ${count} ${count === 1 ? "reaction" : "reactions"}`
        : "";
      return [{
        $key: emoji,
        messageId: key,
        emoji,
        own,
        label: `${own ? "Remove" : "Add"} ${emoji} reaction${description}`,
        display: count ? `${emoji} ${count}` : emoji,
      }];
    }),
  };
}

export function chatModel(
  view,
  { saving, room, instance, actor, replyRoot, reactionRoot, editor, canWrite },
) {
  const replies = new Map();
  const main = [];
  const crossPosts = new Set((view.mainReplies ?? []).map((row) => row.$key));
  const reactions = new Map();
  const edited = new Set(
    (view.messageEdits ?? []).map(({ messageId }) => messageId),
  );
  for (const { messageId, emoji, issuer } of view.reactions ?? []) {
    if (!reactions.has(messageId)) reactions.set(messageId, new Map());
    const group = reactions.get(messageId);
    if (!group.has(emoji)) group.set(emoji, new Set());
    group.get(emoji).add(issuer);
  }
  const present = (row) => ({
    ...namedMessage(
      actor,
      row,
      reactions.get(row.$key),
      canWrite && reactionRoot === row.$key,
    ),
    canEdit: canWrite && Array.isArray(view.messageEdits) &&
      row.issuer === actor,
    editing: canWrite && row.issuer === actor && editor === row.$key,
    edited: edited.has(row.$key),
  });
  for (const row of view.messages) {
    if (!row.replyTo || crossPosts.has(row.$key)) main.push(row);
    if (row.replyTo) {
      if (!replies.has(row.replyTo)) replies.set(row.replyTo, []);
      replies.get(row.replyTo).push(row);
    }
  }
  return {
    room,
    canWrite,
    hasMessages: main.length > 0,
    send: formModel(instance ? `send:${instance}` : "send", saving, {
      label: `Message ${room}`,
    }),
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
    $key: "archive:" + link.id,
    canRetractLink: false,
    linkId: "",
    linkTopicId: "",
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
  { actor, saving, selectedTopic, canWrite, search, topicDetail, fresh },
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
  const boardRow = waitingForDetail && fresh && !detailError
    ? all.find(({ $key }) => $key === selectedTopic) ??
      matches?.find(({ $key }) => $key === selectedTopic) ??
      supplemental.find(({ $key }) => $key === selectedTopic) ??
      (topicDetail?.key === selectedTopic ? topicDetail.link : undefined)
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
    detailScreen: selectedTopic !== undefined,
    searchQuery: search?.query ?? "",
    file: formModel("file", saving),
    searchForm: formModel("topic-search", saving || Boolean(search?.loading)),
    searching: Boolean(search),
    searchNotice,
    topicNotice: detailError ??
      (waitingForDetail && !preview ? "Loading topic…" : ""),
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
    const backlinks = (current.backlinks ?? current.archive?.backlinks ?? [])
      .map((backlink) => item({ ...backlink, $key: backlink.key }));
    const choices = all.filter(({ $key }) => $key !== key && !linked.has($key))
      .map(item);
    model.detail.push({
      key,
      title: item(current).label,
      body: current.body,
      bodyParts: (current.bodyParts ?? []).map((part) => ({
        $key: part.key,
        text: part.text,
        link: Number.isSafeInteger(part.number) && part.number > 0,
        routeNumber: String(part.number ?? ""),
      })),
      heading: current.title,
      badge: `#${current.number}`,
      byline: [
        current.archive?.authorName
          ? "Started by " + current.archive.authorName
          : current.authorship
          ? "Started by " + current.authorship
          : "",
        dateLabel(current.archive?.createdAt ?? current.discussion?.createdAt),
      ].filter(Boolean).join(" · "),
      canEdit: canWrite && current.canEdit === true,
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
      archiveLinks: [
        ...(current.archive?.links ?? []).map(archivalLink),
        ...(current.webLinks?.links ?? []).map((link) => ({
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
      canAddLink: !preview && canWrite && current.webLinks?.canAdd === true,
      moreWebLinks: current.webLinks?.more === true,
      backlinks,
      hasBacklinks: backlinks.length > 0,
      moreBacklinks: current.moreBacklinks === true,
      moreMentions: current.moreMentions === true,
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
    const threads = model.threads.map((
      {
        key,
        author,
        shortAuthor,
        ownMessage,
        text,
        opened,
        replyLabel,
        rootKey,
        alsoToMain,
        replies,
        reactionOpen,
        reactions,
        canEdit,
        editing,
        edited,
      },
    ) => ({
      $key: key,
      author,
      shortAuthor,
      ownMessage,
      text,
      opened,
      replyLabel,
      rootKey,
      alsoToMain,
      threadPreview: `Replying to: ${topicSnippet(text)}`,
      replies: replies.map(projected),
      reactionOpen,
      reactions,
      canEdit,
      editing,
      edited,
    }));
    return {
      room: model.room,
      hasFileDirectory: Array.isArray(view.files),
      hasMessages: model.hasMessages,
      messageLabel: model.send.label,
      threads,
      threadPanel: threads.filter((thread) =>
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
      hasBodyParts: row.bodyParts.length > 0,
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
      backlinks: row.backlinks.map(projected),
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

const fileSlots = new WeakMap();

function fileLink(file, room) {
  const link = document.createElement("a");
  link.href = "api/chat-files/" + encodeURIComponent(file.id) + "?" +
    new URLSearchParams(room);
  link.textContent = file.name;
  link.download = file.name;
  return link;
}

const fileDirectories = new WeakMap();

function bindFileDirectory(disclosure, slot, instance) {
  const status = document.createElement("p");
  status.setAttribute("role", "status");
  const list = document.createElement("ul");
  list.setAttribute("aria-label", "Room files");
  const refresh = document.createElement("button");
  refresh.type = "button";
  refresh.textContent = "Refresh files";
  refresh.className = "text-button";
  const room = instance ? { instance } : {};
  let request;
  let fresh = false;
  let signature;

  function clear() {
    request?.abort();
    request = undefined;
    slot.replaceChildren();
    list.replaceChildren();
  }

  async function load() {
    if (!disclosure.open || !disclosure.isConnected) return;
    if (!fresh) {
      status.textContent = "Reconnect to load room files.";
      slot.replaceChildren(status);
      return;
    }
    request?.abort();
    const current = new AbortController();
    request = current;
    status.textContent = "Loading files…";
    if (!slot.contains(list)) slot.append(status, list, refresh);
    try {
      const response = await fetch(
        "api/chat-files?" + new URLSearchParams(room),
        {
          signal: current.signal,
        },
      );
      if (!response.ok) throw new Error("Could not list room files.");
      const { files } = await response.json();
      if (request !== current || !disclosure.open || !disclosure.isConnected) {
        return;
      }
      list.replaceChildren(...files.map((file) => {
        const item = document.createElement("li");
        item.append(fileLink(file, room));
        return item;
      }));
      status.textContent = files.length ? "" : "No files in this room.";
    } catch {
      if (request !== current || !disclosure.open || !disclosure.isConnected) {
        return;
      }
      list.replaceChildren();
      status.textContent = "Could not list room files.";
    }
  }

  disclosure.addEventListener("toggle", () => {
    if (disclosure.open) void load();
    else clear();
  });
  refresh.addEventListener("click", () => void load());
  return (nextFresh, files) => {
    const next = files.map(({ id }) => id).join(",");
    const reload = nextFresh && (!fresh || next !== signature);
    fresh = nextFresh;
    signature = next;
    if (!fresh) {
      disclosure.open = false;
      clear();
    } else if (reload && disclosure.open) {
      void load();
    }
  };
}

function createMessageUpload(message, room) {
  const form = document.createElement("form");
  const label = document.createElement("label");
  label.textContent = "Attach a file";
  const input = document.createElement("input");
  input.type = "file";
  input.required = true;
  label.append(input);
  const send = document.createElement("button");
  send.type = "submit";
  send.textContent = "Upload";
  const status = document.createElement("span");
  status.setAttribute("role", "status");
  form.append(label, send, status);

  let id;
  let pending = false;
  input.addEventListener("change", () => {
    id = undefined;
    status.textContent = "";
  });
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const file = input.files[0];
    if (!file || pending || !form.isConnected) return;
    if (file.size === 0 || file.size > 2 * 1024 * 1024) {
      status.textContent = "Choose a non-empty file up to 2 MiB.";
      return;
    }
    id ??= crypto.randomUUID();
    pending = send.disabled = input.disabled = true;
    status.textContent = "Uploading…";
    const query = new URLSearchParams({
      ...room,
      id,
      message,
      name: file.name,
    });
    try {
      const response = await fetch("api/chat-files?" + query, {
        method: "POST",
        headers: { "Content-Type": "application/octet-stream" },
        body: file,
      });
      if (!response.ok) {
        const result = await response.json().catch(() => null);
        throw new Error(
          result?.error?.message ??
            (response.status === 413
              ? "The attachment is too large."
              : "Upload failed. Try again."),
        );
      }
      form.reset();
      id = undefined;
      status.textContent = "File uploaded.";
    } catch (error) {
      status.textContent = error.message;
    } finally {
      pending = send.disabled = input.disabled = false;
    }
  });

  return form;
}

function createFileSlot(slot, message, instance) {
  const list = document.createElement("ul");
  list.setAttribute("aria-label", "Message attachments");
  slot.append(list);
  const room = instance ? { instance } : {};
  let upload;
  let signature;
  return (files, editing) => {
    if (editing && !upload) {
      upload = createMessageUpload(message, room);
      slot.append(upload);
    } else if (!editing && upload) {
      upload.remove();
      upload = undefined;
    }
    const next = JSON.stringify(files);
    if (next === signature) return;
    signature = next;
    list.hidden = files.length === 0;
    list.replaceChildren(...files.map((file) => {
      const item = document.createElement("li");
      const endpoint = "api/chat-files/" + encodeURIComponent(file.id);
      if (["image/png", "image/jpeg", "image/gif"].includes(file.mediaType)) {
        const image = document.createElement("img");
        image.src = endpoint + "?" +
          new URLSearchParams({ ...room, preview: "true" });
        image.alt = "Preview of " + file.name;
        image.loading = "lazy";
        item.append(image);
      }
      item.append(fileLink(file, room));
      return item;
    }));
  };
}

const composerFiles = new WeakMap();
const fileLimit = 2 * 1024 * 1024;
const bundleLimit = 8 * 1024 * 1024;
const countLimit = 8;

function createComposerFiles(slot) {
  const label = document.createElement("label");
  label.textContent = "Attach files";
  const input = document.createElement("input");
  input.type = "file";
  input.multiple = true;
  label.append(input);
  const status = document.createElement("span");
  status.setAttribute("role", "status");
  const list = document.createElement("ul");
  list.setAttribute("aria-label", "Selected attachments");
  slot.append(label, status, list);
  let files = [];
  function renderSelection() {
    list.replaceChildren(...files.map((entry) => {
      const item = document.createElement("li");
      const remove = document.createElement("button");
      remove.type = "button";
      remove.textContent = "Remove " + entry.file.name;
      remove.addEventListener("click", () => {
        files = files.filter((file) => file !== entry);
        status.textContent = "";
        renderSelection();
      });
      item.append(remove);
      return item;
    }));
  }
  input.addEventListener("change", () => {
    const added = [...input.files];
    input.value = "";
    if (!added.length) return;
    if (added.some(({ size }) => size === 0 || size > fileLimit)) {
      status.textContent = "Choose nonempty files up to 2 MiB each.";
      return;
    }
    if (
      files.length + added.length > countLimit ||
      [...files.map(({ file }) => file), ...added].reduce(
          (bytes, file) => bytes + file.size,
          0,
        ) > bundleLimit
    ) {
      status.textContent = "Choose up to 8 files and 8 MiB per message.";
      return;
    }
    status.textContent = "";
    files = [
      ...files,
      ...added.map((file) => ({
        file,
        id: globalThis.crypto.randomUUID(),
      })),
    ];
    renderSelection();
  });
  return {
    read() {
      if (!files.length || slot.hidden) return;
      const selected = files;
      return {
        files: selected,
        clear() {
          const sent = new Set(selected.map(({ id }) => id));
          files = files.filter(({ id }) => !sent.has(id));
          status.textContent = "";
          renderSelection();
        },
      };
    },
    permit(writable) {
      slot.hidden = !writable;
      if (!writable && files.length) {
        files = [];
        renderSelection();
      }
    },
  };
}

export function selectedChatFiles(content, action) {
  const form = action === "send"
    ? ".chat-composer"
    : action === "reply" || action === "postReply"
    ? ".chat-thread-composer"
    : undefined;
  if (!form) return;
  const slot = content.querySelector(form + " [data-chat-compose-files]");
  return composerFiles.get(slot)?.read();
}

export function composeChatBody(event, files) {
  const header = new TextEncoder().encode(JSON.stringify({
    event,
    files: files.map(({ id, file }) => ({
      id,
      name: file.name,
      size: file.size,
    })),
  }));
  const length = new DataView(new ArrayBuffer(4));
  length.setUint32(0, header.length);
  return new Blob(
    [length.buffer, header, ...files.map(({ file }) => file)],
    { type: "application/octet-stream" },
  );
}

export function renderChatFiles(
  content,
  view,
  { instance, actor, canWrite, fresh, editor },
) {
  if (view.composeFiles) {
    for (const slot of content.querySelectorAll("[data-chat-compose-files]")) {
      if (!composerFiles.has(slot)) {
        composerFiles.set(slot, createComposerFiles(slot));
      }
      composerFiles.get(slot).permit(fresh && canWrite);
    }
  }
  if (!Array.isArray(view.files)) return;
  const directory = content.querySelector("details[data-chat-file-directory]");
  const fileList = directory?.querySelector("[data-chat-file-list]");
  if (fileList) {
    if (!fileDirectories.has(directory)) {
      fileDirectories.set(
        directory,
        bindFileDirectory(directory, fileList, instance),
      );
    }
    fileDirectories.get(directory)(fresh, view.files);
  }
  const byMessage = new Map();
  if (fresh) {
    for (const file of view.files) {
      if (!byMessage.has(file.messageId)) byMessage.set(file.messageId, []);
      byMessage.get(file.messageId).push(file);
    }
  }
  const own = new Set(
    view.messages.filter((row) => row.issuer === actor).map((row) => row.$key),
  );
  for (const slot of content.querySelectorAll(".chat-files")) {
    const key = slot.closest("[data-message]")?.dataset.message;
    if (!key) continue;
    const editing = fresh && canWrite && editor === key && own.has(key);
    if (!fileSlots.has(slot)) {
      fileSlots.set(slot, createFileSlot(slot, key, instance));
    }
    fileSlots.get(slot)(byMessage.get(key) ?? [], editing);
  }
}
