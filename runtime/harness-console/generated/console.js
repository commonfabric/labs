// src/control.ts
function control(receive, disconnected) {
  const socket = new WebSocket(`ws://${location.host}/control`);
  const pending = /* @__PURE__ */ new Map();
  let sequence = 0;
  socket.onclose = () => {
    for (const finish of pending.values()) finish();
    pending.clear();
    disconnected();
  };
  socket.onmessage = ({ data }) => {
    const frame = JSON.parse(data);
    if ("follow" in frame) {
      receive(frame);
    } else {
      pending.get(frame.id)?.(frame);
      pending.delete(frame.id);
    }
  };
  function request(method, params, id = String(++sequence)) {
    return new Promise((resolve, reject) => {
      if (socket.readyState !== WebSocket.OPEN) {
        reject(new Error("Connection closed."));
        return;
      }
      socket.send(JSON.stringify({
        id,
        method,
        params,
      }));
      pending.set(id, (response) => {
        if (!response) reject(new Error("Connection closed."));
        else if ("error" in response) {
          reject(
            new Error(`${response.error.class} \xB7 ${response.error.message}`),
          );
        } else resolve(response.result);
      });
    });
  }
  return {
    request,
    close: () => socket.close(),
    ready: new Promise((resolve, reject) => {
      socket.onopen = () => resolve();
      socket.onerror = () =>
        reject(new Error("Could not connect to the harness."));
    }),
  };
}

