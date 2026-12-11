import { sharedRoomPanel } from "./src/shared-chat.js";
import { shellRouteKey, showShellTabs } from "./src/render/template.js";

// Selected records belong to one active route, session and verified descriptor.

const numberKey = (value) =>
  /^[1-9]\d*$/.test(value) && Number.isSafeInteger(Number(value));
const stamp = (value) =>
  typeof value === "string" && /^[a-f0-9]{64}$/.test(value);

function itemParameter(format) {
  return format === "number" ? "number" : "item";
}

function selectedKey(url, workload, format, historicKey) {
  if (!format) return undefined;
  if (historicKey !== undefined) {
    return format === "number" ? historicKey : null;
  }
  const [name, query] = url.hash.slice(1).split("?", 2);
  const params = name === workload
    ? new URLSearchParams(query)
    : url.searchParams;
  const values = params.getAll(itemParameter(format));
  if (!values.length) return undefined;
  const [value] = values;
  if (values.length !== 1 || !value || /\p{Cc}/u.test(value)) {
    return null;
  }
  if (format === "number") return numberKey(value) ? `[${value}]` : null;
  return new TextEncoder().encode(value).length <= 4096 ? value : null;
}

function itemRoutes(active, request, changed) {
  let generation = 0;
  let key;
  let detail;
  let events;
  let pending;

  function stop() {
    generation++;
    pending?.abort();
    pending = undefined;
    events?.close();
    events = undefined;
  }

  function reset() {
    stop();
    key = undefined;
    detail = undefined;
  }

  function publish(value) {
    detail = value === undefined ? undefined : { ...value, key };
    changed();
  }

  const ownsFrame = (scope, frame) =>
    frame?.actor?.id === scope.actor && frame.actor.role === scope.role;
  const ownsDetail = (scope, selected, frame) =>
    ownsFrame(scope, frame) && frame.item?.key === selected &&
    stamp(frame.stamp) &&
    (!scope.childPaging || (
      Number.isSafeInteger(frame.childPage?.index) &&
      frame.childPage.index >= 0 &&
      Number.isSafeInteger(frame.childPage?.total) &&
      frame.childPage.total >= 0 &&
      Number.isSafeInteger(frame.childPage?.pageSize) &&
      frame.childPage.pageSize >= 1 && frame.childPage.pageSize <= 100
    ));
  function watch(scope, selected, initial, current) {
    const params = new URLSearchParams({
      workload: scope.workload,
      key: selected,
      seen: initial.stamp,
    });
    if (scope.childPaging) params.set("childPage", initial.childPage.index);
    const stream = new EventSource("api/item/subscribe?" + params);
    events = stream;
    stream.onmessage = ({ data }) => {
      if (!current() || events !== stream) return;
      let frame;
      try {
        frame = JSON.parse(data);
      } catch {
        frame = null;
      }
      if (
        ownsFrame(scope, frame) && frame.ready === true &&
        frame.stamp === initial.stamp
      ) {
        if (detail?.stamp !== initial.stamp) publish(initial);
      } else if (ownsDetail(scope, selected, frame)) {
        publish(frame);
        if (
          scope.childPaging && frame.childPage.index !== initial.childPage.index
        ) {
          stream.close();
          watch(scope, selected, frame, current);
        }
      } else {
        stop();
        publish({ error: "Item unavailable." });
      }
    };
    stream.onerror = () => {
      if (!current() || events !== stream) return;
      const disconnected = stream.readyState === EventSource.CLOSED;
      if (disconnected) stop();
      publish({
        error: disconnected
          ? "Live item updates stopped. Reopen this item to reconnect."
          : "Reconnecting to item…",
      });
    };
  }

  async function select(selected, seed, preview, page = 0) {
    const scope = active();
    stop();
    const turn = generation;
    key = selected;
    if (selected === undefined || selected === null || !scope) {
      publish(selected === null ? { error: "Unknown item" } : undefined);
      return;
    }
    const current = () => turn === generation && active() === scope;
    const params = new URLSearchParams({
      workload: scope.workload,
      key: selected,
    });
    if (scope.childPaging) params.set("childPage", page);
    const ready = (frame) => ownsDetail(scope, selected, frame);
    if (
      ownsFrame(scope, seed) && seed.key === selected && seed.missing === true
    ) {
      publish({ error: "Unknown item" });
      return;
    }
    try {
      let result = seed;
      if (!ready(result)) {
        const controller = new AbortController();
        pending = controller;
        const previous = detail?.item?.key === selected ? detail : undefined;
        publish({
          loading: true,
          item: previous?.item,
          childPage: previous?.childPage,
          link: preview,
        });
        result = await request("api/item?" + params, {
          signal: controller.signal,
        });
      }
      if (!current()) return;
      pending = undefined;
      if (!ready(result)) throw new Error("The item could not be verified.");
      publish(result);
      watch(scope, selected, result, current);
    } catch (error) {
      if (current()) {
        pending = undefined;
        publish({
          error: error.status === 404 ? "Unknown item" : error.message,
        });
      }
    }
  }

  return {
    get key() {
      return key;
    },
    get detail() {
      return detail;
    },
    get watching() {
      return Boolean(events);
    },
    select,
    changeChildPage(page) {
      if (!pending && active()?.childPaging && typeof key === "string") {
        void select(key, undefined, undefined, page);
      }
    },
    reset,
  };
}

