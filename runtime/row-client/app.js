import { sharedChatPanel } from "./src/shared-chat.js";
import {
  mountTemplate,
  shellRouteKey,
  showShellTabs,
} from "./src/render/template.js";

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
const catalogDetails = document.querySelector("#installed-patterns");
const catalogNav = document.querySelector("#pattern-catalog");
const addressSpace = document.querySelector("base[data-row-space]")?.dataset
  .rowSpace;
const records = new Map();
const drafts = new Map();
let workload;
let shellPath;
let instance;
let actor;
let replyRoot;
let replyOpener;
let reactionRoot;
let chatEditor;
let selectedTopic;
let topicBoardScroll = 0;
let worker;
let rendered;
let mounted;
let subscription;
let routeGeneration = 0;
let searchStream;
let searchWorker;
let searchProbe = 0;
let topicStream;
let installed;
let catalogRequest;
let legacyTemplates;
let addressModule;
let addressDestination;
let addressGeneration = 0;

const hintedModules = new Set();
const initialNavigation = performance.getEntriesByType("navigation")[0];
let firstPreload =
  navigator.onLine && initialNavigation?.type !== "back_forward"
    ? document.querySelector("link[data-row-first]")?.href
    : undefined;
let firstDocument = document.querySelector("#row-first-document");
let firstFrameEpoch = 0;
const startupPatterns = new Map(
  Array.from(
    document.querySelectorAll('nav[aria-label="Workspace"] [data-workload]'),
    (link) => [link.dataset.workload, link.dataset.renderer],
  ),
);

const builtIn = (name) => Object.hasOwn(pages, name);
const validPatternId = (id) =>
  typeof id === "string" && /^[a-z0-9_-]{1,64}$/.test(id);

function catalog() {
  return catalogRequest ??= request("api/catalog").then(({ patterns }) =>
    patterns.filter(({ id, title }) =>
      validPatternId(id) && typeof title === "string"
    )
  ).finally(() => {
    catalogRequest = undefined;
  });
}

function highlightRoute() {
  for (const link of document.querySelectorAll("nav [data-workload]")) {
    if (link.dataset.workload === workload) {
      link.setAttribute("aria-current", "page");
    } else link.removeAttribute("aria-current");
  }
}

catalogDetails.addEventListener("toggle", async () => {
  if (!catalogDetails.open) return;
  try {
    const links = (await catalog()).filter(({ id }) => !startupPatterns.has(id))
      .map(
        ({ id, title }) => {
          const link = document.createElement("a");
          link.href = "#" + id;
          link.dataset.workload = id;
          link.textContent = title;
          return link;
        },
      );
    catalogNav.replaceChildren(
      ...(links.length ? links : ["No additional patterns installed."]),
    );
    highlightRoute();
  } catch {
    catalogNav.textContent = "The pattern catalog is unavailable.";
  }
});

function clearTemplate() {
  replyOpener = undefined;
  mounted?.dispose();
  mounted = undefined;
  rendered = undefined;
  delete content.dataset.wasmEvaluations;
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
  const response = await fetch(path, { cache: "no-store", ...init });
  const result = await response.json();
  if (!response.ok || result.ok === false) {
    const error = new Error(
      result.error?.message ?? "The server could not complete this request.",
    );
    error.status = response.status;
    error.refused = response.status >= 400 && response.status < 500 &&
      result.ok === false;
    throw error;
  }
  return result;
}

const showSharedChat = sharedChatPanel(
  document.querySelector("#shared-chat"),
  request,
);

function scope(name, room) {
  const params = new URLSearchParams({ workload: name });
  if (room) params.set("instance", room);
  return params;
}

function predictionBinding(offer) {
  if (
    !offer || offer.actor?.role !== "writer" ||
    typeof offer.actor.id !== "string"
  ) return;
  const held = offer.held;
  const snapshot = offer.snapshot;
  const digest = held?.digest ?? offer.digest;
  if (
    typeof digest !== "string" || !/^[0-9a-f]{64}$/.test(digest) ||
    Boolean(held) === Boolean(snapshot)
  ) return;
  return {
    digest,
    identity: JSON.stringify([
      offer.actor.id,
      digest,
      held ?? null,
      offer.time ?? null,
    ]),
  };
}

function matchesPredictionDescriptor(name, digest) {
  const descriptor = installed?.descriptor;
  return descriptor?.id === name && descriptor.digest === digest;
}

function acceptView(name, room, revision, { view, prediction }, fresh = false) {
  const state = record(name, room);
  if (revision >= state.revision) {
    if (fresh) state.fresh = true;
    state.revision = revision;
    state.view = view;
    if (
      state.pending &&
      (
        state.pending.revision !== revision ||
        predictionBinding(state.prediction)?.identity !==
          predictionBinding(prediction)?.identity
      )
    ) {
      state.pending.view = undefined;
      state.pending.predictionStopped = true;
    }
    state.prediction = prediction;
    if (isCurrent(name, room) || (name === "home" && instance)) render();
    if (
      name === "topics" && workload === name && topicDiscussionBehind(state)
    ) {
      void openTopic(selectedTopic, false);
    }
  }
}

