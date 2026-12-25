/** Browser lifecycle of the compiled-row shell. */

import {
  type Deployment,
  type DeviceIdentity,
  type HostBindings,
  type RecoveryPeer,
  RowSession,
  type UnconfirmedAction,
} from "@commonfabric/lib-shell/row";

import { attachHost } from "./embed-bridge.ts";
import { type InvitationClient, mountJoinPage } from "./join-link.ts";
import {
  readLocation,
  type RowLocation,
  rowLocation,
  showLocation,
} from "./location.ts";

/** Keeps unsaved actions visible until a person explicitly chooses replacement. */
export function showUnconfirmed(
  actions: readonly UnconfirmedAction[],
  proceed: () => void,
) {
  const notice = document.createElement("dialog");
  const heading = document.createElement("h2");
  heading.textContent =
    "Update paused. These unconfirmed actions could not be saved.";
  const list = document.createElement("ol");
  for (const { label, space, instance, clientEventId } of actions) {
    const item = document.createElement("li");
    item.textContent = [label, space, instance, clientEventId].join(" · ");
    list.append(item);
  }
  const reload = document.createElement("button");
  reload.textContent = "Reload without saving";
  reload.onclick = (event) => {
    if (!event.isTrusted || !navigator.userActivation.isActive) return;
    reload.disabled = true;
    proceed();
  };
  notice.oncancel = (event) => event.preventDefault();
  notice.append(heading, list, reload);
  document.body.append(notice);
  notice.showModal();
}

/** Shows text that was not saved, whatever the page shows behind it. */
export function showUnsaved(notice: HTMLElement) {
  const dialog = document.createElement("dialog");
  dialog.dataset.unsaved = "";
  const done = document.createElement("button");
  done.textContent = "Close";
  done.onclick = () => dialog.close();
  dialog.onclose = () => dialog.remove();
  dialog.append(notice, done);
  // The page can replace its body, for example when it says why it ended.
  document.documentElement.append(dialog);
  dialog.showModal();
}

/** Whether a dialog of `showUnsaved` is open. A view draws inside the body. */
export const unsavedShown = () =>
  !!document.querySelector("html > dialog[data-unsaved][open]");

/** Shell services constructed only for ordinary, authenticated navigation. */
export interface Runtime {
  /** What the page shows, when its URL does not name it. */
  location?: RowLocation;

  device: DeviceIdentity;
  deployment: Deployment;
  peer: Omit<RecoveryPeer, "warn">;
  host?: Pick<HostBindings, "lifetimeMs" | "record" | "prompt"> & {
    origin: string;
  };
  display(state: RowLocation): void;
  listen(session: RowSession): () => void;

  /**
   * Whether the page opens by itself on another connection, after its first
   * start has failed with `error`.
   */
  recovers?(error: unknown): boolean;

  /** The number of mounted views, which give up their subscriptions at the end. */
  views?(): number;
}

/** Scrubs invitations before constructing a runtime or opening a connection. */
export async function bootRowShell(
  invitations: InvitationClient,
  start: () => Promise<Runtime>,
  initialUrl?: string,
) {
  if (mountJoinPage(invitations, initialUrl)) return;
  const runtime = await start();
  const current = runtime.location ?? readLocation(new URL(location.href));
  const session = await startSession(runtime, current);
  runtime.display(current);
  const { host, device } = runtime;
  const tab = history.state.cfTab;

  if (current.embed && host) {
    const detach = attachHost(host.origin, {
      ...host,
      device,
      navigate(address) {
        const state = { ...current, address, parameters: undefined };
        history.pushState(
          { cfTab: tab },
          "",
          rowLocation(new URL(location.href), state),
        );
        runtime.display(state);
      },
    });
    globalThis.addEventListener("pagehide", detach, { once: true });
  }
  return session;
}

/**
 * Installs the update controller before a deployment can refuse the open.
 * Without `current`, the page's URL keeps its path.
 */
export async function startSession(runtime: Runtime, current?: RowLocation) {
  const { peer, deployment, device } = runtime;
  const tab = history.state?.cfTab ?? crypto.randomUUID();
  let written = false;
  /** Writes once, because the page can move to another address afterwards. */
  function writeLocation() {
    if (written) return;
    written = true;
    showLocation(tab, current);
  }
  let connected = false;
  const session = new RowSession(deployment, device.principal, tab, {
    async connect(principal) {
      await peer.connect(principal);
      connected = true;
    },
    subscribeFresh: (space) => peer.subscribeFresh(space),
    queryOutcome: peer.queryOutcome,
    report: peer.report,
    send: (bytes) => peer.send(bytes),
    discard: (space, reason) => peer.discard(space, reason),
    buildScope: "startup",
    replace(build) {
      // The new build restores this tab's actions.
      writeLocation();
      return peer.replace(build);
    },
    warn: showUnconfirmed,
  });
  const stop = runtime.listen(session);
  let closed = false;
  function close() {
    if (closed) return;
    closed = true;
    globalThis.removeEventListener("pagehide", close);
    // A page can be reloaded before the write at the end of the start.
    writeLocation();
    session.close(runtime.views?.());
    stop();
  }
  globalThis.addEventListener("pagehide", close);
  try {
    await session.boot();
  } catch (error) {
    if (runtime.recovers?.(error)) return session;
    // Enrollment can open a socket before the primary takes ownership.
    // Once connected, the primary handles transport loss during recovery.
    if (!connected) close();
    throw error;
  } finally {
    writeLocation();
  }
  return session;
}
