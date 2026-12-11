// Project only text received through the fixed, session-bound response route.
function subscribe(id, base) {
  return new EventSource(
    new URL("api/effects/" + encodeURIComponent(id) + "/stream", base),
  );
}

export function displayEffectText(node, id, status) {
  const events = subscribe(id, node.ownerDocument.baseURI);
  let closed = false;
  const append = ({ data }) => {
    if (closed) return;
    let part;
    try {
      part = JSON.parse(data);
    } catch {
      disconnect();
      return;
    }
    if (typeof part !== "string" || node.data.length + part.length > 32768) {
      disconnect();
      return;
    }
    node.appendData(part);
    status?.chunk();
  };
  const settle = ({ data }) => {
    if (closed) return;
    let result;
    try {
      result = JSON.parse(data);
    } catch {
      disconnect();
      return;
    }
    close();
    if (
      result?.kind === "text" && typeof result.text === "string" &&
      result.text.length <= 32768
    ) {
      node.data = result.text;
    }
    status?.settled(result?.kind);
  };
  const close = () => {
    closed = true;
    events.close();
    node.data = "";
  };
  events.addEventListener("chunk", append);
  events.addEventListener("settled", settle);
  function disconnect() {
    if (closed) return;
    close();
    status?.disconnected();
  }
  // Revocation and connection loss both end the partial display.
  events.addEventListener("error", disconnect);
  return close;
}

export function displayEffectRecord(update, id) {
  const empty = {
    pending: false,
    ready: false,
    error: false,
    value: null,
  };
  const events = subscribe(id, document.baseURI);
  let closed = false;
  update({ ...empty, pending: true });
  function close() {
    closed = true;
    events.close();
    update(empty);
  }
  events.addEventListener("error", close);
  events.addEventListener("settled", ({ data }) => {
    if (closed) return;
    closed = true;
    events.close();
    let result;
    try {
      result = JSON.parse(data);
    } catch {
      update(empty);
      return;
    }
    if (result?.kind === "error") {
      update({ ...empty, error: true });
      return;
    }
    const record = result?.value;
    if (
      result?.kind === "record" && record && typeof record === "object" &&
      !Array.isArray(record) && Object.values(record).every((value) =>
        typeof value === "string" || typeof value === "boolean" ||
        Number.isFinite(value)
      )
    ) {
      update({ ...empty, ready: true, value: record });
    } else update(empty);
  }, { once: true });
  return close;
}

const MAX_TURNS = 12;