async function refresh(name, room, expectedSubscription) {
  const result = await request(`api/view?${scope(name, room)}`);
  if (!expectedSubscription || subscription === expectedSubscription) {
    acceptView(
      name,
      room,
      result.revision,
      result,
      Boolean(expectedSubscription),
    );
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
  state.fresh = false;
  if (error.refused) {
    if (name === "fabrichat" && room?.startsWith("shared:")) {
      showSharedChat(true);
    }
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
  render();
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

function disconnected(name, room, message) {
  if (!isCurrent(name, room)) return;
  status(message);
  const state = record(name, room);
  state.fresh = false;
  if (state.pending) {
    state.pending.view = undefined;
    state.pending.predictionStopped = true;
  }
  if (name === "home" || room || !builtIn(name)) {
    state.view = undefined;
    state.prediction = undefined;
    state.revision = -1;
    clearTemplate();
    delete content.dataset.viewSource;
    delete content.dataset.revision;
    const message = document.createElement("p");
    message.className = "empty";
    message.textContent = "Reconnect to see this view.";
    content.replaceChildren(message);
  } else render();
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
    if (subscription === current) disconnected(name, room, "Reconnecting…");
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
    if (!active() || !navigator.onLine) return;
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
        if (
          frame.actor &&
          (frame.actor.id !== actor?.id || frame.actor.role !== actor?.role)
        ) {
          events.close();
          closeTopicSearch();
          closeTopicStream();
          subscription = undefined;
          actor = undefined;
          records.clear();
          drafts.clear();
          disconnected(name, room, "Reconnecting…");
          clearTemplate();
          content.replaceChildren();
          delete content.dataset.revision;
          delete content.dataset.viewSource;
          void boot(name, room, ++routeGeneration);
          return;
        }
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
      disconnected(name, room, "Reconnecting…");
      if (!recovered) subscribe(name, room, true);
      else void fallback();
      return;
    }
    acceptView(name, room, baseRevision, base, true);
    status("Live", "scoped");
    recovered = false;
  };
  events.onerror = () => {
    if (!active()) return;
    disconnected(name, room, navigator.onLine ? "Reconnecting…" : "Offline");
    if (navigator.onLine && events.readyState === EventSource.CLOSED) {
      void fallback();
    }
  };
}

function predict(name, room, id, action, args, state) {
  const offer = state.prediction;
  const binding = predictionBinding(offer);
  if (
    !binding || !globalThis.Worker || actor?.role !== "writer" ||
    offer.actor.id !== actor.id ||
    !matchesPredictionDescriptor(name, binding.digest) ||
    !installed.descriptor.verbs.some((verb) => verb.name === action)
  ) return;

  const held = offer.held;
  let snapshot = offer.snapshot;
  if (held) {
    if (room || !Object.hasOwn(held.actions, action)) return;
    const rows = state.view?.[held.output];
    const key = args[held.actions[action]];
    if (
      !Array.isArray(rows) || typeof key !== "string" ||
      !rows.some((row) => row.$key === key)
    ) return;
    const entries = rows.map(({ $key, ...row }) => [$key, row]);
    const relation = Object.fromEntries(entries);
    if (Object.keys(relation).length !== rows.length) return;
    snapshot = { [held.relation]: relation };
  }

  state.pending.prediction = binding.identity;
  const sent = worker ??= new Worker("./wasm-worker.js", { type: "module" });
  sent.onerror = () => {
    if (worker !== sent) return;
    sent.terminate();
    worker = undefined;
  };
  sent.onmessage = ({ data }) => {
    if (worker !== sent || data.kind !== "prediction") return;
    const { name, room } = data;
    const selected = record(name, room);
    const current = predictionBinding(selected.prediction);
    if (
      !data.view || !selected.fresh || !isCurrent(name, room) ||
      selected.pending?.id !== data.id || selected.pending.predictionStopped ||
      selected.pending.revision !== selected.revision ||
      data.revision !== selected.revision ||
      actor?.role !== "writer" ||
      data.actorId !== actor.id ||
      data.actorId !== selected.prediction?.actor?.id ||
      data.digest !== current?.digest ||
      selected.pending.prediction !== current?.identity ||
      !matchesPredictionDescriptor(name, data.digest)
    ) return;
    selected.pending.view = data.view;
    selected.wasmEvaluations = (selected.wasmEvaluations ?? 0) + 1;
    render();
  };
  sent.postMessage({
    kind: "prediction",
    id,
    name,
    room,
    action,
    args,
    actor: offer.actor,
    snapshot,
    time: offer.time,
    digest: binding.digest,
    revision: state.revision,
  });
}

function mutate(action, args, key, afterSave, attachmentDraft) {
  if (actor?.role !== "writer") return;
  const name = workload;
  const room = instance;
  const state = record(name, room);
  if (!state.fresh || state.pending || state.retry) return;
  const event = {
    id: crypto.randomUUID(),
    workload: name,
    action,
    args,
    instance: room,
  };
  const submitted = key ? JSON.stringify(drafts.get(key)) : undefined;

  async function send() {
    if (!state.fresh) return;
    const retrying = Boolean(state.retry);
    state.retry = undefined;
    state.pending = { id: event.id, revision: state.revision };
    if (isCurrent(name, room)) {
      showNotice("Saving…");
      render();
    }
    try {
      if (!retrying && !attachmentDraft) {
        predict(name, room, event.id, action, args, state);
      }
    } catch {
      // The authoritative path remains available without a worker.
    }
    let receipt;
    try {
      const body = attachmentDraft
        ? attachmentDraft.body(event, attachmentDraft.files)
        : JSON.stringify(event);
      receipt = await request(
        attachmentDraft ? "api/chat-compose" : "api/event",
        {
          method: "POST",
          headers: {
            "Content-Type": attachmentDraft
              ? "application/octet-stream"
              : "application/json",
          },
          body,
        },
      );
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
    attachmentDraft?.clear();
    afterSave?.(receipt);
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

function roomLabel(view) {
  return instance
    ? view.roomTitle ?? record("home").view?.privateRooms?.find(({ $key }) =>
      $key === instance
    )
      ?.title ??
      "Private room"
    : "General";
}

// Undefined is the board. Null names a malformed detail URL.
function linkedTopic() {
  if (addressSpace) return addressDestination?.topic;
  const [page, query] = location.hash.slice(1).split("?", 2);
  if (page !== "topics") return;
  const numbers = new URLSearchParams(query).getAll("number");
  if (!numbers.length) return;
  const [number] = numbers;
  return numbers.length === 1 &&
      /^[1-9]\d*$/.test(number) && Number.isSafeInteger(Number(number))
    ? "[" + number + "]"
    : null;
}

function showTopicScreen(key) {
  closeTopicStream();
  const state = record("topics");
  selectedTopic = key;
  if (key !== undefined) closeTopicSearch();
  if (key) {
    void openTopic(key, false);
  } else {
    state.topicDetail = key === null
      ? { key, error: "Unknown topic" }
      : undefined;
    if (
      key === undefined && state.search?.query !== undefined && !searchStream
    ) {
      searchTopics(state.search.query, true);
    }
    render();
  }
}

function closeTopicSearch() {
  searchStream?.close();
  searchStream = undefined;
}

function clearTopicSearch() {
  closeTopicStream();
  const state = record("topics");
  closeTopicSearch();
  state.search = undefined;
  state.topicDetail = undefined;
  drafts.delete("topic-search");
  selectedTopic = undefined;
  if (workload === "topics") {
    mounted?.resetLocalForm?.("searchTopics");
    render();
  }
}

function setTopicPage(more) {
  const state = record("topics");
  const paging = state.view?.topicPaging;
  if (!state.fresh || !paging || !(more ? paging.more : paging.fewer)) return;
  const shown = more ? paging.shown + paging.pageSize : paging.pageSize;
  void request("api/topics/page", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ shown }),
  }).catch((error) => {
    if (workload === "topics") showNotice(error.message, true);
  });
}

function searchTopics(query, resume = false) {
  const state = record("topics");
  if (!state.fresh) return;
  closeTopicSearch();
  if (!resume) {
    closeTopicStream();
    selectedTopic = undefined;
    state.topicDetail = undefined;
  }
  const params = new URLSearchParams({ query, prefix: "true" });
  const stream = new EventSource(`api/search/subscribe?${params}`);
  searchStream = stream;
  const active = () => searchStream === stream && workload === "topics";
  state.search = {
    ...(resume ? state.search : undefined),
    query,
    error: undefined,
    loading: true,
  };
  render();
  if (!resume && globalThis.Worker && query.length <= 512) {
    try {
      searchWorker ??= new Worker("./wasm-worker.js", { type: "module" });
      const id = ++searchProbe;
      searchWorker.onmessage = ({ data }) => {
        if (
          data.kind === "search-preview" && data.id === id && data.empty &&
          active() && state.fresh && state.search.loading
        ) {
          state.search = { query, hits: [] };
          render();
        }
      };
      searchWorker.postMessage({ kind: "search-preview", id, query });
    } catch {
      // The search subscription supplies the authoritative result.
    }
  }
  stream.onmessage = ({ data }) => {
    if (!active()) return;
    try {
      const result = JSON.parse(data);
      if (
        !Array.isArray(result.hits) ||
        result.actor &&
          (result.actor.id !== actor?.id || result.actor.role !== actor?.role)
      ) throw new Error("The search response could not be verified.");
      state.search = { query, hits: result.hits };
    } catch (error) {
      closeTopicSearch();
      state.search = { query, error: error.message };
    }
    render();
  };
  stream.onerror = async () => {
    if (!active()) return;
    if (stream.readyState !== EventSource.CLOSED) {
      state.search = { ...state.search, error: "Reconnecting to search…" };
      render();
      return;
    }
    try {
      const result = await request(`api/search?${params}`);
      if (active()) state.search = { query, hits: result.hits };
    } catch (error) {
      if (active()) state.search = { query, error: error.message };
    } finally {
      if (active()) {
        closeTopicSearch();
        render();
      }
    }
  };
}

// A comment can bring an off-window topic back into the first 50.
function topicDiscussionBehind(state) {
  if (topicStream || state.topicDetail?.loading) return false;
  const opened = state.topicDetail?.topic;
  if (!opened?.discussion || opened.key !== selectedTopic) return false;
  const visible = state.view?.topics.find((row) => row.$key === opened.key);
  const seen = opened.discussion.commentRevision;
  return typeof seen === "number"
    ? visible?.activity?.commentRevision > seen
    : visible?.activity?.commentCount > opened.discussion.commentCount;
}

function closeTopicStream() {
  topicStream?.events.close();
  topicStream = undefined;
}

function watchTopic(key, initial) {
  if (!initial?.stamp || topicStream?.key === key) return;
  closeTopicStream();
  const params = new URLSearchParams({ key, seen: initial.stamp });
  const events = new EventSource("api/topic/subscribe?" + params);
  topicStream = { key, events };
  const active = () =>
    topicStream?.events === events &&
    workload === "topics" && selectedTopic === key;
  const update = (detail) => {
    record("topics").topicDetail = detail;
    render();
  };
  events.onmessage = ({ data }) => {
    if (!active()) return;
    let frame;
    try {
      frame = JSON.parse(data);
    } catch {
      frame = null;
    }
    if (frame?.unavailable === true) {
      closeTopicStream();
      update({ key, error: "Topic unavailable" });
    } else if (frame?.ready === true && frame.stamp === initial.stamp) {
      update(initial);
    } else if (frame?.topic?.key === key && typeof frame.stamp === "string") {
      update(frame);
    } else {
      closeTopicStream();
      update({ key, error: "The topic update could not be verified." });
    }
  };
  events.onerror = () => {
    if (!active()) return;
    if (events.readyState === EventSource.CLOSED) {
      closeTopicStream();
      update({
        key,
        error: "Live topic updates stopped. Reopen this topic to reconnect.",
      });
    } else {
      update({ key, error: "Reconnecting to topic…" });
    }
  };
}

async function openTopic(key, navigate = true) {
  if (navigate) {
    const number = key.match(/^\[([1-9]\d*)\]$/)?.[1];
    if (number && addressSpace && addressModule) {
      visitPath(addressModule.topicPath(addressSpace, number));
    } else if (number) location.hash = "topics?number=" + number;
    return;
  }
  const state = record("topics");
  selectedTopic = key;
  const previous = state.topicDetail?.topic;
  const linked = previous?.mentions?.find((row) => row.key === key) ??
    previous?.backlinks?.find((row) => row.key === key);
  const pending = {
    key,
    loading: true,
    topic: previous?.key === key ? previous : undefined,
    // A link in the open discussion can already name an off-window topic.
    link: linked && { $key: key, number: linked.number, title: linked.title },
  };
  state.topicDetail = pending;
  render();
  try {
    const result = await request(`api/topic?${new URLSearchParams({ key })}`);
    if (state.topicDetail === pending) {
      state.topicDetail = result;
      if (workload === "topics" && selectedTopic === key) {
        watchTopic(key, result);
      }
      if (topicDiscussionBehind(state)) {
        void openTopic(key, false);
        return;
      }
    }
  } catch (error) {
    if (state.topicDetail === pending) {
      state.topicDetail = { key, error: error.message };
    }
  }
  if (workload === "topics" && selectedTopic === key) {
    render();
  }
}

function toggleReply(root) {
  if (replyRoot === root) {
    const opener = replyOpener;
    replyOpener = undefined;
    replyRoot = undefined;
    render();
    const trigger = content.contains(opener) ? opener : content.querySelector(
      `[data-message="${CSS.escape(root)}"] .chat-reply-link`,
    );
    trigger?.focus();
    return;
  }

  const focused = document.activeElement;
  replyOpener = content.contains(focused) && focused.matches(".chat-reply-link")
    ? focused
    : undefined;
  replyRoot = root;
  render();
  const thread = content.querySelector(".chat-thread");
  if (
    actor?.role === "writer" && thread && !thread.querySelector(".chat-reply")
  ) {
    const composer = thread.querySelector(
      ".chat-thread-composer textarea:enabled",
    );
    if (composer) {
      composer.focus();
      return;
    }
  }
  const heading = thread?.querySelector("h3");
  if (heading) {
    heading.tabIndex = -1;
    heading.focus();
  }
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
    return Boolean(state.pending || state.retry || !state.fresh);
  },
  action(verb, args, key) {
    if (verb === "toggleReply") {
      toggleReply(args.row);
    } else if (verb === "searchTopics") {
      searchTopics(args.query);
    } else if (verb === "clearTopicSearch") {
      clearTopicSearch();
    } else if (verb === "openTopic") {
      if (record("topics").fresh) void openTopic(args.row);
    } else {
      mutate(
        verb,
        args,
        key,
        verb === "file"
          ? clearTopicSearch
          : ["addComment", "editComment", "retractComment"].includes(verb)
          ? () => {
            if (
              workload === "topics" && selectedTopic === args.topicId &&
              topicStream?.key !== args.topicId
            ) {
              void openTopic(args.topicId, false);
            }
          }
          : undefined,
      );
    }
  },
};