// src/page.ts
function element(selector) {
  const found = document.querySelector(selector);
  if (!found) throw new Error("Incomplete console page.");
  return found;
}
function entry(title, text, body) {
  const article = document.createElement("article");
  const heading = document.createElement("strong");
  heading.textContent = title;
  const value = document.createElement("p");
  value.textContent = text;
  article.append(heading, value);
  if (body) {
    const more = document.createElement("details");
    const summary = document.createElement("summary");
    summary.textContent = "Event details";
    const pre = document.createElement("pre");
    pre.textContent = JSON.stringify(body, null, 2);
    more.append(summary, pre);
    article.append(more);
  }
  return article;
}
function describe(event) {
  switch (event.kind) {
    case "turn-started":
    case "turn-message":
      return event.body.parts.map((p) =>
        `${p.role} \xB7 ${"text" in p ? p.text : p.image.media_type}`
      ).join("\n");
    case "model-message": {
      const tools = event.body.calls?.map((call) => call.tool);
      return event.body.text ?? tools?.join(", ") ?? "";
    }
    case "tool-call-outcome": {
      const { tool, outcome } = event.body.record;
      return `${tool} \xB7 ${outcome.disposition.state}
${outcome.view?.text ?? ""}`;
    }
    case "decision":
      return `${event.body.check} \xB7 ${event.body.verdict}`;
    case "status-changed":
      return event.body.status.status;
    case "run-completed":
    case "run-failed":
    case "run-cancelled": {
      const outcome = event.body.report.outcome;
      if (outcome.state === "failed") return outcome.failure.message;
      if (outcome.state === "completed") {
        return outcome.message ?? outcome.ending;
      }
      return outcome.state;
    }
    default:
      return "";
  }
}
function awaiting(status, calls) {
  const pending = element("#pending");
  pending.replaceChildren();
  if (status?.status === "awaiting") {
    for (const { call, on } of status.awaited) {
      const proposal = calls.get(call);
      pending.append(
        entry(
          `${
            on === "person" ? "Needs approval" : "Waiting for provider"
          } \xB7 ${proposal?.tool ?? call}`,
          proposal?.input.text ?? call,
        ),
      );
    }
  }
  element("#count").textContent = pending.childElementCount
    ? String(pending.childElementCount)
    : "";
}
function sessionView(summary) {
  const button = document.createElement("button");
  const calls = /* @__PURE__ */ new Map();
  const history = [];
  let status = String(summary.status);
  let run = summary.run;
  let active = !!summary.run;
  let next = 0;
  let progress = "";
  let waiting;
  function label() {
    button.textContent = `${summary.profile ?? "Inline"} \xB7 ${status}
${summary.session}${run ? "\n" + run : ""}`;
  }
  label();
  function update() {
    element("#status").textContent = status;
    element("#progress").textContent = progress;
    element("#cancel").disabled = !active || status === "Canceling";
    element("#send").textContent = active ? "Send message" : "Start turn";
    element("#send").disabled = summary.status !== "open" ||
      status === "Canceling";
    awaiting(waiting, calls);
  }
  function append(event) {
    const title = `#${event.position} \xB7 ${event.kind} \xB7 ${
      new Date(event.time).toLocaleTimeString()
    }`;
    const withheld = "withheld" in event;
    const text = withheld
      ? "Content withheld by display ceiling"
      : describe(event);
    const body = withheld ? void 0 : event.body;
    if (event.kind === "turn-started") {
      const heading = document.createElement("h2");
      heading.textContent = event.run ?? "Turn";
      element("#events").append(heading);
    }
    element("#events").append(entry(title, text, body));
    if (event.kind === "turn-started" || event.kind === "turn-message") {
      element("#parts").append(entry(title, text));
    }
    if (event.kind === "decision") {
      element("#decisions").append(entry(title, text, body));
    }
  }
  return {
    button,
    get next() {
      return next;
    },
    get active() {
      return active;
    },
    refresh(current) {
      summary = current;
      run = current.run;
      active = !!run;
      status = active ? "running" : current.status;
      label();
    },
    select() {
      element("#empty").hidden = true;
      element("#run").hidden = false;
      element("#title").textContent = summary.session;
      for (
        const id of [
          "events",
          "parts",
          "decisions",
        ]
      ) {
        element("#" + id).replaceChildren();
      }
      element("#prompt").value = "";
      for (const event of history) append(event);
      update();
    },
    notice(notice) {
      switch (notice.kind) {
        case "model-part":
          progress += notice.body.text;
          break;
        case "tool-progress":
          progress = notice.body.message;
          break;
        case "tool-call-started":
          calls.set(notice.body.call, notice.body);
          progress = notice.body.tool;
      }
      if (button.ariaPressed === "true") {
        element("#progress").textContent = progress;
      }
    },
    record(event) {
      if (event.position < next) return;
      next = event.position + 1;
      history.push(event);
      if (event.run) run = event.run;
      switch (event.kind) {
        case "turn-started":
          calls.clear();
          active = true;
          status = "running";
          break;
        case "model-message":
          progress = "";
          if ("body" in event) {
            for (const call of event.body.calls ?? []) {
              calls.set(call.call, call);
            }
          }
          break;
        case "status-changed":
          waiting = "body" in event ? event.body.status : void 0;
          status = waiting?.status ?? (active ? "running" : status);
          break;
        case "cancel-requested":
          status = "Canceling";
          break;
        case "session-closed":
          summary.status = "closed";
        // falls through
        case "run-completed":
        case "run-failed":
        case "run-cancelled":
          status = event.kind.split("-")[1];
          active = false;
          progress = "";
          waiting = void 0;
          calls.clear();
      }
      label();
      if (button.ariaPressed === "true") {
        append(event);
        update();
      }
    },
  };
}
async function signIn() {
  const login = element("#login");
  const main = element("main");
  const secret = element("#secret").value.trim();
  const keys = element("#keys").value.split("\n").filter(Boolean);
  const owner = element("#owner").value.trim();
  const ceiling = {
    confidentiality: owner
      ? [
        [
          {
            user: owner,
          },
        ],
        [
          {
            displayable_to_user: owner,
          },
        ],
      ]
      : [],
    integrity: [],
  };
  const views = /* @__PURE__ */ new Map();
  const recovery = /* @__PURE__ */ new Map();
  const following = /* @__PURE__ */ new Set();
  const followLimit = 64;
  let selected = "";
  const connection = control((frame) => {
    const view = views.get(frame.follow);
    if ("notice" in frame) view?.notice(frame.notice);
    else {
      view?.record(frame.event);
      if (frame.event.kind === "child-started") void refresh().catch(report);
    }
  }, () => {
    if (login.hidden) location.reload();
  });
  element("#disconnect").onclick = connection.close;
  const connect = element("#login button");
  connect.disabled = true;
  login.reset();
  try {
    await connection.ready;
    const { sessions } = await connection.request("connect", {
      secret,
      keys,
    });
    for (const { key, session } of sessions) recovery.set(session, key);
  } catch (error) {
    connection.close();
    throw error;
  } finally {
    connect.disabled = false;
  }
  element("#connection").textContent = "Connected";
  element("#ceiling").textContent = JSON.stringify(ceiling, null, 2);
  login.hidden = true;
  element("#disconnect").hidden = false;
  main.hidden = false;
  async function follow(session) {
    if (following.has(session)) return;
    if (following.size === followLimit) {
      const oldest = following.values().next().value;
      following.delete(oldest);
      connection.request("events.stop", {
        follow: oldest,
      }).catch(report);
    }
    following.add(session);
    try {
      await connection.request("events.follow", {
        session,
        from: views.get(session).next,
        ceiling,
      }, session);
    } catch (error) {
      following.delete(session);
      throw error;
    }
  }
  function select(session) {
    selected = session;
    for (const [id, view] of views) {
      view.button.ariaPressed = String(id === session);
    }
    const key = recovery.get(session);
    const details = element("#recovery");
    details.open = false;
    details.hidden = !key;
    element("#compose").hidden = !key;
    element("#key").value = key ?? "";
    views.get(session)?.select();
    void follow(session).catch(report);
  }
  async function refresh() {
    const { sessions } = await connection.request("session.list", {});
    for (const summary of sessions) {
      const id = summary.session;
      const existing = views.get(id);
      if (existing) {
        if (!following.has(id)) existing.refresh(summary);
        continue;
      }
      const view = sessionView(summary);
      views.set(id, view);
      view.button.onclick = () => select(id);
      element("#sessions").prepend(view.button);
      if (!selected) select(id);
    }
    for (const { session } of sessions) {
      if (following.size >= followLimit) break;
      void follow(session).catch(report);
    }
  }
  element("#refresh").onclick = () => void refresh().catch(report);
  element("#create").onsubmit = (e) => {
    e.preventDefault();
    const key = crypto.randomUUID();
    const profile = element("#profile").value;
    connection.request("session.open", {
      profile: {
        name: profile,
      },
      idempotency_key: key,
    }).then(async ({ session }) => {
      recovery.set(session.session, key);
      await refresh();
      select(session.session);
    }).catch(report);
  };
  element("#cancel").onclick = () => {
    connection.request("turn.cancel", {
      session: selected,
    }).catch(report);
  };
  element("#compose").onsubmit = (e) => {
    e.preventDefault();
    const prompt = element("#prompt");
    const text = prompt.value;
    const session = selected;
    const method = views.get(session)?.active ? "turn.message" : "turn.start";
    connection.request(method, {
      session,
      parts: [
        {
          role: "context",
          text,
        },
      ],
    }).then(() => {
      if (selected === session && prompt.value === text) prompt.value = "";
    }).catch(report);
  };
  await refresh();
}
function report(error) {
  element("#error").textContent = error.message;
}
element("#login").onsubmit = (event) => {
  event.preventDefault();
  element("#error").textContent = "";
  signIn().catch(report);
};
for (const tab of document.querySelectorAll("nav button")) {
  tab.onclick = () => {
    for (const button of document.querySelectorAll("nav button")) {
      button.ariaPressed = String(tab === button);
      element("#" + button.dataset.view).hidden = tab !== button;
    }
  };
}
