import { mountTemplate } from "./src/render/template.js";
import { models, templates } from "./src/render/workloads.js";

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
let mounted;
let subscription;

function clearTemplate() {
  mounted?.dispose();
  mounted = undefined;
  rendered = undefined;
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
  const result = await request(`api/view?${scope(name, room)}`);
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
    clearTemplate();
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
  const events = new EventSource("api/changes");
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
  const events = new EventSource(`api/subscribe?${scope(name, room)}`);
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
    worker = new Worker("./wasm-worker.js", { type: "module" });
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
  if (actor?.role !== "writer") return;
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
      receipt = await request("api/event", {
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

function roomLabel() {
  return instance
    ? record("home").view?.privateRooms?.find(({ $key }) => $key === instance)
      ?.title ?? "Private room"
    : "General";
}

function clearTopicSearch() {
  const state = record("topics");
  state.search = undefined;
  drafts.delete("topic-search");
  selectedTopic = undefined;
  if (workload === "topics") render();
}

async function searchTopics(query) {
  const state = record("topics");
  const pending = { loading: true };
  state.search = pending;
  selectedTopic = undefined;
  render();
  const params = new URLSearchParams({ query, prefix: "true" });
  try {
    const result = await request(`api/search?${params}`);
    if (state.search === pending) state.search = { hits: result.hits };
  } catch (error) {
    if (state.search === pending) state.search = { error: error.message };
  }
  if (workload === "topics") render();
}

const templateHost = {
  getDraft(key, field) {
    return drafts.get(key)?.[field];
  },
  setDraft(key, field, value) {
    if (!drafts.has(key)) drafts.set(key, Object.create(null));
    drafts.get(key)[field] = value;
  },
  saving() {
    const state = record(workload, instance);
    return Boolean(state.pending || state.retry);
  },
  action(verb, args, key) {
    if (verb === "toggleReply") {
      replyRoot = replyRoot === args.row ? undefined : args.row;
      render();
    } else if (verb === "searchTopics") {
      void searchTopics(args.query);
    } else if (verb === "clearTopicSearch") {
      clearTopicSearch();
    } else if (verb === "openTopic") {
      selectedTopic = args.row;
      render();
    } else {
      mutate(
        verb,
        args,
        key,
        verb === "file" ? clearTopicSearch : undefined,
      );
    }
  },
};

function render() {
  const state = record(workload, instance);
  if (!state.view) return;
  const pending = state.pending;
  const view = pending?.revision === state.revision
    ? pending.view ?? state.view
    : state.view;
  const saving = templateHost.saving();
  const room = workload === "fabrichat" ? roomLabel() : undefined;
  const signature = [
    view,
    saving,
    actor?.role,
    state.search,
    room,
    replyRoot,
    selectedTopic,
    view !== state.view,
  ];
  content.dataset.revision = state.revision;
  if (rendered?.every((part, index) => part === signature[index])) return;
  rendered = signature;
  const model = models[workload](view, {
    saving,
    room,
    instance,
    actor: actor?.id,
    canWrite: actor?.role === "writer",
    search: state.search,
    replyRoot,
    selectedTopic,
  });
  const focused = document.activeElement;
  if (!mounted) {
    content.replaceChildren();
    mounted = mountTemplate(content, templates[workload], model, templateHost);
  } else mounted.update(model);
  if (content.contains(focused) && document.activeElement !== focused) {
    focused.focus({ preventScroll: true });
  }
  content.dataset.viewSource = view === state.view
    ? "authoritative"
    : "prediction";
  content.removeAttribute("aria-busy");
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
  clearTemplate();
  const loading = document.createElement("p");
  loading.className = "empty";
  loading.textContent = "Loading…";
  content.replaceChildren(loading);
  render();
  if (actor) {
    subscribe(workload, instance);
    if (instance) readRoomLabel();
  }
}

function openSession() {
  const requested = new URLSearchParams(location.search).get("role");
  const read = () =>
    request(requested === "reader" ? "api/session?role=reader" : "api/session");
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