function invokePresentationAction(verb, args) {
  if (
    workload === "fabrichat" && verb === "toggleReply" &&
    typeof args.row === "string"
  ) {
    templateHost.action(verb, args);
  } else if (
    workload === "fabrichat" && verb === "toggleReactionPicker" &&
    typeof args.row === "string" && actor?.role === "writer"
  ) {
    reactionRoot = reactionRoot === args.row ? undefined : args.row;
    render();
  } else if (
    workload === "fabrichat" && verb === "toggleMessageEditor" &&
    typeof args.row === "string" && actor?.role === "writer"
  ) {
    if (chatEditor) mounted?.discardDraft?.("edit-" + chatEditor);
    chatEditor = chatEditor === args.row ? undefined : args.row;
    render();
  } else if (workload === "topics") {
    if (verb === "searchTopics" && typeof args.query === "string") {
      searchTopics(args.query);
    } else if (verb === "clearTopicSearch") {
      clearTopicSearch();
    } else if (verb === "showMoreCards" || verb === "showFewerCards") {
      setTopicPage(verb === "showMoreCards");
    } else if (
      verb === "openTopic" && typeof args.row === "string" &&
      record("topics").fresh
    ) {
      void openTopic(args.row);
    }
  }
}

function visitPath(path) {
  history.pushState(null, "", path);
  route();
}

