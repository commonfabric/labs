/** Browser entry for canonical row addresses and fragment-only invitations. */

import {
  connectDevice,
  type Deployment,
  type DeviceConnection,
  mountPattern,
  type PatternAssets,
  type RecordStatement,
  type RowSession,
  spaceDigest,
  type VerifiedBuild,
  verifiedBuild,
} from "@commonfabric/lib-shell/row";
import { binaryRecords } from "@commonfabric/row-client/host";
import {
  type Bytes,
  type EndSession,
  spaceArguments,
} from "@commonfabric/row-client/protocol";

import {
  type DeviceLinkFragment,
  looksLikeDeviceLink,
} from "../lib/device-link.ts";
import { action, element } from "./controls.ts";
import { embeddingBuild } from "./embed-bridge.ts";
import { joinRowSpace } from "./leave.ts";
import { readLocation, rowLocation } from "./location.ts";
import { committed, previewInvitation } from "./members.ts";
import { membershipTarget } from "./membership.ts";
import { directoryFor, displayPanels, localSpace } from "./panels.ts";
import { deviceLogin, promptRoot } from "./sign-in.ts";
import { proposeSpaceAct } from "./space-act.ts";
import {
  bootRowShell,
  type Runtime,
  startSession,
} from "./update-controller.ts";

// Embedding applications can serve the same verified inventory independently.
export { embeddingBuild };

/** Pins a same-origin deployment before sending a device proof. */
async function deployment(): Promise<Deployment> {
  const base = new URL(location.origin);
  let now: Deployment["now"];
  let identity = document.querySelector<HTMLMetaElement>("meta[name=server]")
    ?.content;
  if (!identity) {
    const response = await fetch("/.well-known/cf-server", {
      credentials: "omit",
      redirect: "error",
      cache: "no-store",
    });
    if (!response.ok) throw new Error("Server description unavailable");
    const date = Date.parse(response.headers.get("Date") ?? "");
    if (Number.isFinite(date)) {
      const received = performance.now();
      // HTTP Date has whole-second precision. A device link with a finer
      // start time can appear to be in the future on an immediate reload.
      now = () =>
        BigInt(date + 1000 * Math.floor((performance.now() - received) / 1000));
    }
    identity = (await response.json()).identity;
  }
  if (!identity) throw new Error("Deployment identity unavailable");
  spaceDigest(identity);
  return { base, identity, now };
}

/** Keeps the worker and core together when the entry uses a signed listing. */
function resources({ manifest }: VerifiedBuild): PatternAssets {
  const path = (name: string) =>
    manifest.files.find((f) => f.name === name)!.path;
  return {
    worker: path("worker.js"),
    wasm: path("commonfabric_core_wasm.wasm"),
  };
}

