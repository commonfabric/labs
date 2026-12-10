const pages = {
  lunch_poll: [
    "Lunch Poll",
    "Vote for places you’d enjoy or rule out places that won’t work.",
  ],
  fabrichat: [
    "FabriChat",
    "Talk in General and keep replies with their original message.",
  ],
  home: ["Home", "Edit your profile and open a room in this workspace."],
  topics: [
    "Topics",
    "File an item for discussion and connect it to related topics.",
  ],
};

const content = document.querySelector("#content");
const notice = document.querySelector("#notice");
const retryButton = document.querySelector("#notice-retry");
const connection = document.querySelector("#connection");
const records = new Map();
const drafts = new Map();
let workload;
let instance;
let predictions = 0;
let actor;
let replyRoot;
let selectedTopic;
let worker;
let rendered;
let subscription;

function element(tag, text, attrs = {}) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  for (const [name, value] of Object.entries(attrs)) {
    node.setAttribute(name, value);
  }
  return node;
}

function group(tag, children, attrs) {
  const node = element(tag, undefined, attrs);
  node.append(...children);
  return node;
}

function button(text, onClick, attrs = {}) {
  const node = element("button", text, { type: "button", ...attrs });
  if (onClick) node.addEventListener("click", onClick);
  return node;
}

function draft(key) {
  if (!drafts.has(key)) drafts.set(key, {});
  return drafts.get(key);
}

function field(key, name, label, options = {}) {
  const { multi, value = "", ...attrs } = options;
  const input = element(multi ? "textarea" : "input", undefined, {
    name,
    id: `field-${key}-${name}`,
    ...attrs,
  });
  input.value = draft(key)[name] ?? value;
  input.addEventListener("input", () => {
    draft(key)[name] = input.value;
  });
  return group("label", [element("span", label), input], { class: "field" });
}

function form(key, children, label, submit, pending) {
  const control = button(label, undefined, {
    class: "primary",
    type: "submit",
  });
  control.disabled = Boolean(pending);
  const node = group("form", [...children, control], { class: "form" });
  node.addEventListener("submit", (event) => {
    event.preventDefault();
    const values = Object.fromEntries(new FormData(node));
    submit(values, key);
  });
  return node;
}

function panel(children, className = "") {
  return group("section", children, { class: `panel ${className}` });
}

function empty(text) {
  return element("p", text, { class: "empty" });
}

function showNotice(message, failure = false, retry) {
  notice.className = failure ? "error" : "";
  if (notice.textContent !== (message ?? "")) {
    notice.textContent = message ?? "";
  }
  retryButton.hidden = !retry;
  retryButton.onclick = retry ?? null;
}

function record(name, room) {
  const key = name === "fabrichat" && room ? `fabrichat:${room}` : name;
  if (!records.has(key)) records.set(key, { revision: -1 });
  return records.get(key);
}

function isCurrent(name, room) {
  return name === workload && room === instance;
}

async function request(path, init) {
  const response = await fetch(path, init);
  const result = await response.json();
  if (!response.ok || result.ok === false) {
    const error = new Error(
      result.error?.message ?? "The server could not complete this request.",
    );
    error.refused = response.status >= 400 && response.status < 500 &&
      result.ok === false;
    throw error;
  }
  return result;
}

function scope(name, room) {
  const params = new URLSearchParams({ workload: name });
  if (room) params.set("instance", room);
  return params;
}

function acceptView(name, room, revision, { view, prediction }) {
  const state = record(name, room);
  if (revision >= state.revision) {
    state.revision = revision;
    state.view = view;
    state.prediction = prediction;
    if (isCurrent(name, room) || (name === "home" && instance)) render();
  }
}

async function refresh(name, room, expectedSubscription) {
  const result = await request(`/api/view?${scope(name, room)}`);
  if (!expectedSubscription || subscription === expectedSubscription) {
    acceptView(name, room, result.revision, result);
  }
}

function readRoomLabel() {
  // The room read has its own authorization and remains usable without a label.
  refresh("home").catch(() => {});
}

function scopedError(name, room, error) {
  if (!isCurrent(name, room)) return;
  content.removeAttribute("aria-busy");
  const state = record(name, room);
  if (error.refused) {
    state.view = undefined;
    state.prediction = undefined;
    state.revision = -1;
    rendered = undefined;
    delete content.dataset.viewSource;
    delete content.dataset.revision;
  }
  if (!state.view) content.replaceChildren();
  if (state.retry) showRetry(state);
  else showNotice(error.message, true);
}