function followPath(event) {
  const link = event.currentTarget;
  if (
    event.defaultPrevented || event.button !== 0 || event.metaKey ||
    event.ctrlKey || event.shiftKey || event.altKey ||
    link.hasAttribute("download") || link.target && link.target !== "_self"
  ) return;
  event.preventDefault();
  visitPath(link.href);
}

function linkCanonicalDestinations() {
  if (!addressSpace || !addressModule) return;
  if (workload === "topics") {
    const board = content.querySelector('.topic-back[href="#topics"]');
    if (board) {
      board.href = addressModule.topicBoardPath(addressSpace);
      board.onclick = followPath;
    }
    for (const link of content.querySelectorAll('a[href^="#topics?number="]')) {
      const number = new URLSearchParams(link.hash.split("?", 2)[1]).get(
        "number",
      );
      if (number) {
        link.href = addressModule.topicPath(addressSpace, number);
        link.onclick = followPath;
      }
    }
    return;
  }
  if (workload !== "home") return;
  for (
    const link of content.querySelectorAll(
      'a[href="#fabrichat"], a[href^="#fabrichat?instance="]',
    )
  ) {
    const room = new URLSearchParams(
      link.hash.slice(link.hash.indexOf("?") + 1),
    )
      .get("instance");
    link.href = addressModule.roomPath(addressSpace, room ?? undefined);
    link.onclick = followPath;
  }
}

