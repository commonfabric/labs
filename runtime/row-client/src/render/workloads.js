// Browser template bundle for the four deployed row projections.
import { each, node, slot, when, within } from "./template.js";

const cls = (name) => ({ class: name });
const text = (tag, value, attrs = {}) => node(tag, attrs, [value]);
const panel = (children, className = "panel") =>
  node("section", cls(className), children);
const empty = (message) => text("p", message, cls("empty"));
const action = (verb, args) => ({ action: { verb, args } });
const command = (label, attrs, verb, args) =>
  node("button", { type: "button", ...attrs }, [label], action(verb, args));

function form(verb, label, fields, args) {
  return node("form", cls("form"), [
    ...fields,
    text("button", label, {
      type: "submit",
      class: "primary",
      disabled: slot("saving"),
    }),
  ], action(verb, args));
}

function field(name, label, maximum, { multi = false, required = false } = {}) {
  const attrs = { name, maxlength: maximum };
  if (required) attrs.required = "";
  return node("label", cls("field"), [
    text("span", label),
    node(multi ? "textarea" : "input", attrs, [], { field: name }),
  ]);
}

const vote = command(
  slot("label"),
  {
    class: slot("style"),
    id: slot("id"),
    "aria-label": slot("description"),
    "aria-pressed": slot("selected"),
    disabled: slot("disabled"),
  },
  "cast",
  { optionId: slot("optionId"), color: slot("color") },
);
const rankedOption = node(
  "li",
  { class: "option", "data-option": slot("key") },
  [
    text("span", slot("rank"), {
      class: "rank",
      "aria-label": slot("rankDescription"),
    }),
    node("div", {}, [
      text("h3", slot("title")),
      text("p", slot("tally"), cls("meta")),
    ]),
    node("div", cls("votes"), [each(slot("votes"), vote)]),
  ],
);
const lunchPoll = [
  when(slot("unjoined"), [panel([
    text("h2", "Join the poll"),
    within(
      slot("join"),
      form("join", "Join", [
        field("name", "Your name", 80, { required: true }),
      ]),
    ),
  ], "panel join")]),
  panel([
    text("h2", "Ranked lunch options"),
    text("p", "Fewer rule-outs rank first. Likes break ties.", cls("meta")),
    when(slot("hasOptions"), [
      node("ol", cls("ranking"), [each(slot("rows"), rankedOption)]),
    ], [empty("No lunch options yet.")]),
  ]),
];

const message = node("div", { "data-message": slot("key") }, [
  text("span", slot("author"), cls("author")),
  text("p", slot("text"), cls("message-text")),
]);
const thread = node("article", cls("message"), [
  message,
  command(
    slot("replyLabel"),
    { class: "text-button", "aria-expanded": slot("opened") },
    "toggleReply",
    { row: slot("key") },
  ),
  when(slot("opened"), [node("div", cls("thread"), [
    each(slot("replies"), message),
    when(slot("canWrite"), [within(
      slot("reply"),
      form("reply", "Send reply", [
        field("text", "Your reply", 2000, { multi: true, required: true }),
      ], { rootId: slot("rootId") }),
    )]),
  ])]),
]);
const fabriChat = [panel([
  text("h2", slot("room")),
  when(slot("hasMessages"), [
    node("div", cls("messages"), [each(slot("threads"), thread)]),
  ], [empty("Start the conversation.")]),
  when(slot("canWrite"), [within(
    slot("send"),
    form("send", "Send message", [
      field("text", slot("label"), 2000, { multi: true, required: true }),
    ]),
  )]),
], "panel chat")];

const room = node("div", cls("room"), [
  text("h3", slot("title")),
  node("div", cls("actions"), [
    when(slot("canWrite"), [
      command(slot("selection"), { disabled: slot("locked") }, "activateRoom", {
        roomId: slot("key"),
      }),
    ]),
    text("a", "Open room", { href: slot("link"), class: "action-link" }),
  ]),
]);
const home = [node("div", cls("columns"), [
  panel([
    text("h2", "Your profile"),
    when(slot("canWrite"), [within(
      slot("profile"),
      form("editProfile", "Save profile", [
        field("name", "Name", 80, { required: true }),
        field("bio", "Bio", 500, { multi: true }),
      ]),
    )], [text("p", slot("profileSummary"), cls("meta"))]),
  ]),
  panel([
    text("h2", "Rooms"),
    each(slot("rooms"), room),
    when(slot("emptyRooms"), [empty("No rooms are available.")]),
    when(slot("canWrite"), [within(
      slot("addRoom"),
      form("addRoom", "Create private room", [
        field("title", "Private room name", 80, { required: true }),
      ]),
    )]),
  ]),
])];