function status(message, transport) {
  connection.textContent = message;
  if (transport) {
    connection.dataset.live = "true";
    connection.dataset.transport = transport;
  } else {
    delete connection.dataset.live;
    delete connection.dataset.transport;
  }
}

function applyDelta(previous, changes) {
  if (!Array.isArray(changes) || !changes.length) {
    throw new Error("Invalid changes");
  }
  const state = structuredClone(previous);
  for (const { path, value, remove, splice } of changes) {
    if (!Array.isArray(path) || !["view", "prediction"].includes(path[0])) {
      throw new Error("Invalid view path");
    }
    let node = state;
    for (let index = 0; index < path.length; index++) {
      const key = path[index];
      const leaf = index === path.length - 1;
      if (
        !node || typeof node !== "object" ||
        (Array.isArray(node)
          ? !Number.isSafeInteger(key) || key < 0 || key >= node.length
          : typeof key !== "string")
      ) throw new Error("Invalid view path");
      const exists = Object.hasOwn(node, key);
      if (!leaf) {
        if (!exists) throw new Error("Missing view path");
        node = node[key];
        continue;
      }
      if (remove === true) {
        if (
          !exists || Array.isArray(node) || value !== undefined ||
          splice !== undefined
        ) {
          throw new Error("Invalid view removal");
        }
        delete node[key];
        continue;
      }
      if (remove !== undefined) throw new Error("Invalid view change");
      let replacement = value;
      if (splice !== undefined) {
        const previous = exists ? node[key] : undefined;
        const { index, deleteCount, items } = splice;
        if (
          value !== undefined || !Array.isArray(previous) ||
          !Array.isArray(items) ||
          !Number.isSafeInteger(index) || index < 0 ||
          index > previous.length ||
          !Number.isSafeInteger(deleteCount) || deleteCount < 0 ||
          deleteCount > previous.length - index
        ) throw new Error("Invalid view splice");
        replacement = previous.slice(0, index).concat(
          items,
          previous.slice(index + deleteCount),
        );
      }
      if (replacement === undefined) throw new Error("Missing view value");
      Object.defineProperty(node, key, {
        value: replacement,
        writable: true,
        enumerable: true,
        configurable: true,
      });
    }
  }
  if (!state.view || typeof state.view !== "object") {
    throw new Error("Missing view");
  }
  return state;
}

function openLegacy(current) {
  const { name, room } = current;
  const read = () =>
    refresh(name, room, current).catch((error) => {
      if (subscription === current) scopedError(name, room, error);
    });
  // Older hosts provide invalidation hints; the scoped endpoint normally owns refreshes.
  const events = new EventSource("/api/changes");
  current.events = events;
  events.onopen = () => {
    if (subscription !== current) return;
    status("Live", "legacy");
    void read();
  };
  events.onmessage = ({ data }) => {
    if (subscription !== current) return;
    if (data === "*" || data === name) {
      void read();
    } else if (data === "home" && room) readRoomLabel();
  };
  events.onerror = () => {
    if (subscription === current) status("Reconnecting…");
  };
}

function subscribe(name, room, recovered = false) {
  subscription?.events?.close();
  status("Connecting…");
  const events = new EventSource(`/api/subscribe?${scope(name, room)}`);
  const current = { events, name, room };
  subscription = current;
  let base;
  let baseRevision;
  const active = () => subscription === current && current.events === events;

  async function fallback() {
    if (!active()) return;
    current.events = null;
    events.close();
    try {
      await refresh(name, room, current);
      if (subscription === current) openLegacy(current);
    } catch (error) {
      if (subscription !== current) return;
      status("Offline");
      scopedError(name, room, error);
    }
  }

  events.onopen = () => {
    base = undefined;
    baseRevision = undefined;
  };
  events.onmessage = ({ data }) => {
    if (!active()) return;
    let frame;
    try {
      frame = JSON.parse(data);
      if (!Number.isSafeInteger(frame.revision) || frame.revision < 0) {
        throw new Error("Invalid view revision");
      }
      if (
        frame.kind === "snapshot" && frame.view &&
        typeof frame.view === "object"
      ) {
        base = { view: frame.view };
        if (Object.hasOwn(frame, "prediction")) {
          base.prediction = frame.prediction;
        }
      } else if (
        frame.kind === "delta" && base && frame.base === baseRevision &&
        frame.revision > baseRevision
      ) {
        base = applyDelta(base, frame.changes);
      } else {
        throw new Error("Out-of-order view frame");
      }
      baseRevision = frame.revision;
    } catch {
      if (!recovered) subscribe(name, room, true);
      else void fallback();
      return;
    }
    acceptView(name, room, baseRevision, base);
    status("Live", "scoped");
    recovered = false;
  };
  events.onerror = () => {
    if (!active()) return;
    if (events.readyState === EventSource.CLOSED) void fallback();
    else status("Reconnecting…");
  };
}