const pollDateLabel = new Intl.DateTimeFormat("en-US", {
  dateStyle: "full",
  timeZone: "UTC",
});

function showPollPeriod(period) {
  const label = content.querySelector("[data-poll-period]");
  if (!label || !period) return;
  // The server supplies a calendar date. UTC here formats that date without
  // shifting it into the browser's device timezone.
  const date = new Date(period.date + "T00:00:00Z");
  if (!Number.isFinite(date.valueOf())) return;
  const dateField = content.querySelector("[data-poll-visit-date]");
  if (dateField && dateField.max !== period.date) dateField.max = period.date;
  const text = pollDateLabel.format(date) + " · " + period.timezone;
  if (label.textContent !== text) label.textContent = text;
  const days = content.querySelectorAll("[data-visit-day]");
  if (days.length === 0) return;
  const visitDate = new Intl.DateTimeFormat("en-US", {
    dateStyle: "medium",
    timeZone: "UTC",
  });
  for (const day of days) {
    const calendarDay = Number(day.dataset.visitDay);
    if (!Number.isSafeInteger(calendarDay) || calendarDay <= 0) continue;
    const text = visitDate.format(calendarDay * 86_400_000);
    if (day.textContent !== text) day.textContent = text;
  }
}

function showPollVoteCount(view) {
  const count = content.querySelector("[data-poll-vote-count]");
  if (count && Array.isArray(view.ranking)) {
    const total = view.ranking.reduce(
      (sum, row) => sum + row.green + row.yellow + row.red,
      0,
    );
    const text = " · " + total + (total === 1 ? " vote today" : " votes today");
    if (Number.isSafeInteger(total) && count.textContent !== text) {
      count.textContent = text;
    }
  }
}

// Retained ballot descriptors predate the authored text list.
function archivedPollParticipants(nodes) {
  return nodes.map((node) => {
    if (node?.tag === "ol" && node.attrs?.["data-poll-participants"] === "") {
      return {
        ...node,
        children: [{
          rows: { slot: "participants" },
          textKey: "name",
          key: "$key",
          item: { tag: "li", attrs: {}, children: [{ slot: "name" }] },
        }],
      };
    }
    return Array.isArray(node?.children)
      ? { ...node, children: archivedPollParticipants(node.children) }
      : node;
  });
}

