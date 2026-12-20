/** The harness console. All displayed run content comes from a ceiling-bound follow. */

import type {
  Label,
  ModelCall,
  Notice,
  RunStatus,
  SentEvent,
  SessionSummary,
  ShownEvent,
} from "../generated/protocol.ts";
import { control } from "./control.ts";

/** Looks up a required element in the bundled page. */
function element<T extends HTMLElement = HTMLElement>(selector: string): T {
  const found = document.querySelector<T>(selector);
  if (!found) throw new Error("Incomplete console page.");
  return found;
}

/** Renders caller-visible content as text, including the details of a decision. */
function entry(title: string, text: string, body?: ShownEvent["body"]) {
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

/** Returns a short reading of a visible event for the timeline. */
function describe(event: ShownEvent): string {
  switch (event.kind) {
    case "turn-started":
    case "turn-message":
      return event.body.parts.map((p) =>
        `${p.role} · ${"text" in p ? p.text : p.image.media_type}`
      ).join("\n");
    case "model-message": {
      const tools = event.body.calls?.map((call) => call.tool);
      return event.body.text ?? tools?.join(", ") ?? "";
    }
    case "tool-call-outcome": {
      const { tool, outcome } = event.body.record;
      return `${tool} · ${outcome.disposition.state}\n${
        outcome.view?.text ?? ""
      }`;
    }
    case "decision":
      return `${event.body.check} · ${event.body.verdict}`;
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

/** Shows only proposals from the current status, with summaries the follow disclosed. */
function awaiting(
  status: RunStatus | undefined,
  calls: Map<string, ModelCall>,
) {
  const pending = element("#pending");
  pending.replaceChildren();
  if (status?.status === "awaiting") {
    for (const { call, on } of status.awaited) {
      const proposal = calls.get(call);
      pending.append(entry(
        `${on === "person" ? "Needs approval" : "Waiting for provider"} · ${
          proposal?.tool ?? call
        }`,
        proposal?.input.text ?? call,
      ));
    }
  }
  element("#count").textContent = pending.childElementCount
    ? String(pending.childElementCount)
    : "";
}

/** Tracks the live state of a visible session independently of the selected tab. */
function sessionView(summary: SessionSummary) {
  const button = document.createElement("button");
  const calls = new Map<string, ModelCall>();
  const history: SentEvent[] = [];
  let status = String(summary.status);
  let run = summary.run;
  let active = !!summary.run;
  let next = 0;
  let progress = "";
  let waiting: RunStatus | undefined;

  function label() {
    button.textContent = `${
      summary.profile ?? "Inline"
    } · ${status}\n${summary.session}${run ? "\n" + run : ""}`;
  }
  label();

  function update() {
    element("#status").textContent = status;
    element("#progress").textContent = progress;
    element<HTMLButtonElement>("#cancel").disabled = !active ||
      status === "Canceling";
    element("#send").textContent = active ? "Send message" : "Start turn";
    element<HTMLButtonElement>("#send").disabled = summary.status !== "open" ||
      status === "Canceling";
    awaiting(waiting, calls);
  }

  function append(event: SentEvent) {
    const title = `#${event.position} · ${event.kind} · ${
      new Date(event.time).toLocaleTimeString()
    }`;
    const withheld = "withheld" in event;
    const text = withheld
      ? "Content withheld by display ceiling"
      : describe(event);
    const body = withheld ? undefined : event.body;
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
    refresh(current: SessionSummary) {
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
      for (const id of ["events", "parts", "decisions"]) {
        element("#" + id).replaceChildren();
      }
      element<HTMLTextAreaElement>("#prompt").value = "";
      for (const event of history) append(event);
      update();
    },
    notice(notice: Notice) {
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
    record(event: SentEvent) {
      // A stop can have events in flight when this session is selected
      // again. Its replay starts at the last position the page had then.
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
          waiting = "body" in event ? event.body.status : undefined;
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
          waiting = undefined;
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

/** Keeps credentials and session views within the lifetime of one connection. */
async function signIn() {
  const login = element<HTMLFormElement>("#login");
  const main = element("main");
  const secret = element<HTMLInputElement>("#secret").value.trim();
  const keys = element<HTMLTextAreaElement>("#keys").value.split("\n").filter(
    Boolean,
  );
  const owner = element<HTMLInputElement>("#owner").value.trim();
  const ceiling: Label = {
    confidentiality: owner
      ? [[{ user: owner }], [{ displayable_to_user: owner }]]
      : [],
    integrity: [],
  };
  const views = new Map<string, ReturnType<typeof sessionView>>();
  const recovery = new Map<string, string>();
  const following = new Set<string>();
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
  const connect = element<HTMLButtonElement>("#login button");
  connect.disabled = true;
  login.reset();
  try {
    await connection.ready;
    const { sessions } = await connection.request("connect", { secret, keys });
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

  /** Leaves a slot for the selected session when the list fills the follow limit. */
  async function follow(session: string) {
    if (following.has(session)) return;
    if (following.size === followLimit) {
      const oldest = following.values().next().value!;
      following.delete(oldest);
      // The server handles stop and follow in arrival order.
      connection.request("events.stop", { follow: oldest }).catch(report);
    }
    following.add(session);
    try {
      await connection.request("events.follow", {
        session,
        from: views.get(session)!.next,
        ceiling,
      }, session);
    } catch (error) {
      following.delete(session);
      throw error;
    }
  }

  /** Switches all panes together so actions can only target the displayed session. */
  function select(session: string) {
    selected = session;
    for (const [id, view] of views) {
      view.button.ariaPressed = String(id === session);
    }
    const key = recovery.get(session);
    const details = element<HTMLDetailsElement>("#recovery");
    details.open = false;
    details.hidden = !key;
    // A session visible only through its parent is driven by that parent.
    element("#compose").hidden = !key;
    element<HTMLInputElement>("#key").value = key ?? "";
    views.get(session)?.select();
    void follow(session).catch(report);
  }

  /** Lists every visible session even if one of its follows fails. */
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
    // A fresh key keeps session.open from returning an existing run's
    // unfiltered state. Replays enter through connect and events.follow.
    const key = crypto.randomUUID();
    const profile = element<HTMLInputElement>("#profile").value;
    connection.request("session.open", {
      profile: { name: profile },
      idempotency_key: key,
    }).then(async ({ session }) => {
      recovery.set(session.session, key);
      await refresh();
      select(session.session);
    }).catch(report);
  };
  element("#cancel").onclick = () => {
    connection.request("turn.cancel", { session: selected }).catch(report);
  };
  element("#compose").onsubmit = (e) => {
    e.preventDefault();
    const prompt = element<HTMLTextAreaElement>("#prompt");
    const text = prompt.value;
    const session = selected;
    const method = views.get(session)?.active ? "turn.message" : "turn.start";
    connection.request(method, { session, parts: [{ role: "context", text }] })
      .then(() => {
        if (selected === session && prompt.value === text) prompt.value = "";
      }).catch(report);
  };
  await refresh();
}

/** Reports a refused operation without replacing the run it concerned. */
function report(error: Error) {
  element("#error").textContent = error.message;
}

element("#login").onsubmit = (event) => {
  event.preventDefault();
  element("#error").textContent = "";
  signIn().catch(report);
};
for (const tab of document.querySelectorAll<HTMLButtonElement>("nav button")) {
  tab.onclick = () => {
    for (
      const button of document.querySelectorAll<HTMLButtonElement>("nav button")
    ) {
      button.ariaPressed = String(tab === button);
      element("#" + button.dataset.view).hidden = tab !== button;
    }
  };
}