/** Handles terminal messages from every socket through the tab's one journal. */
async function browserRuntime(
  server: Deployment,
  login: ReturnType<typeof deviceLogin>,
  route?: ReturnType<typeof readLocation> | "personal",
  assets?: PatternAssets,
) {
  const page: typeof globalThis & { commonfabric?: Record<string, unknown> } =
    globalThis;
  let session: RowSession;
  let primary: DeviceConnection;
  let title: string | undefined;
  let pattern: Awaited<ReturnType<typeof mountPattern>>;
  let unmount: (() => Promise<void>) | undefined;
  function release() {
    // An untouched preview needs its discard sent before the socket closes.
    const panel = unmount;
    unmount = undefined;
    panel?.().catch(report);
    const active = pattern;
    pattern = undefined;
    if (active) {
      const api = page.commonfabric;
      if (api?.viewSettled === active.whenSettled) delete api.viewSettled;
      active.close().catch(report);
    }
  }
  let stopped = false;
  let ending = false;
  let restartDelay: number | undefined;
  const connections = new Map<string, Promise<DeviceConnection>>();
  const statementKey = "cf.row.delegation." + server.identity;
  const statements = binaryRecords();
  const legacy = localStorage.getItem(statementKey);
  if (legacy !== null) {
    await statements.update(
      statementKey,
      (prior) => prior ?? Uint8Array.fromBase64(legacy),
    );
    localStorage.removeItem(statementKey);
  }
  const device = await login.authenticate(async (_verb, bytes) => {
    await statements.write(statementKey, bytes);
  }, server.now);
  const principal = device.principal;
  if (route === "personal") {
    history.replaceState(
      history.state,
      "",
      rowLocation(new URL(location.href), {
        address: `cf://${location.host}/${principal}/~root`,
        embed: false,
      }),
    );
  }
  const current = route === "personal"
    ? readLocation(new URL(location.href))
    : route;
  async function end(message: EndSession) {
    if (ending || stopped) return;
    if (
      current && pattern && message.kind === "closing" &&
      message.reason === "restart"
    ) {
      // A directory rebind retires the browser engine. Reopen the whole
      // subscription through the tab journal, as for a transport loss.
      restartDelay = message.retryAfterMs ?? 0;
      primary.socket.close();
      return;
    }
    ending = true;
    release();
    try {
      if (!await session.end(message)) {
        document.body.replaceChildren(
          element("p", "Session ended (" + message.reason + ")."),
        );
        if (current) {
          action(document.body, "Reconnect", () => {
            location.reload();
            return Promise.resolve();
          });
        } else {
          document.body.append(
            element("p", "Reopen the invitation link to try again."),
          );
        }
      }
    } catch {
      document.body.append(
        element(
          "p",
          "Could not verify the replacement build. Your unconfirmed actions are still on this page.",
        ),
      );
    }
  }

  /** Rechecks the pinned deployment after the requested restart interval. */
  async function reconnect() {
    if (restartDelay !== undefined) {
      const delay = restartDelay;
      restartDelay = undefined;
      if (delay) await new Promise((resolve) => setTimeout(resolve, delay));
      if (stopped || ending) return;
      if ((await deployment()).identity !== server.identity) {
        throw new Error("Deployment identity changed");
      }
    }
    if (!stopped && !ending) await session.boot();
  }

  function connect(did: string) {
    if (stopped || ending) throw new Error("Session closed");
    const cached = connections.get(did);
    if (cached) return cached;
    const pending = connectDevice(server, device, did, end).then(
      (connection) => {
        connection.socket.addEventListener(
          "close",
          () => connections.delete(did),
          { once: true },
        );
        if (stopped) {
          connection.socket.close();
        }
        return connection;
      },
    ).catch((error) => {
      connections.delete(did);
      throw error;
    });
    connections.set(did, pending);
    return pending;
  }
  async function record(verb: Parameters<RecordStatement>[0], bytes: Bytes) {
    const { driver } = await connect(principal);
    const instance = await driver.spaceInstance();
    const api = await driver.describe(instance);
    const method = api.exports.find((e) =>
      e.kind === "verb" && e.name === verb
    );
    if (!method) throw new Error("Deployment cannot record delegations");
    committed(
      await driver.call(
        method.id,
        spaceArguments(new Map([[1, { kind: "bytes", value: bytes }]])),
        { instance },
      ),
    );
  }
  const origin = document.querySelector<HTMLMetaElement>(
    "meta[name=embedding-origin]",
  )?.content;
  const runtime: Runtime = {
    device,
    deployment: server,
    host: current?.embed && origin
      ? {
        origin,
        lifetimeMs: 10_000n,
        prompt: promptRoot,
        record,
      }
      : undefined,
    listen(active) {
      session = active;
      return () => {
        stopped = true;
        release();
        for (const connection of connections.values()) {
          connection.then((c) => c.socket.close(), () => {});
        }
      };
    },
    peer: {
      async connect() {
        primary = await connect(
          current ? localSpace(current.address) : principal,
        );
        primary.driver.onFrame((frame) => {
          for (const outcome of frame.outcomes) {
            session.settle(outcome).catch((error) =>
              console.error("Cannot update saved actions", error)
            );
          }
        });
        primary.socket.addEventListener("close", () => {
          if (!ending && !stopped && current) {
            release();
            document.body.replaceChildren(
              element("p", "Connection interrupted. Reconnecting…"),
            );
            reconnect().catch(report);
          }
        }, { once: true });
      },
      async subscribeFresh() {
        if (!current) return;
        release();
        // A directory write can retire an open engine. Record the new
        // device before subscribing to the root on its own socket.
        let pending = false;
        const statement = await statements.read(statementKey);
        if (statement instanceof Uint8Array) {
          try {
            await record("record-delegation", statement.slice());
            await statements.update(
              statementKey,
              (current) =>
                current instanceof Uint8Array &&
                  current.length === statement.length &&
                  current.every((byte, i) => byte === statement[i])
                  ? undefined
                  : current,
            );
          } catch {
            pending = true;
          }
        }
        unmount = await displayPanels(
          current,
          device,
          session,
          connect,
          async (root, sub) => {
            const active = await mountPattern(
              root,
              sub,
              assets ?? resources(await verifiedBuild(server)),
              server,
              device,
              session,
              end,
              report,
              current.embed || self !== top || !sub.instance
                ? undefined
                : async (input, planHash) => {
                  try {
                    await proposeSpaceAct(
                      device,
                      connect,
                      current.address,
                      sub.instance!,
                      planHash,
                      input,
                    );
                  } catch (error) {
                    report(error);
                  }
                },
              {
                onTitleChange(value) {
                  title = value;
                  document.title = value || current.address;
                },
                onOpenAddress(address, newTab) {
                  const authority = new URL(address).host;
                  const base = authority === location.host
                    ? new URL(location.href)
                    : new URL("https://" + authority);
                  const url = rowLocation(base, {
                    address,
                    embed: current.embed,
                  });
                  if (newTab) {
                    globalThis.open(url, "_blank", "noopener,noreferrer");
                  } else location.assign(url);
                },
                onOpenExternalUrl(url, needsReview) {
                  const open = () =>
                    globalThis.open(url, "_blank", "noopener,noreferrer");
                  if (!needsReview) {
                    open();
                    return;
                  }
                  // RULING-PENDING(LABEL-109) Show the complete destination
                  // on a modal surface owned by the shell.
                  const dialog = element("dialog");
                  const destination = element("pre", url);
                  destination.style.whiteSpace = "pre-wrap";
                  destination.style.overflowWrap = "anywhere";
                  dialog.append(
                    element("h2", "Open this external link?"),
                    destination,
                  );
                  action(dialog, "Cancel", () => {
                    dialog.close();
                    return Promise.resolve();
                  });
                  action(dialog, "Open link", () => {
                    if (root.isConnected && !stopped && !ending) open();
                    dialog.close();
                    return Promise.resolve();
                  });
                  dialog.addEventListener("close", () => dialog.remove(), {
                    once: true,
                  });
                  document.body.append(dialog);
                  dialog.showModal();
                },
              },
            );
            if (stopped || ending || !root.isConnected) {
              await active?.close();
              return;
            }
            if (!active) return;
            pattern = active;
            page.commonfabric = {
              ...page.commonfabric,
              viewSettled: active.whenSettled,
            };
            active.socket.addEventListener("close", () => {
              if (pattern === active && !stopped && !ending) {
                primary.socket.close();
              }
            }, { once: true });
          },
        );
        if (pending) {
          document.body.append(
            element(
              "output",
              "Device linked. Recording the delegation is pending.",
            ),
          );
        }
      },
      send(bytes) {
        if (pattern) return pattern.send(bytes);
        if (primary.socket.readyState !== WebSocket.OPEN) return false;
        primary.socket.send(bytes);
        return true;
      },
      discard() {
        release();
        document.body.replaceChildren();
      },
      replace(build) {
        const resume = current
          ? location.href
          : rowLocation(new URL(location.href), {
            address: `cf://${location.host}/${principal}/~root`,
            embed: false,
          }).href;
        history.replaceState(
          {
            ...history.state,
            cfUpdate: build.manifest.identifier,
          },
          "",
          resume,
        );
        location.reload();
      },
    },
    display(state) {
      if (state.address !== current?.address) location.reload();
      else document.title = title || state.address;
    },
  };
  return { runtime, connect, principal };
}