function render() {
  const state = record(workload, instance);
  if (!state.view) return;
  const pending = state.pending;
  const view = state.fresh && pending?.revision === state.revision
    ? pending.view ?? state.view
    : state.view;
  const saving = templateHost.saving();
  const busy = state.fresh && Boolean(pending);
  const room = workload === "fabrichat" ? roomLabel(view) : undefined;
  const signature = [
    view,
    saving,
    actor?.role,
    state.search,
    state.topicDetail,
    state.fresh,
    busy,
    room,
    replyRoot,
    reactionRoot,
    chatEditor,
    selectedTopic,
    view !== state.view,
  ];
  content.dataset.revision = state.revision;
  if (state.wasmEvaluations) {
    content.dataset.wasmEvaluations = state.wasmEvaluations;
  } else delete content.dataset.wasmEvaluations;
  retryButton.disabled = !state.fresh;
  if (rendered?.every((part, index) => part === signature[index])) return;
  rendered = signature;
  const context = {
    saving,
    fresh: state.fresh,
    room,
    instance,
    actor: actor?.id,
    canWrite: actor?.role === "writer",
    search: state.search,
    topicDetail: state.topicDetail,
    replyRoot,
    reactionRoot,
    editor: chatEditor,
    selectedTopic,
  };
  const focused = document.activeElement;
  if (installed?.descriptor.id === workload || !builtIn(workload)) {
    if (!installed || installed.descriptor.id !== workload) {
      rendered = undefined;
      return;
    }
    mounted ??= installed.mount(
      content,
      installed.descriptor,
      (verb, args, reset) => {
        const attachments = installed.selectedChatFiles?.(content, verb);
        mutate(verb, args, undefined, (receipt) => {
          reset?.(receipt);
          if (
            workload === "fabrichat" && verb === "setReaction" &&
            reactionRoot === args.messageId
          ) {
            reactionRoot = undefined;
            render();
          }
          if (
            workload === "fabrichat" && verb === "editMessage" &&
            chatEditor === args.messageId
          ) {
            chatEditor = undefined;
            render();
          }
          if (workload === "topics") {
            if (verb === "file") clearTopicSearch();
            else if (
              [
                "addComment",
                "editComment",
                "retractComment",
                "renameTopic",
                "editTopicBody",
              ].includes(verb) &&
              args.topicId === selectedTopic &&
              topicStream?.key !== args.topicId
            ) void openTopic(selectedTopic, false);
          }
        }, attachments && { ...attachments, body: installed.composeChatBody });
      },
      (message) => showNotice(message, true),
      installed.presentation ? invokePresentationAction : undefined,
    );
    mounted.update({
      view: installed.presentation
        ? installed.presentation(view, context)
        : view,
      canWrite: context.canWrite,
      fresh: state.fresh,
      saving,
      busy,
    });
    installed.chatFiles?.(content, view, {
      instance,
      editor: chatEditor,
      actor: actor?.id,
      canWrite: state.fresh && context.canWrite,
      fresh: state.fresh,
    });
    linkCanonicalDestinations();
    content.dataset.template = Array.isArray(installed.descriptor.template)
      ? "authored"
      : "generated";
  } else if (!legacyTemplates) {
    rendered = undefined;
    return;
  } else if (!mounted) {
    content.replaceChildren();
    mounted = mountTemplate(
      content,
      legacyTemplates.templates[workload],
      legacyTemplates.models[workload](view, context),
      templateHost,
    );
    content.dataset.template = "built-in";
  } else mounted.update(legacyTemplates.models[workload](view, context));
  if (workload === "lunch_poll") {
    showPollPeriod(state.view.period);
    showPollVoteCount(view);
  }
  showShellTabs(content, new URL(location.href), addressSpace, followPath);
  if (content.contains(focused) && document.activeElement !== focused) {
    focused.focus({ preventScroll: true });
  }
  content.dataset.viewSource = !state.fresh
    ? "stale"
    : view === state.view
    ? "authoritative"
    : "prediction";
  if (busy) content.setAttribute("aria-busy", "true");
  else content.removeAttribute("aria-busy");
}

function heading(title, description = "") {
  document.title = `${title} · Common Fabric`;
  document.querySelector("#title").textContent = title;
  document.querySelector("#description").textContent = description;
}

async function openInstalled(generation) {
  try {
    const available = await catalog();
    if (generation !== routeGeneration) return;
    if (available.length) {
      location.replace(new URL("#" + available[0].id, document.baseURI));
      return;
    }
    heading("Workspace");
    status("Connected");
    document.querySelector("#pattern-source").hidden = true;
    content.removeAttribute("aria-busy");
    const text = document.createElement("p");
    text.textContent = "No patterns installed.";
    const refresh = document.createElement("button");
    refresh.type = "button";
    refresh.textContent = "Refresh";
    refresh.onclick = route;
    content.replaceChildren(text, refresh);
  } catch (error) {
    if (generation === routeGeneration) showNotice(error.message, true);
  }
}

function route() {
  if (!addressSpace) {
    changeRoute();
    return;
  }
  const requestId = ++addressGeneration;
  // Only named path entry points load the shared address grammar.
  // deno-lint-ignore cf-imports/no-inline-module-import -- Keep the grammar out of hash-route boot.
  import("./src/address.js").then((module) => {
    if (requestId !== addressGeneration) return;
    const url = new URL(location.href);
    const base = new URL(document.baseURI).pathname;
    if (base !== "/" && url.pathname.startsWith(base)) {
      url.pathname = "/" + addressSpace + "/" + url.pathname.slice(base.length);
    }
    const target = module.resolveAddress(url, addressSpace);
    if (target.workload !== undefined && !validPatternId(target.workload)) {
      throw new Error("Unknown view");
    }
    addressModule = module;
    addressDestination = target;
    changeRoute();
  }).catch(() => {
    if (requestId !== addressGeneration) return;
    routeGeneration++;
    addressDestination = undefined;
    workload = undefined;
    instance = undefined;
    closeTopicSearch();
    closeTopicStream();
    subscription?.events?.close();
    subscription = undefined;
    showSharedChat(false);
    clearTemplate();
    content.replaceChildren();
    content.removeAttribute("aria-busy");
    delete content.dataset.viewSource;
    delete content.dataset.revision;
    document.querySelector("#pattern-source").hidden = true;
    heading("View unavailable");
    status("Unavailable");
    showNotice("Unknown view", true);
  });
}