const topicButton = command(
  slot("label"),
  { class: "topic-link", "aria-pressed": slot("selected") },
  "openTopic",
  { row: slot("key") },
);
const reference = command(slot("label"), cls("text-button"), "openTopic", {
  row: slot("key"),
});
const topicDetail = panel([
  text("h2", slot("title")),
  text("p", slot("body"), cls("message-text")),
  text("h3", "References"),
  when(slot("hasReferences"), [each(slot("references"), reference)], [
    empty("No related topics yet."),
  ]),
  when(slot("canReference"), [
    within(
      slot("addReference"),
      form("addReference", "Add reference", [
        node("label", cls("field"), [
          text("span", "Related topic"),
          node("select", { name: "targetId" }, [
            each(
              slot("choices"),
              text("option", slot("label"), { value: slot("key") }),
            ),
          ]),
        ]),
      ], { sourceId: slot("sourceId") }),
    ),
  ]),
]);
const topics = [node("div", cls("columns topics"), [
  panel([
    text("h2", "Board"),
    within(
      slot("searchForm"),
      form("searchTopics", "Search", [
        field("query", "Search topics", 500, { required: true }),
      ]),
    ),
    text("p", slot("searchNotice"), { class: "meta", role: "status" }),
    when(slot("searching"), [
      command("Clear search", cls("text-button"), "clearTopicSearch"),
    ]),
    when(slot("hasTopics"), [each(slot("rows"), topicButton)], [
      empty(slot("emptyNotice")),
    ]),
  ]),
  node("div", cls("stack"), [
    text("p", slot("topicNotice"), { class: "meta", role: "status" }),
    each(slot("detail"), topicDetail),
    when(slot("canWrite"), [panel([
      text("h2", "File a topic"),
      within(
        slot("file"),
        form("file", "File topic", [
          field("title", "Title", 120, { required: true }),
          field("body", "Description", 4000, { multi: true, required: true }),
        ]),
      ),
    ])]),
  ]),
])];

export const templates = {
  lunch_poll: lunchPoll,
  fabrichat: fabriChat,
  home,
  topics,
};

const formModel = (formKey, saving, fields = {}) => ({
  formKey,
  saving,
  ...fields,
});
const choices = [["green", "Like"], ["yellow", "Neutral"], ["red", "Rule out"]];

function lunchModel(view, { saving, canWrite }) {
  const ownVotes = new Map(
    view.ownVotes.map(({ optionId, color }) => [optionId, color]),
  );
  return {
    unjoined: !view.joined && canWrite,
    hasOptions: view.ranking.length > 0,
    join: formModel("join", saving),
    rows: view.ranking.map((
      { $key: key, title, green, yellow, red },
      index,
    ) => ({
      key,
      title,
      rank: index + 1,
      rankDescription: `Rank ${index + 1}`,
      tally: `${green} liked · ${yellow} neutral · ${red} ruled out`,
      votes: choices.map(([color, label]) => ({
        key: color,
        color,
        label,
        optionId: key,
        id: `vote-${color}-${key}`,
        style: `vote ${color}`,
        description: `${label} ${title}`,
        selected: ownVotes.get(key) === color,
        disabled: !view.joined || saving || !canWrite,
      })),
    })),
  };
}

function namedMessage(actor, message) {
  const { $key: key, issuer, text } = message;
  return {
    key,
    author: issuer === actor ? "You" : `Member ${issuer.slice(-8)}`,
    text,
  };
}

function chatModel(
  view,
  { saving, room, instance, actor, replyRoot, canWrite },
) {
  const replies = new Map();
  const roots = [];
  for (const row of view.messages) {
    if (!row.replyTo) roots.push(row);
    else {
      if (!replies.has(row.replyTo)) replies.set(row.replyTo, []);
      replies.get(row.replyTo).push(namedMessage(actor, row));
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
        replies: rows,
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

function homeModel(view, { saving, canWrite }) {
  const rows = [...view.rooms, ...view.privateRooms];
  return {
    canWrite,
    profileSummary: view.profile?.name ?? "No profile has been set.",
    emptyRooms: rows.length === 0,
    rooms: rows.map(({ $key: key, title }) => ({
      key,
      title,
      canWrite,
      selection: view.activeRoom === key ? "Selected" : "Select",
      locked: view.activeRoom === key || saving,
      link: key === "general"
        ? "#fabrichat"
        : `#fabrichat?instance=${encodeURIComponent(key)}`,
    })),
    profile: formModel("profile", saving, { defaults: view.profile ?? {} }),
    addRoom: formModel("room", saving),
  };
}

function topicModel(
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

export const models = {
  lunch_poll: lunchModel,
  fabrichat: chatModel,
  home: homeModel,
  topics: topicModel,
};