const content = document.querySelector("#content");
const notice = document.querySelector("#notice");
const retryButton = document.querySelector("#notice-retry");
const connection = document.querySelector("#connection");
const catalogDetails = document.querySelector("#installed-patterns");
const catalogNav = document.querySelector("#pattern-catalog");
const addressSpace = document.querySelector("base[data-row-space]")?.dataset
  .rowSpace;
const records = new Map();
let workload;
let shellPath;
let instance;
let actor;
let replyRoot;
let related;
let relatedRead;
let relatedStream;

let replyOpener;
let itemListScroll = 0;
let itemScope;
let worker;
let rendered;
let mounted;
let subscription;
let routeGeneration = 0;
let searchStream;
let searchWorker;
let searchProbe = 0;
let installed;
let catalogRequest;
let addressModule;
let addressDestination;
let addressGeneration = 0;

const hintedModules = new Set(Array.from(
  document.querySelectorAll('link[rel="modulepreload"]'),
  (link) => link.getAttribute("href"),
));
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
    (link) => [link.dataset.workload, link],
  ),
);

const validPatternId = (id) =>
  typeof id === "string" && /^[a-z0-9_-]{1,64}$/.test(id);

const numericItemPaths = new Map();
for (const [workload, link] of startupPatterns) {
  const path = link.dataset.numericItemPath;
  if (path) numericItemPaths.set(path, workload);
}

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
  const key = JSON.stringify([name, room]);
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