function changeRoute() {
  const [hash, search] = location.hash.slice(1).split("?", 2);
  const query = new URLSearchParams(location.search);
  const requested = addressSpace
    ? addressDestination?.workload
    : hash || query.get("plan");
  const preferred = startupPatterns.has("lunch_poll")
    ? "lunch_poll"
    : startupPatterns.keys().next().value;
  const next = validPatternId(requested) ? requested : preferred;
  const locationUrl = new URL(location.href);
  const shellKey = shellRouteKey(locationUrl, addressSpace);
  if (
    next && next === workload && shellKey === shellPath &&
    record(workload, instance).fresh &&
    showShellTabs(content, locationUrl, addressSpace, followPath)
  ) return;
  shellPath = shellKey;
  if (next === "topics" && workload === "topics" && record("topics").fresh) {
    const topic = linkedTopic();
    if (topic !== selectedTopic) {
      if (selectedTopic === undefined) topicBoardScroll = globalThis.scrollY;
      showTopicScreen(topic);
      requestAnimationFrame(() => {
        if (workload !== "topics" || selectedTopic !== topic) return;
        const destination = content.querySelector(
          topic === undefined ? ".topic-board h2" : ".topic-detail",
        );
        if (destination) {
          destination.tabIndex = -1;
          destination.focus({ preventScroll: true });
        }
        globalThis.scrollTo(0, topic === undefined ? topicBoardScroll : 0);
      });
    }
    return;
  }
  workload = next;
  showSharedChat(workload === "fabrichat");
  if (!workload) {
    clearTemplate();
    closeTopicSearch();
    closeTopicStream();
    subscription?.events?.close();
    subscription = undefined;
    void openInstalled(++routeGeneration);
    return;
  }
  document.querySelector("#pattern-source").hidden = false;
  installed = undefined;
  if (workload === "topics") {
    selectedTopic = linkedTopic();
    record("topics").topicDetail = selectedTopic === null
      ? { key: null, error: "Unknown topic" }
      : undefined;
  }
  document.getElementById("pattern-source").href = "./source/" + workload;
  instance = addressSpace
    ? addressDestination?.instance
    : workload === "fabrichat"
    ? (hash ? new URLSearchParams(search) : query).get("instance") || undefined
    : undefined;
  replyRoot = undefined;
  reactionRoot = undefined;
  chatEditor = undefined;
  closeTopicSearch();
  closeTopicStream();
  subscription?.events?.close();
  subscription = undefined;
  const state = record(workload, instance);
  state.fresh = false;
  heading(...(builtIn(workload) ? pages[workload] : [workload]));
  highlightRoute();
  if (state.retry) showRetry(state);
  else showNotice(state.pending ? "Saving…" : undefined);
  delete content.dataset.viewSource;
  delete content.dataset.revision;
  delete content.dataset.template;
  content.setAttribute("aria-busy", "true");
  clearTemplate();
  const loading = document.createElement("p");
  loading.className = "empty";
  loading.textContent = "Loading…";
  content.replaceChildren(loading);
  if (
    builtIn(workload) && workload !== "home" && !instance && !state.authored
  ) {
    render();
  }
  const generation = ++routeGeneration;
  if (navigator.onLine) void boot(workload, instance, generation);
  else disconnected(workload, instance, "Offline");
}

function sessionLock(read) {
  // First visits in this profile share the session cookie across tabs.
  return navigator.locks
    ? navigator.locks.request("commonfabric-row-session", read)
    : read();
}

async function prepareRenderer(name, descriptor, current) {
  if (!builtIn(name) || Array.isArray(descriptor?.template)) {
    const [display, { mountInstalled }] = await Promise.all([
      descriptor ?? request(`api/descriptor?${scope(name)}`),
      // deno-lint-ignore cf-imports/no-inline-module-import -- Source-authored and installed patterns use this renderer.
      import("./src/render/installed.js"),
    ]);
    if (!current()) return;
    if (display.id !== name || !Array.isArray(display.verbs)) {
      throw new Error("This pattern is unavailable.");
    }
    if (!builtIn(name)) heading(display.title ?? name, display.description);
    const rendererKey = JSON.stringify(display);
    if (installed?.key === rendererKey) return;
    const wrapper = display.template?.[0];
    let presentation;
    let chatFiles;
    let selectedChatFiles;
    let composeChatBody;
    if (wrapper?.presentation) {
      if (
        wrapper.presentation !== name || !["fabrichat", "topics"].includes(name)
      ) {
        throw new Error("This presentation adapter is unavailable.");
      }
      // deno-lint-ignore cf-imports/no-inline-module-import -- Only authoring adapters that need host projections load them.
      const adapters = await import(
        "./src/render/presentation.js"
      );
      if (!current()) return;
      presentation = adapters.authoredModels[name];
      if (name === "fabrichat") {
        chatFiles = adapters.renderChatFiles;
        selectedChatFiles = adapters.selectedChatFiles;
        composeChatBody = adapters.composeChatBody;
      }
    }
    installed = {
      descriptor: presentation
        ? { ...display, template: wrapper.children }
        : name === "lunch_poll" && Array.isArray(display.template) &&
            rendererKey.includes('"data-poll-participants"')
        ? { ...display, template: archivedPollParticipants(display.template) }
        : display,
      mount: mountInstalled,
      key: rendererKey,
      presentation,
      chatFiles,
      selectedChatFiles,
      composeChatBody,
    };
    clearTemplate();
  } else if (!legacyTemplates) {
    // deno-lint-ignore cf-imports/no-inline-module-import -- Authored first screens do not load the legacy workload templates.
    legacyTemplates = await import("./src/render/workloads.js");
  }
}