export function mountEffectDialog(region, durable) {
  const doc = region.ownerDocument;
  const transcript = doc.createElement("ol");
  transcript.setAttribute("aria-label", "Messages");
  const pending = doc.createElement("p");
  pending.setAttribute("role", "status");
  pending.textContent = "Ready";
  const clearButton = doc.createElement("button");
  clearButton.type = "button";
  clearButton.textContent = "Clear";
  const turns = new Map();
  const stopButton = durable?.stop ? doc.createElement("button") : undefined;
  let stoppingRequest;
  function currentTurn() {
    return [...turns.entries()].findLast(([, turn]) => turn.pending);
  }
  if (stopButton) {
    stopButton.type = "button";
    stopButton.textContent = "Stop";
    stopButton.dataset.writerOnly = "";
    stopButton.hidden = true;
    stopButton.addEventListener("click", () => {
      const [id, turn] = currentTurn() ?? [];
      if (!id || turn.stopping || stoppingRequest) return;
      stoppingRequest = id;
      refresh();
      void durable.stop(id).finally(() => {
        if (stoppingRequest === id) stoppingRequest = undefined;
        refresh();
      });
    });
  }
  function clear() {
    for (const turn of turns.values()) turn.close();
    turns.clear();
    transcript.replaceChildren();
    stoppingRequest = undefined;
    refresh();
  }
  if (durable) clearButton.dataset.writerOnly = "";
  clearButton.addEventListener("click", durable ? durable.clear : clear);
  region.append(transcript, pending, clearButton);
  if (stopButton) region.append(stopButton);

  function message(speaker) {
    const node = doc.createElement("li");
    node.dataset.speaker = speaker;
    const label = doc.createElement("strong");
    label.textContent = speaker === "user" ? "You: " : "Assistant: ";
    const text = doc.createTextNode("");
    node.append(label, text);
    return { node, text };
  }

  function refresh() {
    const current = currentTurn();
    pending.textContent = !current
      ? "Ready"
      : current[1].stopping
      ? "Stopping..."
      : "Generating...";
    if (stopButton) {
      stopButton.hidden = !current;
      stopButton.disabled = !!current?.[1].stopping || Boolean(stoppingRequest);
    }
  }

  function append(id, prompt, response = { kind: "pending" }) {
    if (turns.has(id) || typeof prompt !== "string" || prompt.length > 32768) {
      return;
    }
    if (turns.size === MAX_TURNS) {
      const [oldest, turn] = turns.entries().next().value;
      turn.close();
      turn.user.remove();
      turn.assistant.remove();
      turns.delete(oldest);
    }
    const user = message("user");
    const assistant = message("assistant");
    user.text.data = prompt;
    assistant.node.hidden = true;
    transcript.append(user.node, assistant.node);
    const turn = {
      user: user.node,
      assistant: assistant.node,
      pending: true,
      stopping: false,
      close() {},
      markStopping() {
        turn.stopping = true;
        turn.close();
        assistant.node.hidden = true;
        refresh();
      },
      settle(kind, text = assistant.text.data) {
        assistant.node.hidden = false;
        if (kind === "text") assistant.text.data = text;
        else if (kind === "error") {
          assistant.text.data = "The assistant is unavailable.";
        } else if (kind === "cancelled") {
          assistant.text.data = "Stopped waiting for the reply.";
        } else assistant.text.data = "No confirmed response.";
        turn.pending = false;
        refresh();
      },
    };
    turns.set(id, turn);
    if (response.kind === "pending") {
      turn.close = displayEffectText(assistant.text, id, {
        chunk() {
          assistant.node.hidden = false;
        },
        settled: (kind) => {
          if (!durable || kind !== "cancelled") turn.settle(kind);
        },
        disconnected: durable ? () => {} : clear,
      });
      refresh();
    } else if (response.kind === "stopping") {
      turn.markStopping();
    } else {
      turn.settle(response.kind, response.text);
    }
  }

  function reconcile(snapshot) {
    if (!Array.isArray(snapshot.turns) || snapshot.turns.length > MAX_TURNS) {
      return;
    }
    const visible = new Set(snapshot.turns.map(({ id }) => id));
    for (const [id, turn] of turns) {
      if (visible.has(id)) continue;
      turn.close();
      turn.user.remove();
      turn.assistant.remove();
      turns.delete(id);
    }
    for (const { id, prompt, response } of snapshot.turns) {
      if (!/^cfrow1:[a-f0-9]{64}$/.test(id) || !response?.kind) continue;
      const turn = turns.get(id);
      if (!turn) append(id, prompt, response);
      else if (response.kind === "stopping") turn.markStopping();
      else if (response.kind !== "pending") {
        turn.close();
        turn.settle(response.kind, response.text);
      }
    }
    refresh();
  }

  let watch;
  function setFresh(fresh) {
    if (!fresh) {
      watch?.close();
      watch = undefined;
      clear();
    } else if (!watch) {
      const subscription = watch = new EventSource(durable.url);
      subscription.addEventListener("message", ({ data }) => {
        if (watch !== subscription) return;
        let snapshot;
        try {
          snapshot = JSON.parse(data);
        } catch {
          setFresh(false);
          return;
        }
        if (snapshot.unavailable) setFresh(false);
        else reconcile(snapshot);
      });
      subscription.addEventListener("error", () => {
        if (watch === subscription) clear();
      });
    }
  }

  return { clear, append, setFresh };
}