const roomDirectory = sharedRoomPanel(
  document.querySelector("#shared-chat"),
  request,
  (name, instance) =>
    addressSpace && addressModule
      ? addressModule.roomPath(addressSpace, name, instance)
      : `#${name}?${new URLSearchParams({ instance })}`,
  followPath,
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

function acceptView(
  name,
  room,
  revision,
  { view, prediction, sessionDefaults },
  fresh = false,
) {
  const state = record(name, room);
  if (revision >= state.revision) {
    if (fresh) state.fresh = true;
    // The subscription repeats the first HTTP frame on connection.
    if (
      !state.localSession?.inputs.length || revision !== state.revision ||
      JSON.stringify(view) !== JSON.stringify(state.view)
    ) {
      state.view = view;
    }
    state.revision = revision;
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
    const stale = state.retainStale;
    if (
      stale && (!prediction?.snapshot || prediction.digest !== stale.digest ||
        prediction.actor?.id !== stale.actor ||
        prediction.actor?.role !== "writer")
    ) {
      state.retainStale = undefined;
    }
    state.prediction = prediction;
    if (isCurrent(name, room)) {
      if (sessionDefaults) tabSession(state, sessionDefaults);
      render();
    }
  }
}

async function refresh(name, room, expectedSubscription) {
  const generation = routeGeneration;
  const result = await request(`api/view?${scope(name, room)}`);
  if (
    generation === routeGeneration &&
    (!expectedSubscription || subscription === expectedSubscription)
  ) {
    acceptView(
      name,
      room,
      result.revision,
      result,
      Boolean(expectedSubscription),
    );
  }
}

function clearView(state) {
  state.view = undefined;
  state.prediction = undefined;
  state.retainStale = undefined;
  state.search = undefined;
  state.revision = -1;
}

function scopedError(name, room, error) {
  if (!isCurrent(name, room)) return;
  content.removeAttribute("aria-busy");
  const state = record(name, room);
  state.fresh = false;
  if (error.refused) {
    if (room?.startsWith("shared:")) void roomDirectory.refresh();
    clearView(state);
    clearItems();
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
  clearItems();
  status(message);
  const state = record(name, room);
  closePublicSearch();
  state.search = undefined;
  state.fresh = false;
  if (state.pending) {
    state.pending.view = undefined;
    state.pending.predictionStopped = true;
  }
  state.prediction = undefined;
  const stale = state.retainStale;
  if (
    !stale || room || stale.actor !== actor?.id || actor?.role !== "writer" ||
    installed?.descriptor.id !== name ||
    stale.digest !== installed.descriptor.digest
  ) {
    clearView(state);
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
    if (room || data === "*" || data === name) void read();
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
          closePublicSearch();
          clearItems();
          subscription = undefined;
          actor = undefined;
          records.clear();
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
    if (frame.kind === "snapshot") startItems(name, room, frame.actor);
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
    selected.pending.view = Object.hasOwn(selected.view, "period") &&
        !Object.hasOwn(data.view, "period")
      ? { ...data.view, period: selected.view.period }
      : data.view;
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

function mutate(
  action,
  args,
  { afterSave, attachmentDraft, afterRefusal, afterInput } = {},
) {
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
      else {
        afterRefusal?.();
        afterInput?.(false);
      }
      if (isCurrent(name, room)) {
        if (state.retry) showRetry(state);
        else showNotice(error.message, true);
        render();
      }
      return;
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
      afterInput?.(true);
      if (isCurrent(name, room)) render();
    }
  }
  void send();
  return true;
}

function showRetry(state) {
  showNotice("The server did not confirm this edit.", true, state.retry);
}

const items = itemRoutes(() => itemScope, request, render);

function clearItems() {
  clearRelated();
  itemScope = undefined;
  items.reset();
}

function startItems(name, room, viewer, seededKey, initialDetail) {
  const display = installed?.descriptor;
  if (
    !viewer || room || display?.id !== name || !display.itemRoute || itemScope
  ) return;
  const key = linkedItem(name, display.itemRoute);
  itemScope = {
    workload: name,
    actor: viewer.id,
    role: viewer.role,
    digest: display.digest,
    childPaging: display.itemChildPaging === true,
  };
  const seed = key === seededKey && initialDetail?.workload === name &&
      initialDetail.digest === display.digest
    ? initialDetail
    : undefined;
  showItemScreen(key, seed);
}

function linkedItem(name, format) {
  return selectedKey(
    new URL(location.href),
    name,
    format,
    addressDestination?.itemKey,
  );
}

function publicItemPreview(binding, state, key) {
  const row = state.view?.[binding.window]?.find((entry) => entry.$key === key);
  const hit = !row && binding.search &&
    state.search?.hits?.find((entry) => entry.key === key);
  const fromSearch = hit && Object.fromEntries(
    Object.entries(binding.search).map(([field, alias]) => [alias, hit[field]]),
  );
  const reference = !row && !fromSearch && binding.references &&
    state.view?.[binding.references]?.find((entry) => entry.key === key);
  const source = row || fromSearch || reference;
  if (source) {
    return {
      $key: key,
      ...Object.fromEntries(
        binding.fields.filter((field) => Object.hasOwn(source, field))
          .map((field) => [field, source[field]]),
      ),
    };
  }
}

function itemPreview(key) {
  const current = record(workload, instance);
  if (!current.fresh || typeof key !== "string") return undefined;
  const binding = installed?.descriptor.authoredItemView;
  const preview = binding && publicItemPreview(binding, current, key);
  if (preview) return preview;
  const hit = !binding &&
    current.search?.hits?.find((match) => match.key === key);
  if (hit) {
    return { $key: key, title: hit.title, body: hit.body, number: hit.number };
  }
  const previous = items.detail?.item;
  const link = previous?.mentions?.find((row) => row.key === key) ??
    previous?.backlinks?.find((row) => row.key === key);
  return link && { $key: key, number: link.number, title: link.title };
}

function showItemScreen(key, seed) {
  if (installed?.descriptor.publicSearch === true) {
    if (key !== undefined) closePublicSearch();
    else {
      const query = record(workload, instance).search?.query;
      if (query !== undefined && !searchStream) searchPublicRows(query, true);
    }
  }
  const page = key === items.key ? items.detail?.childPage?.index : undefined;
  void items.select(key, seed, itemPreview(key), page);
}

function itemHref(name, format, value) {
  if (!addressSpace) {
    return "#" + name + (value === undefined ? "" : "?" +
      new URLSearchParams({ [itemParameter(format)]: value }));
  }
  const path = startupPatterns.get(name)?.dataset.numericItemPath;
  if (path && format === "number" && addressModule) {
    return value === undefined
      ? addressModule.roomPath(addressSpace, name)
      : addressModule.numericItemPath(addressSpace, path, value);
  }
  const url = new URL(location.href);
  url.hash = "";
  url.search = value === undefined
    ? ""
    : new URLSearchParams({ [itemParameter(format)]: value }).toString();
  return url.href;
}

function closePublicSearch() {
  searchStream?.close();
  searchStream = undefined;
}

function clearPublicSearch() {
  const state = record(workload, instance);
  closePublicSearch();
  state.search = undefined;
  mounted?.resetLocalForm?.("searchPublicRows");
  mounted?.resetLocalForm?.("searchTopics"); // Retained presentation.
  render();
}

function setActivityPage(direction, legacy = false) {
  const name = workload;
  const room = instance;
  const state = record(name, room);
  const field = legacy ? "topicPaging" : installed?.descriptor.activityPaging;
  const paging = field && state.view?.[field];
  if (!state.fresh || room || !paging?.[direction]) return;
  const shown = direction === "more"
    ? paging.shown + paging.pageSize
    : paging.pageSize;
  void request(legacy ? "api/topics/page" : "api/activity/page", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(legacy ? { shown } : { shown, workload: name }),
  }).catch((error) => {
    if (isCurrent(name, room)) showNotice(error.message, true);
  });
}

function searchPublicRows(query, resume = false) {
  const name = workload;
  const room = instance;
  const viewer = actor;
  const state = record(name, room);
  if (!state.fresh || room || !viewer || !installed?.descriptor.publicSearch) {
    return;
  }
  closePublicSearch();
  const params = new URLSearchParams({ workload, query, prefix: "true" });
  const stream = new EventSource(`api/search/subscribe?${params}`);
  searchStream = stream;
  const active = () =>
    searchStream === stream && isCurrent(name, room) &&
    state.fresh && actor?.id === viewer.id && actor?.role === viewer.role;
  state.search = { query, loading: true };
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
      closePublicSearch();
      state.search = { query, error: error.message };
    }
    render();
  };
  stream.onerror = () => {
    if (!active()) return;
    const closed = stream.readyState === EventSource.CLOSED;
    state.search = {
      query,
      error: closed ? "Search unavailable." : "Reconnecting to search…",
    };
    if (closed) closePublicSearch();
    render();
  };
}