function preloadRenderer(path) {
  if (hintedModules.has(path)) return;
  hintedModules.add(path);
  const link = document.createElement("link");
  link.rel = "modulepreload";
  link.href = path;
  document.head.append(link);
}

function discardFirstPreload() {
  firstDocument?.remove();
  firstDocument = undefined;
  firstPreload = undefined;
  firstFrameEpoch++;
}

async function firstFrame(params, current) {
  const documentFrame = firstDocument;
  const preload = firstPreload;
  discardFirstPreload();
  const epoch = firstFrameEpoch;
  const fresh = () =>
    current() && epoch === firstFrameEpoch &&
    location.href === initialNavigation?.name;
  if (documentFrame && fresh() && initialNavigation?.type !== "back_forward") {
    const { workload, frame } = JSON.parse(documentFrame.textContent);
    if (params.toString() === scope(workload).toString()) return frame;
  }
  if (
    fresh() &&
    preload ===
      new URL(`api/first?${params}&existing=true`, document.baseURI).href
  ) {
    try {
      // The server marks this response no-store. The document can consume
      // its one-shot preload without allowing a shared HTTP cache to keep it.
      const frame = await request(preload, { cache: "default" });
      if (fresh()) return frame;
    } catch (error) {
      if (fresh() && error.status !== 401) throw error;
    }
  }
  return sessionLock(() =>
    current() ? request(`api/first?${params}`) : undefined
  );
}

async function boot(name, room, generation) {
  status("Connecting…");
  const current = () => generation === routeGeneration && navigator.onLine;
  // Fetch public renderer code alongside the authorized first response. The
  // descriptor still determines what mounts for this caller.
  const renderer = startupPatterns.get(name);
  if (renderer || !builtIn(name)) preloadRenderer("./src/render/installed.js");
  if (renderer === "presentation") {
    preloadRenderer("./src/render/presentation.js");
  }
  const params = scope(name, room);
  const firstTopic = name === "topics" ? linkedTopic() : undefined;
  if (firstTopic) params.set("topic", firstTopic);
  const role = new URLSearchParams(location.search).get("role");
  if (role === "reader") params.set("role", role);
  try {
    let initial;
    try {
      initial = await firstFrame(params, current);
    } catch (error) {
      if (error.status !== 404 || error.message !== "Unknown asset") {
        throw error;
      }
      const path = role === "reader"
        ? "api/session?role=reader"
        : "api/session";
      const session = await sessionLock(() => request(path));
      if (!current()) return;
      const descriptor = name === "topics"
        ? await request(`api/descriptor?${scope(name)}`).catch(() => undefined)
        : undefined;
      if (!current()) return;
      await prepareRenderer(name, descriptor, current);
      if (!current()) return;
      actor = session.actor;
      if (room) readRoomLabel();
      subscribe(name, room);
      const linked = name === "topics" ? linkedTopic() : undefined;
      if (linked !== undefined) showTopicScreen(linked);
      return;
    }
    if (!initial || !current()) return;
    await prepareRenderer(name, initial.descriptor, current);
    if (!current()) return;
    if (
      actor &&
      (actor.id !== initial.actor.id || actor.role !== initial.actor.role)
    ) {
      records.clear();
      drafts.clear();
      clearTemplate();
      selectedTopic = undefined;
      replyRoot = undefined;
      reactionRoot = undefined;
      chatEditor = undefined;
    }
    actor = initial.actor;
    if (name === "topics") {
      selectedTopic = linkedTopic();
      if (firstTopic && selectedTopic === firstTopic && initial.topicDetail) {
        record(name, room).topicDetail = initial.topicDetail;
      }
    }
    record(name, room).authored = installed?.descriptor.id === name &&
      Array.isArray(installed.descriptor.template);
    acceptView(name, room, initial.revision, initial, true);
    // Paint the authorized first frame before opening the steady-state stream.
    await new Promise((resolve) =>
      requestAnimationFrame(() => requestAnimationFrame(resolve))
    );
    if (current()) {
      subscribe(name, room);
      const query = record(name, room).search?.query;
      if (name === "topics") {
        const linked = linkedTopic();
        if (linked !== undefined) {
          const detail = record(name, room).topicDetail;
          if (!detail) showTopicScreen(linked);
          else watchTopic(linked, detail);
        } else if (query !== undefined && !searchStream) {
          searchTopics(query, true);
        }
      }
    }
  } catch (error) {
    if (!current()) return;
    disconnected(name, room, "Offline");
    scopedError(name, room, error);
  }
}

function reroute() {
  discardFirstPreload();
  route();
}

addEventListener("hashchange", reroute);
addEventListener("popstate", reroute);
addEventListener("pagehide", discardFirstPreload);
addEventListener("offline", () => {
  discardFirstPreload();
  routeGeneration++;
  closeTopicSearch();
  closeTopicStream();
  subscription?.events?.close();
  subscription = undefined;
  disconnected(workload, instance, "Offline");
});
addEventListener("online", () => {
  discardFirstPreload();
  if (workload) void boot(workload, instance, ++routeGeneration);
});
route();