/** Preserves a pending-action dialog on a refused handshake. */
function report(error: unknown) {
  document.body.append(
    element("p", error instanceof Error ? error.message : "Shell unavailable"),
  );
}

/**
 * Opens invitations lazily so the fragment is gone before any network
 * request. The page's entry consumes a device link before it calls this. An
 * earlier build that loads this one passes no link, since it consumed the
 * fragment itself.
 */
export async function startRowShell(
  initialUrl = location.href,
  assets?: PatternAssets,
  initialDeviceLink: DeviceLinkFragment = { kind: "absent" },
) {
  // The HTML bootstrap captures the URL before importing this module.
  if (looksLikeDeviceLink(new URL(initialUrl).hash)) initialUrl = location.href;
  const login = deviceLogin(initialDeviceLink, report);
  let joining: ReturnType<typeof browserRuntime> | undefined;
  async function invitation(address: string, route?: string) {
    const did = localSpace(address);

    joining ??= deployment().then((server) => browserRuntime(server, login))
      .then(
        async (app) => {
          await startSession(app.runtime);
          return app;
        },
      );
    const app = await joining;
    const remote = await app.connect(did);
    return {
      ...app,
      did,
      instance: route ?? await remote.driver.spaceInstance(),
      remote,
    };
  }
  try {
    if (history.state?.cfUpdate && !location.pathname.startsWith("/join")) {
      const build = await verifiedBuild(await deployment());
      history.replaceState({ cfTab: history.state.cfTab }, "");
      login.dispose();
      const url = URL.createObjectURL(await build.file("main.js").blob());
      try {
        const module = await import(url);
        if (typeof module.startRowShell === "function") {
          // This build consumed the device link before it loaded the next.
          await module.startRowShell(initialUrl, resources(build), {
            kind: "absent",
          });
        }
      } finally {
        URL.revokeObjectURL(url);
      }
      return;
    }
    return await bootRowShell({
      async preview(
        { address, instance: route, arguments: { secret, invitationId } },
      ) {
        const { remote, instance } = await invitation(address, route);
        return previewInvitation(remote, instance, invitationId, secret);
      },
      async join(
        { address, instance: route, arguments: { secret, invitationId } },
      ) {
        const { connect, principal, did, instance, remote } = await invitation(
          address,
          route,
        );
        const personal = await directoryFor(connect, principal);
        const target = membershipTarget(
          remote.driver,
          principal,
          location.host,
          did,
          instance,
        );
        await joinRowSpace(target, personal, invitationId, secret);
        location.replace(rowLocation(new URL(location.href), {
          address: address.replace(/~space$/, "~root"),
          embed: false,
        }));
      },
    }, async () => {
      const server = await deployment();
      const personal = ["/", "/index.html"].includes(
        location.pathname,
      );
      const state = personal
        ? "personal"
        : readLocation(new URL(location.href));
      if (state !== "personal" && state.embed) await embeddingBuild(server);
      const app = await browserRuntime(server, login, state, assets);
      return app.runtime;
    }, initialUrl);
  } catch (error) {
    login.discardPending();
    report(error);
  }
}