function predict(id, action, args, state) {
  if (!state.prediction || !globalThis.Worker) return;
  if (!worker) {
    worker = new Worker("/wasm-worker.js", { type: "module" });
    worker.onerror = () => {
      worker.terminate();
      worker = undefined;
    };
    worker.onmessage = ({ data }) => {
      const lunch = record("lunch_poll");
      if (data.view) content.dataset.wasmEvaluations = ++predictions;
      if (
        lunch.pending?.id === data.id &&
        lunch.pending.revision === lunch.revision && data.view
      ) {
        lunch.pending.view = data.view;
        if (workload === "lunch_poll") render();
      }
    };
  }
  const { actor: localActor, snapshot } = state.prediction;
  worker.postMessage({ id, action, args, actor: localActor, snapshot });
}

function mutate(action, args, key, afterSave) {
  const name = workload;
  const room = instance;
  const state = record(name, room);
  if (state.pending || state.retry) return;
  const event = {
    id: crypto.randomUUID(),
    workload: name,
    action,
    args,
    instance: room,
  };
  const submitted = key ? JSON.stringify(drafts.get(key)) : undefined;

  async function send() {
    const retrying = Boolean(state.retry);
    state.retry = undefined;
    state.pending = { id: event.id, revision: state.revision };
    if (isCurrent(name, room)) {
      showNotice("Saving…");
      render();
    }
    try {
      if (name === "lunch_poll" && !retrying) {
        predict(event.id, action, args, state);
      }
    } catch {
      // The authoritative path remains available without a worker.
    }
    let receipt;
    try {
      receipt = await request("/api/event", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(event),
      });
    } catch (error) {
      state.pending = undefined;
      if (!error.refused) state.retry = send;
      if (isCurrent(name, room)) {
        if (state.retry) showRetry(state);
        else showNotice(error.message, true);
        render();
      }
      return;
    }
    if (key && submitted === JSON.stringify(drafts.get(key))) {
      drafts.delete(key);
    }
    afterSave?.();
    try {
      if (state.revision < receipt.revision) await refresh(name, room);
      if (isCurrent(name, room)) showNotice("Saved");
    } catch {
      if (isCurrent(name, room)) {
        showNotice("Saved. Reconnecting to update the view.");
      }
    } finally {
      state.pending = undefined;
      if (isCurrent(name, room)) render();
    }
  }
  void send();
}

function showRetry(state) {
  showNotice("The server did not confirm this edit.", true, state.retry);
}

function lunch(view, pending) {
  const { joined, ownVotes, ranking: rows } = view;
  const votes = new Map(
    ownVotes.map(({ optionId, color }) => [optionId, color]),
  );
  const ranking = rows.map((row, index) => {
    const color = votes.get(row.$key);
    const controls = [
      ["green", "Like"],
      ["yellow", "Neutral"],
      ["red", "Rule out"],
    ].map(([choice, label]) => {
      const control = button(
        label,
        () => mutate("cast", { optionId: row.$key, color: choice }),
        {
          class: `vote ${choice}`,
          id: `vote-${choice}-${row.$key}`,
          "aria-label": `${label} ${row.title}`,
          "aria-pressed": color === choice,
        },
      );
      control.disabled = !joined || Boolean(pending);
      return control;
    });
    return group("li", [
      element("span", String(index + 1), {
        class: "rank",
        "aria-label": `Rank ${index + 1}`,
      }),
      group("div", [
        element("h3", row.title),
        element(
          "p",
          `${row.green} liked · ${row.yellow} neutral · ${row.red} ruled out`,
          {
            class: "meta",
          },
        ),
      ]),
      group("div", controls, { class: "votes" }),
    ], { class: "option", "data-option": row.$key });
  });
  return [
    ...joined ? [] : [panel([
      element("h2", "Join the poll"),
      form(
        "join",
        [field("join", "name", "Your name", { required: "", maxlength: 80 })],
        "Join",
        (args, key) => mutate("join", args, key),
        pending,
      ),
    ], "join")],
    panel([
      element("h2", "Ranked lunch options"),
      element("p", "Fewer rule-outs rank first. Likes break ties.", {
        class: "meta",
      }),
      ranking.length
        ? group("ol", ranking, { class: "ranking" })
        : empty("No lunch options yet."),
    ]),
  ];
}