function openItemLink(key) {
  const format = installed?.descriptor.itemRoute;
  if (!format) return;
  const value = format === "number" ? key.match(/^\[([1-9]\d*)\]$/)?.[1] : key;
  if (!value) return;
  const href = itemHref(workload, format, value);
  if (addressSpace) visitPath(href);
  else location.hash = href.slice(1);
}

function clearRelated() {
  relatedRead?.abort();
  relatedRead = undefined;
  relatedStream?.close();
  relatedStream = undefined;
  related = undefined;
}

async function readRelated(selection, revision) {
  const pending = new AbortController();
  relatedRead = pending;
  let position = revision;
  const params = scope(selection.workload, selection.instance);
  params.set("relation", selection.relation);
  params.set("root", selection.root);
  params.set("bound", "true");
  const current = () =>
    related === selection && relatedRead === pending &&
    isCurrent(selection.workload, selection.instance) &&
    actor?.id === selection.actor && actor?.role === selection.role &&
    installed?.descriptor.digest === selection.digest && navigator.onLine;
  const display = (view, error) => {
    selection.view = view;
    selection.error = error;
    rendered = undefined;
    render();
  };
  const failed = (message) => {
    relatedStream?.close();
    relatedStream = undefined;
    display(undefined, message);
    showNotice(message, true);
  };
  const accept = (result) => {
    const binding = result.binding;
    if (
      binding?.actor?.id !== selection.actor ||
      binding.actor?.role !== selection.role ||
      binding.workload !== selection.workload ||
      binding.instance !== (selection.instance ?? null) ||
      binding.relation !== selection.relation ||
      binding.root !== selection.root ||
      binding.digest !== selection.digest || !result.view ||
      !Number.isSafeInteger(result.revision)
    ) throw new Error("The related records could not be verified.");
    if (result.revision < position) return;
    position = result.revision;
    display(result.view, undefined);
    if (selection.moveFocus) {
      selection.moveFocus = false;
      const panel = content.querySelector("[data-related-panel]");
      const focus = selection.role === "writer" &&
          !panel?.querySelector("[data-related-child]")
        ? panel?.querySelector("[data-related-focus]:enabled")
        : undefined;
      const heading = panel?.querySelector("[data-related-heading]");
      if (heading) heading.tabIndex = -1;
      (focus ?? heading)?.focus();
    }
  };
  try {
    const result = await request("api/collection-thread?" + params, {
      signal: pending.signal,
    });
    if (!current()) return;
    accept(result);
    const stream = new EventSource("api/collection-thread/subscribe?" + params);
    relatedStream = stream;
    stream.onmessage = ({ data }) => {
      if (!current() || relatedStream !== stream) return;
      try {
        const frame = JSON.parse(data);
        if (frame.unavailable) throw new Error("Related records unavailable.");
        accept(frame);
      } catch (error) {
        failed(error.message);
      }
    };
    stream.onerror = () => {
      if (!current() || relatedStream !== stream) return;
      if (stream.readyState === EventSource.CLOSED) {
        failed("Related records unavailable.");
      } else display(undefined, "Reconnecting to related records…");
    };
  } catch (error) {
    if (current()) failed(error.message);
  }
}

content.addEventListener("click", (event) => {
  const trigger = event.target.closest?.(
    "button[data-related-select], button[data-related-close]",
  );
  const relation = installed?.descriptor.relatedCollection;
  if (!relation || !trigger || !actor || !record(workload, instance).fresh) {
    return;
  }
  if (
    trigger.closest("[data-related-collection]")?.dataset.relatedCollection !==
      relation
  ) {
    return;
  }
  const root = trigger.dataset.relatedSelect;
  if (trigger.hasAttribute("data-related-close") || related?.root === root) {
    const previous = related;
    if (!previous) return;
    clearRelated();
    render();
    const opener = content.contains(previous.opener)
      ? previous.opener
      : content.querySelector(
        `button[data-related-select="${CSS.escape(previous.root)}"]`,
      );
    opener?.focus();
    return;
  }
  if (
    typeof root !== "string" || !root ||
    new TextEncoder().encode(root).length > 4096
  ) {
    return;
  }
  clearRelated();
  related = {
    root,
    relation,
    workload,
    instance,
    actor: actor.id,
    role: actor.role,
    digest: installed.descriptor.digest,
    opener: trigger,
    moveFocus: true,
  };
  render();
  void readRelated(related, record(workload, instance).revision);
});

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