function chatMessage(message) {
  const author = message.issuer === actor?.id
    ? "You"
    : `Member ${message.issuer.slice(-8)}`;
  return group("div", [
    element("span", author, { class: "author" }),
    element("p", message.text, { class: "message-text" }),
  ], { "data-message": message.$key });
}

function roomLabel() {
  return instance
    ? record("home").view?.privateRooms?.find(({ $key }) => $key === instance)
      ?.title ?? "Private room"
    : "General";
}

function chat(view, pending, room) {
  const composer = instance ? `send:${instance}` : "send";
  const messages = view.messages;
  const roots = messages.filter((message) => !message.replyTo);
  const list = roots.map((root) => {
    const replies = messages.filter((message) => message.replyTo === root.$key);
    const opened = replyRoot === root.$key;
    const label = replies.length === 0
      ? "Reply"
      : `${replies.length} ${replies.length === 1 ? "reply" : "replies"}`;
    const children = [
      chatMessage(root),
      button(label, () => {
        replyRoot = opened ? undefined : root.$key;
        rendered = undefined;
        render();
      }, { class: "text-button", "aria-expanded": opened }),
    ];
    if (opened) {
      const key = `reply:${instance ?? "general"}:${root.$key}`;
      children.push(group("div", [
        ...replies.map(chatMessage),
        form(
          key,
          [field(key, "text", "Your reply", {
            multi: true,
            required: "",
            maxlength: 2000,
          })],
          "Send reply",
          ({ text }, draftKey) =>
            mutate("reply", {
              text,
              rootId: root.$key,
            }, draftKey),
          pending,
        ),
      ], { class: "thread" }));
    }
    return group("article", children, { class: "message" });
  });
  return [panel([
    element("h2", room),
    list.length
      ? group("div", list, { class: "messages" })
      : empty("Start the conversation."),
    form(
      composer,
      [field(composer, "text", `Message ${room}`, {
        multi: true,
        required: "",
        maxlength: 2000,
      })],
      "Send message",
      ({ text }, key) => mutate("send", { text }, key),
      pending,
    ),
  ], "chat")];
}

function home(view, pending) {
  const profile = view.profile ?? {};
  const rooms = [...view.rooms, ...view.privateRooms];
  return [group("div", [
    panel([
      element("h2", "Your profile"),
      form(
        "profile",
        [
          field("profile", "name", "Name", {
            required: "",
            maxlength: 80,
            value: profile.name,
          }),
          field("profile", "bio", "Bio", {
            multi: true,
            maxlength: 500,
            value: profile.bio,
          }),
        ],
        "Save profile",
        (args, key) => mutate("editProfile", args, key),
        pending,
      ),
    ]),
    panel([
      element("h2", "Rooms"),
      ...rooms.map((room) => {
        const active = room.$key === view.activeRoom;
        const select = button(
          active ? "Selected" : "Select",
          () => mutate("activateRoom", { roomId: room.$key }),
        );
        select.disabled = active || Boolean(pending);
        return group("div", [
          element("h3", room.title),
          group("div", [
            select,
            element("a", "Open room", {
              href: room.$key === "general"
                ? "#fabrichat"
                : `#fabrichat?instance=${encodeURIComponent(room.$key)}`,
              class: "action-link",
            }),
          ], { class: "actions" }),
        ], { class: "room" });
      }),
      ...rooms.length ? [] : [empty("No rooms are available.")],
      form(
        "room",
        [field("room", "title", "Private room name", {
          required: "",
          maxlength: 80,
        })],
        "Create private room",
        (args, key) => mutate("addRoom", args, key),
        pending,
      ),
    ]),
  ], { class: "columns" })];
}

function topics(view, pending) {
  const all = [...view.topics].sort((left, right) =>
    right.number - left.number
  );
  const current = all.find(({ $key }) => $key === selectedTopic) ?? all[0];
  function openTopic(key) {
    selectedTopic = key;
    rendered = undefined;
    render();
  }
  const list = all.map((topic) =>
    button(`#${topic.number}  ${topic.title}`, () => openTopic(topic.$key), {
      class: "topic-link",
      "aria-pressed": topic === current,
    })
  );
  const details = [];
  if (current) {
    const included = new Set(
      view.references.filter((ref) => ref.sourceId === current.$key).map((
        ref,
      ) => ref.targetId),
    );
    const related = all.filter((topic) => included.has(topic.$key));
    const choices = all.filter((topic) =>
      topic !== current && !included.has(topic.$key)
    );
    details.push(panel([
      element("h2", `#${current.number} ${current.title}`),
      element("p", current.body, { class: "message-text" }),
      element("h3", "References"),
      ...(related.length
        ? related.map((topic) =>
          button(
            `#${topic.number} ${topic.title}`,
            () => openTopic(topic.$key),
            { class: "text-button" },
          )
        )
        : [empty("No related topics yet.")]),
      ...choices.length
        ? [form(
          `ref:${current.$key}`,
          [
            group("label", [
              element("span", "Related topic"),
              group(
                "select",
                choices.map((topic) =>
                  element("option", `#${topic.number} ${topic.title}`, {
                    value: topic.$key,
                  })
                ),
                { name: "targetId" },
              ),
            ], { class: "field" }),
          ],
          "Add reference",
          ({ targetId }, key) =>
            mutate("addReference", { sourceId: current.$key, targetId }, key),
          pending,
        )]
        : [],
    ]));
  }
  details.push(panel([
    element("h2", "File a topic"),
    form(
      "file",
      [
        field("file", "title", "Title", { required: "", maxlength: 120 }),
        field("file", "body", "Description", {
          multi: true,
          required: "",
          maxlength: 4000,
        }),
      ],
      "File topic",
      (args, key) =>
        mutate("file", args, key, () => {
          selectedTopic = undefined;
        }),
      pending,
    ),
  ]));
  return [group("div", [
    panel([
      element("h2", "Board"),
      ...(list.length ? list : [empty("No topics have been filed.")]),
    ]),
    group("div", details, { class: "stack" }),
  ], { class: "columns topics" })];
}

const views = { lunch_poll: lunch, fabrichat: chat, home, topics };

function render() {
  const state = record(workload, instance);
  if (!state.view) return;
  const pending = state.pending;
  const view = pending?.revision === state.revision
    ? pending.view ?? state.view
    : state.view;
  const saving = Boolean(pending || state.retry);
  const room = workload === "fabrichat" ? roomLabel() : undefined;
  const signature = JSON.stringify([
    workload,
    instance,
    room,
    view,
    saving,
    view !== state.view,
  ]);
  content.dataset.revision = state.revision;
  if (rendered === signature) return;
  rendered = signature;
  const active = document.activeElement;
  const activeId = content.contains(active) ? active.id : null;
  const start = activeId ? active.selectionStart : null;
  const end = activeId ? active.selectionEnd : null;
  content.replaceChildren(...views[workload](view, saving, room));
  content.setAttribute(
    "data-view-source",
    view === state.view ? "authoritative" : "prediction",
  );
  content.removeAttribute("aria-busy");
  if (activeId) {
    const replacement = document.getElementById(activeId);
    replacement?.focus({ preventScroll: true });
    if (replacement && typeof start === "number" && typeof end === "number") {
      replacement.setSelectionRange(start, end);
    }
  }
}

function route() {
  const [hash, search] = location.hash.slice(1).split("?", 2);
  const query = new URLSearchParams(location.search);
  const requested = hash || query.get("plan");
  workload = Object.hasOwn(pages, requested) ? requested : "lunch_poll";
  instance = workload === "fabrichat"
    ? (hash ? new URLSearchParams(search) : query).get("instance") || undefined
    : undefined;
  replyRoot = undefined;
  const state = record(workload, instance);
  const [title, description] = pages[workload];
  document.title = `${title} · Common Fabric`;
  document.querySelector("#title").textContent = title;
  document.querySelector("#description").textContent = description;
  for (const link of document.querySelectorAll("nav [data-workload]")) {
    if (link.dataset.workload === workload) {
      link.setAttribute("aria-current", "page");
    } else link.removeAttribute("aria-current");
  }
  if (state.retry) showRetry(state);
  else showNotice(state.pending ? "Saving…" : undefined);
  delete content.dataset.viewSource;
  delete content.dataset.revision;
  content.setAttribute("aria-busy", "true");
  content.replaceChildren(empty("Loading…"));
  rendered = undefined;
  render();
  if (actor) {
    subscribe(workload, instance);
    if (instance) readRoomLabel();
  }
}

function openSession() {
  const read = () => request("/api/session");
  // First visits in this profile share the session cookie across tabs.
  return navigator.locks
    ? navigator.locks.request("commonfabric-row-session", read)
    : read();
}

addEventListener("hashchange", route);
route();
try {
  ({ actor } = await openSession());
  subscribe(workload, instance);
  if (instance) readRoomLabel();
} catch (error) {
  status("Offline");
  content.removeAttribute("aria-busy");
  showNotice(error.message, true);
}