function invokeLocalAction(verb, args) {
  if (verb === "searchPublicRows" && typeof args.query === "string") {
    searchPublicRows(args.query);
  } else if (verb === "clearPublicSearch") {
    clearPublicSearch();
  } else if (verb === "activityPageMore" || verb === "activityPageFewer") {
    setActivityPage(verb === "activityPageMore" ? "more" : "fewer");
  } else if (
    workload === "fabrichat" && verb === "toggleReply" &&
    typeof args.row === "string"
  ) {
    toggleReply(args.row);
  } else if (workload === "topics") {
    if (verb === "searchTopics" && typeof args.query === "string") {
      searchPublicRows(args.query);
    } else if (verb === "clearTopicSearch") {
      clearPublicSearch();
    } else if (verb === "showMoreCards" || verb === "showFewerCards") {
      setActivityPage(verb === "showMoreCards" ? "more" : "fewer", true);
    } else if (
      verb === "openTopic" && typeof args.row === "string" &&
      record("topics").fresh
    ) {
      openItemLink(args.row);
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
  const format = installed?.descriptor.itemRoute;
  if (format) {
    const parameter = itemParameter(format);
    const prefix = "#" + workload + "?" + parameter + "=";
    const board = "#" + workload;
    for (const link of content.querySelectorAll("a[href]")) {
      const raw = link.getAttribute("href");
      if (link.hasAttribute("data-item-board")) {
        link.href = itemHref(workload, format);
        if (addressSpace) link.onclick = followPath;
        continue;
      }
      const selected = link.getAttribute("data-item-key");
      if (selected === null && raw !== board && !raw.startsWith(prefix)) {
        continue;
      }
      const value = selected ??
        (raw === board
          ? undefined
          : new URLSearchParams(raw.slice(board.length + 1)).get(parameter));
      if (value === null) continue;
      link.href = itemHref(workload, format, value);
      if (addressSpace) link.onclick = followPath;
    }
    return;
  }
  if (!addressSpace || !addressModule) return;
  for (const link of content.querySelectorAll('a[href^="#"]')) {
    const [target, search] = link.hash.slice(1).split("?", 2);
    if (!validPatternId(target)) continue;
    const room = new URLSearchParams(search).get("instance");
    const boardLink = search === undefined && target !== workload &&
      startupPatterns.has(target);
    if (!(boardLink || room && addressModule.isDeclaredRoom(room))) continue;
    link.href = addressModule.roomPath(addressSpace, target, room ?? undefined);
    link.onclick = followPath;
  }
}

// The local core never sends a session event through the durable mutation path.
let sessionWorker;
let sessionWorkerInput;
function runSession(state, local, event, args, reset) {
  if (!globalThis.Worker || local.pending) return;
  const frame = state.view;
  const previous = local.snapshot;
  let worker;
  try {
    worker = sessionWorker ??= new Worker("./wasm-worker.js", {
      type: "module",
    });
  } catch {
    local.failed = true;
    showNotice(
      "This browser could not start the worker for tab-local edits.",
      true,
    );
    return;
  }
  const id = crypto.randomUUID();
  const cached = local.workerInput;
  const reuse = cached && cached.token === sessionWorkerInput &&
    cached.worker === worker &&
    (!local.inputs.length || cached.frame === frame);
  const token = reuse ? cached.token : id;
  sessionWorkerInput = token;
  local.pending = id;
  local.frame = frame;
  function done(reply) {
    worker.removeEventListener("message", receive);
    worker.removeEventListener("error", failed);
    if (local.pending !== id) return;
    local.pending = undefined;
    if (state.localSession !== local || actor?.id !== local.actor) return;
    if (local.snapshot !== previous) {
      local.frame = undefined;
      if (isCurrent(local.name, local.room)) render();
      return;
    }
    if (reply?.ok) {
      local.workerInput = { token, worker, frame };
      if (local.failed && isCurrent(local.name, local.room)) showNotice();
      local.failed = false;
      if (event) {
        local.snapshot = reply.snapshot;
      }
      if (!local.inputs.length || state.view === frame) local.view = reply.view;
      reset?.(reply);
    } else {
      if (sessionWorkerInput === token) sessionWorkerInput = undefined;
      local.failed = true;
      if (isCurrent(local.name, local.room)) {
        showNotice(
          "The tab-local action could not run. You can try it again.",
          true,
        );
      }
    }
    if (isCurrent(local.name, local.room)) render();
  }
  function receive({ data }) {
    if (data.kind === "session" && data.id === id) done(data.reply);
  }
  function failed() {
    worker.terminate();
    if (sessionWorker === worker) sessionWorker = undefined;
    done();
  }
  worker.addEventListener("message", receive);
  worker.addEventListener("error", failed);
  worker.postMessage({
    kind: "session",
    id,
    identity: local.digest,
    token,
    ...(reuse ? {} : {
      plan: local.plan,
      inputs: Object.fromEntries(
        local.inputs.map((table) => [table, frame[table]]),
      ),
    }),
    request: {
      op: event ? "event" : "read",
      actor: { id: local.actor, role: "writer" },
      snapshot: previous,
      ...(event && { id, event, args }),
    },
  });
}

function sendSessionDraft(state, local, verb, transfer, reset) {
  if (
    actor?.role !== "writer" || !state.fresh || !local?.view ||
    local.pending || state.pending || state.retry
  ) return;
  const snapshot = local.snapshot;
  const view = local.view;
  const frame = state.view;
  const draft = snapshot[transfer.relation]?.[local.actor]?.value ??
    transfer.fallback;
  function restore() {
    if (state.localSession !== local || actor?.id !== local.actor) return;
    local.snapshot = snapshot;
    if (state.view === frame) {
      local.view = view;
      return;
    }
    local.frame = undefined;
    runSession(state, local);
  }
  runSession(state, local, verb, {}, () => {
    if (!isCurrent(local.name, local.room)) {
      restore();
      return;
    }
    if (
      !mutate(verb, { $session: draft }, {
        afterSave: reset,
        afterRefusal: restore,
      })
    ) {
      restore();
    }
  });
}

function tabSession(state, defaults) {
  const descriptor = installed?.descriptor;
  if (!descriptor?.sessionPlan || descriptor.id !== workload || !actor?.id) {
    return;
  }
  let local = state.localSession;
  if (local?.digest !== descriptor.digest || local?.actor !== actor.id) {
    local = state.localSession = {
      name: workload,
      room: instance,
      digest: descriptor.digest,
      actor: actor.id,
      plan: descriptor.sessionPlan,
      inputs: descriptor.sessionInputs ?? [],
      snapshot: {},
      frame: defaults ? state.view : undefined,
      view: defaults,
    };
  }
  if (
    state.fresh && !local.failed &&
    (!local.view || (local.inputs.length && local.frame !== state.view))
  ) {
    runSession(state, local);
  }
  return local;
}

// Retained descriptors used empty elements for fields that are now bound.
function render() {
  const state = record(workload, instance);
  if (!state.view) return;
  const local = tabSession(state);
  if (local && !local.view) return;
  const pending = state.pending;
  const view = local?.view ??
    (state.fresh && pending?.revision === state.revision
      ? pending.view ?? state.view
      : state.view);
  const saving = Boolean(
    pending || local?.pending || state.retry || !state.fresh,
  );
  const busy = state.fresh && Boolean(pending || local?.pending);
  const room = instance && typeof view.roomTitle === "string"
    ? view.roomTitle
    : undefined;
  const signature = [
    view,
    saving,
    actor?.role,
    state.search,
    items.detail,
    state.fresh,
    busy,
    room,
    replyRoot,
    related,
    items.key,
    view !== state.view,
  ];
  content.dataset.revision = state.revision;
  if (state.wasmEvaluations) {
    content.dataset.wasmEvaluations = state.wasmEvaluations;
  } else delete content.dataset.wasmEvaluations;
  retryButton.disabled = !state.fresh;
  if (rendered?.every((part, index) => part === signature[index])) return;
  rendered = signature;
  const authoredItemView = Boolean(installed?.descriptor.authoredItemView);
  const itemError = items.detail?.error;
  const topicError = authoredItemView
    ? itemError
    : itemError === "Unknown item"
    ? "Unknown topic"
    : itemError === "Item unavailable."
    ? "Topic unavailable"
    : itemError;
  const fileControls = installed?.descriptor.fileControls;
  const context = {
    saving,
    fresh: state.fresh,
    filesAvailable: Boolean(
      fileControls && Array.isArray(view[fileControls.output]),
    ),
    authoredGroupedChoices:
      installed?.descriptor.authoredGroupedChoices === true,
    legacyRoomLabel: installed?.descriptor.authoredScopeLabel
      ? undefined
      : instance
      ? room ?? "Private room"
      : "General",
    instance,
    actor: actor?.id,
    canWrite: Boolean(local && !local.inputs.length) ||
      actor?.role === "writer",
    search: installed?.descriptor.authoredSearchState
      ? undefined
      : state.search,
    authoredItemView,
    authoredArchiveChildren:
      installed?.descriptor.authoredArchiveChildren === true,
    authoredPublicWindow: installed?.descriptor.authoredPublicWindow === true,
    authoredItemContext: installed?.descriptor.authoredItemContext === true,
    authoredItemPreview: installed?.descriptor.authoredItemPreview === true,
    authoredItemChildren: installed?.descriptor.authoredItemChildren === true,
    topicDetail: items.detail && {
      ...items.detail,
      error: topicError,
      topic: items.detail.item,
    },
    replyRoot: installed?.descriptor.relatedCollection
      ? related?.root
      : replyRoot,
    selectedRelated: related?.view,
    relatedCollection: installed?.descriptor.relatedCollection,
    selectedTopic: items.key,
  };
  const focused = document.activeElement;
  if (!installed || installed.descriptor.id !== workload) {
    rendered = undefined;
    return;
  }
  mounted ??= installed.mount(
    content,
    installed.descriptor,
    (verb, args, reset, attachments, inputSettled) => {
      if (inputSettled) {
        return mutate(verb, args, { afterInput: inputSettled });
      }
      const transfers = installed.descriptor.sessionTransfers ?? {};
      if (Object.hasOwn(transfers, verb)) {
        sendSessionDraft(
          state,
          tabSession(state),
          verb,
          transfers[verb],
          reset,
        );
        render();
        return;
      }
      if (Object.hasOwn(installed.descriptor.sessionPlan?.events ?? {}, verb)) {
        const current = tabSession(state);
        if (state.fresh && current?.view) {
          runSession(state, current, verb, args, reset);
        }
        render();
        return;
      }
      const scope = itemScope;
      const selected = items.key;
      const route = routeGeneration;
      mutate(verb, args, {
        attachmentDraft: attachments,
        afterSave(receipt) {
          reset?.(receipt);
          if (route !== routeGeneration) return;
          if (
            workload === "topics" && verb === "file" &&
            !installed.descriptor.authoredSearchState
          ) {
            clearPublicSearch(); // Retained displays clear this search on filing.
          }
          if (
            scope && itemScope === scope && selected != null &&
            items.key === selected && !items.watching
          ) {
            showItemScreen(selected);
          }
        },
      });
    },
    (message) => showNotice(message, true),
    installed.presentation || installed.descriptor.publicSearch ||
      installed.descriptor.activityPaging
      ? invokeLocalAction
      : undefined,
    installed.bindComposer,
    () => {
      rendered = undefined;
      render();
    },
  );
  mounted.update({
    view: installed.presentation ? installed.presentation(view, context) : view,
    referenceView: installed.descriptor.itemReferenceView ? view : undefined,
    roomScoped: instance !== undefined,
    roomTitle: room,
    relatedKey: installed.descriptor.relatedCollection
      ? related?.root
      : undefined,
    projectedView: view,
    relatedView: state.fresh && installed.descriptor.relatedCollection
      ? related?.view
      : undefined,
    attachmentDirectoryAvailable: context.filesAvailable,
    publicWindow: installed.descriptor.publicWindow
      ? view[installed.descriptor.publicWindow.window]
      : undefined,
    allowAttachments: state.fresh && context.canWrite &&
      view.composeFiles === true,
    canWrite: context.canWrite,
    viewer: actor?.id,
    fresh: state.fresh,
    saving,
    busy,
    search: state.fresh ? state.search : undefined,
    activityPaging: state.fresh &&
      view[installed.descriptor.activityPaging],
    itemActive: items.key !== undefined,
    changeChildPage: items.changeChildPage,
    item: items.key === undefined ? undefined : items.detail,
  });
  if (
    installed.descriptor.itemRoute && !installed.presentation &&
    !installed.descriptor.authoredItemView
  ) {
    installed.renderItemDetail(
      content,
      items.key === undefined ? undefined : items.detail,
      "#" + workload,
    );
  }
  if (
    installed.descriptor.relatedCollection && !installed.presentation &&
    !installed.descriptor.authoredRelatedPanel
  ) {
    installed.renderRelatedCollection(content, related);
  }
  installed.renderFiles?.(
    content,
    state.view,
    fileControls,
    {
      workload,
      instance,
      actor: actor?.id,
      canWrite: state.fresh && context.canWrite,
      fresh: state.fresh,
    },
  );
  linkCanonicalDestinations();
  content.dataset.template = Array.isArray(installed.descriptor.template)
    ? "authored"
    : "generated";
  showShellTabs(content, new URL(location.href), addressSpace, followPath);
  if (content.contains(focused) && document.activeElement !== focused) {
    focused.focus({ preventScroll: true });
  }
  content.dataset.viewSource = !state.fresh
    ? "stale"
    : local
    ? "session"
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

let routedHref;

function route() {
  routedHref = location.href;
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
    const target = module.resolveAddress(url, addressSpace, numericItemPaths);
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
    closePublicSearch();
    clearItems();
    subscription?.events?.close();
    subscription = undefined;
    roomDirectory.set(undefined);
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
  const preferred =
    document.querySelector("nav [data-start-page]")?.dataset.workload ??
      startupPatterns.keys().next().value;
  const next = validPatternId(requested) ? requested : preferred;
  const nextInstance = addressSpace
    ? addressDestination?.instance
    : (hash ? new URLSearchParams(search) : query).get("instance") || undefined;
  const locationUrl = new URL(location.href);
  const shellKey = shellRouteKey(locationUrl, addressSpace);
  if (
    next && next === workload && nextInstance === instance &&
    shellKey === shellPath &&
    record(workload, instance).fresh &&
    (!installed?.descriptor.itemRoute ||
      linkedItem(next, installed.descriptor.itemRoute) === items.key) &&
    showShellTabs(content, locationUrl, addressSpace, followPath)
  ) return;
  shellPath = shellKey;
  if (
    next === workload && installed?.descriptor.itemRoute && itemScope &&
    nextInstance === undefined && instance === undefined &&
    record(workload, instance).fresh
  ) {
    const selected = linkedItem(next, installed.descriptor.itemRoute);
    if (selected !== items.key) {
      if (items.key === undefined) itemListScroll = globalThis.scrollY;
      showItemScreen(selected);
      requestAnimationFrame(() => {
        if (workload !== next || items.key !== selected) return;
        const destination = content.querySelector(
          selected === undefined ? "[data-item-list] h2" : "[data-item-detail]",
        );
        if (destination) {
          destination.tabIndex = -1;
          destination.focus({ preventScroll: true });
        }
        globalThis.scrollTo(0, selected === undefined ? itemListScroll : 0);
      });
    }
    return;
  }
  if (workload) clearView(record(workload, instance));
  delete document.body.dataset.presentationStyle;
  workload = next;
  roomDirectory.set(undefined);
  if (!workload) {
    clearTemplate();
    closePublicSearch();
    clearItems();
    subscription?.events?.close();
    subscription = undefined;
    void openInstalled(++routeGeneration);
    return;
  }
  document.querySelector("#pattern-source").hidden = false;
  installed = undefined;
  document.getElementById("pattern-source").href = "./source/" + workload;
  instance = nextInstance;
  replyRoot = undefined;
  closePublicSearch();
  clearItems();
  subscription?.events?.close();
  subscription = undefined;
  const state = record(workload, instance);
  clearView(state);
  state.fresh = false;
  const page = startupPatterns.get(workload);
  heading(page?.textContent ?? workload, page?.dataset.description);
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

async function prepareRenderer(name, display, current) {
  if (
    display?.id !== name || !Array.isArray(display.verbs) ||
    (display.template !== null && !Array.isArray(display.template))
  ) {
    throw new Error("This pattern is unavailable.");
  }
  const { mountInstalled, renderItemDetail, renderRelatedCollection } =
    // deno-lint-ignore cf-imports/no-inline-module-import -- Verified displays use the shared renderer.
    await import(
      "./src/render/installed.js"
    );
  if (!current()) return;
  heading(
    display.title ?? name,
    display.description ?? startupPatterns.get(name)?.dataset.description,
  );
  const rendererKey = JSON.stringify(display);
  if (installed?.key === rendererKey) return;
  clearRelated();
  const wrapper = display.template?.[0];
  let presentation;
  let renderFiles;
  let bindComposer;
  if (
    display.fileControls ||
    display.verbs.some((verb) => verb.acceptsAttachments === true)
  ) {
    // deno-lint-ignore cf-imports/no-inline-module-import -- Only checked attachment verbs need file selection.
    ({ bindComposer, renderFiles } = await import(
      "./src/render/attachments.js"
    ));
    if (!current()) return;
  }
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
  }
  if (display.presentationStyle === name) {
    document.body.dataset.presentationStyle = name;
  } else {
    delete document.body.dataset.presentationStyle;
  }
  installed = {
    descriptor: presentation
      ? { ...display, template: wrapper.children }
      : display,
    mount: mountInstalled,
    renderItemDetail,
    renderRelatedCollection,
    key: rendererKey,
    presentation,
    renderFiles: display.fileControls ? renderFiles : undefined,
    bindComposer,
  };
  clearTemplate();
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
    const target = scope(workload);
    if (frame.itemDetail) {
      const detail = frame.itemDetail;
      target.set("item", detail.item?.key ?? detail.key);
    }
    if (params.toString() === target.toString()) return frame;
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
  const renderer = startupPatterns.get(name)?.dataset.renderer;
  preloadRenderer("./src/render/installed.js");
  if (renderer === "presentation") {
    preloadRenderer("./src/render/presentation.js");
  }
  const params = scope(name, room);
  const firstItem = room
    ? undefined
    : linkedItem(name, "number") ?? linkedItem(name, "key");
  if (firstItem) params.set("item", firstItem);
  const role = new URLSearchParams(location.search).get("role");
  if (role === "reader") params.set("role", role);
  try {
    const initial = await firstFrame(params, current);
    if (!initial || !current()) return;
    await prepareRenderer(name, initial.descriptor, current);
    if (!current()) return;
    if (
      actor &&
      (actor.id !== initial.actor.id || actor.role !== initial.actor.role)
    ) {
      clearItems();
      records.clear();
      clearTemplate();
      replyRoot = undefined;
    }
    actor = initial.actor;
    roomDirectory.set(initial.roomDirectory === true ? name : undefined);
    startItems(name, room, initial.actor, firstItem, initial.itemDetail);
    record(name, room).retainStale = initial.retainStale === true && !room &&
        actor.role === "writer"
      ? { actor: actor.id, digest: initial.descriptor.digest }
      : undefined;
    acceptView(name, room, initial.revision, initial, true);
    // Paint the authorized first frame before opening the steady-state stream.
    await new Promise((resolve) =>
      requestAnimationFrame(() => requestAnimationFrame(resolve))
    );
    if (current()) {
      subscribe(name, room);
      const query = record(name, room).search?.query;
      if (
        installed?.descriptor.publicSearch && items.key === undefined &&
        query !== undefined &&
        !searchStream
      ) {
        searchPublicRows(query, true);
      }
    }
  } catch (error) {
    if (!current()) return;
    disconnected(name, room, "Offline");
    scopedError(name, room, error);
  }
}

function reroute() {
  // Fragment traversal can deliver both popstate and hashchange for the same URL.
  if (location.href === routedHref) return;
  discardFirstPreload();
  route();
}

addEventListener("hashchange", reroute);
addEventListener("popstate", reroute);
addEventListener("pagehide", (event) => {
  discardFirstPreload();
  if (!event.persisted) return;
  routeGeneration++;
  closePublicSearch();
  clearItems();
  subscription?.events?.close();
  subscription = undefined;
  for (const state of records.values()) {
    state.fresh = false;
    if (state.pending) {
      state.pending.view = undefined;
      state.pending.predictionStopped = true;
    }
    clearView(state);
  }
  clearTemplate();
  content.replaceChildren();
  delete content.dataset.viewSource;
  delete content.dataset.revision;
});
addEventListener("pageshow", (event) => {
  if (event.persisted) route();
});
addEventListener("offline", () => {
  discardFirstPreload();
  routeGeneration++;
  closePublicSearch();
  clearItems();
  subscription?.events?.close();
  subscription = undefined;
  roomDirectory.set(undefined);
  disconnected(workload, instance, "Offline");
});
addEventListener("online", () => {
  discardFirstPreload();
  if (workload) void boot(workload, instance, ++routeGeneration);
});
route();
