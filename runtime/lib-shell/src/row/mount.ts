/**
 * Opens a canonical address and draws its compiled interface in an element
 * of the page, with one browser core per mount on a shared engine session.
 */

import {
  changedReview,
  componentBindings,
  decodeClientMessage,
  DeploymentUnavailable,
  type EndSession,
  fileSession,
  FrameReader,
  invitesBack,
  isUnseenReview,
  openWorkerCore,
  type Reason,
  type RendererOptions,
  RowClientHost,
  type ViewSubscription,
  WebSocketRowTransport,
  type WorkerCore,
} from "@commonfabric/client";
import {
  formatAddress,
  parseAddressStrict,
} from "@commonfabric/client/address";
import {
  type Described,
  type EventOutcome,
  interfaceExport,
  type RefusalMessage,
  type ResolvedMessage,
  viewRefusalMessage,
  type Welcome,
  withheldViewMessage,
} from "@commonfabric/client/protocol";

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import {
  type PeopleProvider,
  providePeople,
} from "../../../client/src/bindings/people.ts";
import { registerComponents } from "../../../client/src/boot/components.ts";
import { RowDisconnected } from "../../../client/src/driver/connection.ts";
import { guestSession } from "../../../client/src/guest/compiled.ts";
import type { UnconfirmedAction } from "../../../client/src/host/pending-events.ts";
import { closeInOrder } from "../../../client/src/host/signing-queue.ts";
import type { HostTheme } from "../../../ui/src/v2/components/cf-theme/row.ts";
import { provideSoundPreference } from "../../../ui/src/v2/components/cf-tones/preference.ts";
import { Backoff, ServerUnavailable } from "./backoff.ts";
import {
  connectDevice,
  type DeviceConnection,
  DeviceHandshakeInterrupted,
} from "./connection.ts";
import { type DeviceIdentity, spaceDigest } from "./device-identity.ts";
import { untilSaved } from "./leaving.ts";
import { pageNotice } from "./notice.ts";
import {
  addReport,
  LimitNotice,
  showReportsOf,
  unsavedNotices,
} from "./notices.ts";
import {
  type Deployment,
  type Recovered,
  RowSession,
  type VerifiedBuild,
} from "./reload.ts";
import { RefusalNotice } from "./refusal.ts";
import { describeSettled, resolveSettled } from "./settle.ts";
import { unsavedTexts } from "./unsaved-texts.ts";

export type { HostTheme, PeopleProvider };
export type {
  PersonAnswer,
  PersonReference,
  PersonResult,
  PersonState,
} from "../../../client/src/bindings/people.ts";

/** Shortens a value to what fits into a message. */
function excerpt(value: string) {
  const letters = [...value.trim().replace(/\s+/g, " ")];
  return letters.length > 60
    ? letters.slice(0, 59).join("") + "…"
    : letters.join("");
}

/** Says who may do what a role is needed for. */
const holders = {
  sender: "Only members of this space can do this.",
  reader: "Only people who can read this space can do this.",
  writer: "Only people who can edit this space can do this.",
  owner: "Only an owner of this space can do this.",
};

/** Says why a session cannot do something, whoever its person is. */
const sessions = {
  ended: "You were signed out. Sign in to continue.",
  scope: "The access that this session was given does not cover this action.",
};

/** Says why the page does not show what an action did to it. */
const UNRETURNED = "Your action was saved. The connection ended before this " +
  "page learned what the action changed here. You do not need to repeat it.";

/** Why the server refused a view, where it says so. */
type RefusalCode = Extract<RefusalMessage, { reason: "refused" }>["code"];

/**
 * Says why an action was refused. From the server, only the public text of a
 * handler and the name of a limit are shown. The message is drawn outside the
 * pattern's box, so it says that the handler's text comes from the pattern. A
 * value that a person could not see comes from their own page, which already
 * holds it.
 */
export function refusalMessage(reason: Reason): string {
  if (reason === changedReview) {
    return "The page changed while you pressed. Look again and press once more.";
  }
  if (isUnseenReview(reason)) {
    const value = excerpt(reason.value ?? "");
    const part = value ? `“${value}”` : "a part of this control";
    return reason.unseen === "covered"
      ? `Nothing happened, because ${part} is hidden or hard to read. Your press would confirm it.`
      : `Nothing happened, because ${part} was out of view. Look at it and press once more.`;
  }
  switch (reason.class) {
    case "handler":
      return reason.detail
        ? "The pattern says: " + reason.detail
        : "The pattern refused this action.";
    case "policy":
      return "This action is not allowed by the space’s policy.";
    case "role":
      return reason.case
        ? holders[reason.case]
        : "Your role in this space does not allow this.";
    case "session":
      return reason.case
        ? sessions[reason.case]
        : "This session cannot do this.";
    case "unsupported":
      return "This action is not supported yet.";
    case "not-found":
      return "What this action needs does not exist, or you cannot open it.";
    case "invalid":
      return "This action does not accept what the page sent.";
    case "expired":
      return "This action arrived too late. Try it again.";
    case "dependency":
      return "An earlier action did not succeed, so this one was not done.";
    case "guard":
      return "Something changed at the same time. Look again and try once " +
        "more.";
    case "evidence":
    case "stale-render":
      return "The page changed before this action arrived. Check the page and " +
        "try again.";
    case "budget":
      if (reason.detail?.limit === "daily-calls") {
        return `This space has used the ${reason.detail.value} paid requests ` +
          "that people can cause in a day. More are possible from 00:00 UTC.";
      }
      return reason.detail
        ? `This action reached the limit “${reason.detail.limit}” ` +
          `(${reason.detail.value}).`
        : "This action reached a limit of the server.";
    case "unknown":
      return "The server refused this action for a reason that this version " +
        "of the page does not know.";
    case "unavailable":
      return "Something that this action needs cannot be reached now. Try it " +
        "again later.";
  }
}

/** Requests for the embedding application. Only it may navigate or open a tab. */
type MountCallbacks =
  & Pick<
    RendererOptions,
    "onOpenAddress" | "onOpenExternalUrl" | "onTitleChange" | "urlParameters"
  >
  & {
    /** Host styling inherited by native controls and sandboxed guests. */
    theme?: HostTheme;
    /**
     * Says who a person reference is to this viewer. A face a pattern draws
     * (`cf-profile-badge`) asks it, in batches, and asks again when it
     * announces a change. The answers stay in the face: no pattern reads
     * them. Without one, every face draws as not in the viewer's people.
     */
    people?: PeopleProvider;
    /** Keeps a rehearsal branch alive from submission through its receipt. */
    onSubmit?: () => void;
    /** Refreshes the timeline after a pattern action commits. */
    onCommit?: () => void;
    /**
     * Shows text that was not saved after its view had left the page. It
     * belongs to the person who used the view, so show it to nobody else. By
     * default it is at the end of the page while that person is the last who
     * mounted a view.
     */
    onUnsavedText?: (notice: HTMLElement) => void;
  };

/** The worker and core of a build, served from the page's own origin. */
export interface PatternAssets {
  /** Module worker path. */
  worker: string;

  /** Browser core path. */
  wasm: string;

  /**
   * Path of the document that holds a guest frame. A page whose policy
   * admits no inline script needs one. Without it, the page embeds each
   * guest itself.
   */
  guestHolder?: string;

  /**
   * Hands over a worker that the page started before a view needed it, once.
   * Without one, or after that, a view starts its own.
   */
  startedWorker?: () => WorkerCore | undefined;
}

/** Locates the document that holds a guest frame, on the page's own origin. */
export function holderLocation({ guestHolder }: PatternAssets) {
  return guestHolder === undefined
    ? undefined
    : new URL(guestHolder, location.origin);
}

/** Reads the current connection's welcome on each request for this view. */
export function filesForView(
  base: URL,
  welcome: () => Pick<Welcome, "token" | "offers">,
  { space, instance, branch }: Pick<
    ViewSubscription,
    "space" | "instance" | "branch"
  >,
) {
  if (!instance || branch !== undefined) return;
  return fileSession(
    base,
    () => welcome().token.toHex(),
    space,
    instance,
    () => welcome().offers?.includes("computed-files") === true,
  );
}

/**
 * Renders one view subscription in `root` on the device engine session,
 * keeping pattern gestures in the session's journal through reconnect and
 * replacement. Returns nothing when `root` left the document or the session
 * asked for a fresh subscription before the first screen.
 *
 * The page moves the view to another connection with `reconnect`, after a
 * renewal or a lost connection. The view subscribes from the positions it
 * holds, and keeps its drawing and the values that belong to this tab. Where
 * the server refuses that subscription, the view removes what it has drawn and
 * calls `onWithdrawn` with the reason. After `unknown` the address is not
 * opened again in the same session (CONN-28).
 */
export async function mountPattern(
  root: HTMLElement,
  sub: ViewSubscription,
  assets: PatternAssets,
  server: Deployment,
  device: DeviceIdentity,
  session: RowSession,
  connection: DeviceConnection,
  report: (error: unknown) => void,
  onSpaceAct?: (
    input: Readonly<Record<string, unknown>>,
    planHash: string,
    view: ViewSubscription,
    pageSubId: number,
  ) => Promise<void>,
  callbacks: MountCallbacks & {
    onWithdrawn?: (code: RefusalCode) => void;
    unsaved?: ReturnType<typeof unsavedNotices>;

    /** Whether this subscription can still replace the view. */
    current?: () => boolean;
  } = {},
) {
  // A replacement connection routes each outstanding answer to its original view.
  const issued = new Set<string>();
  let host: RowClientHost | undefined;
  // An outcome can arrive on a connection just before the view leaves it.
  const settleDetached = (outcome: EventOutcome) => {
    if (outcome.kind !== "busy") {
      issued.delete(outcome.clientEventId);
      host?.settle(outcome);
    }
    session.settle(outcome).catch(report);
  };
  const { socket, engine, welcome } = connection;
  sub = drawingFor(sub, welcome.offers);
  const first = engine.takeFirst(sub, settleDetached);
  let view = first?.view ?? engine.mount(undefined, settleDetached);
  sub = { ...sub, subId: view.subId };
  const live = new WebSocketRowTransport();
  let current = connection;
  // A view that was left is off the page, and still sends what was typed.
  let left = false;
  let closed = false;
  const startWorker = () =>
    assets.startedWorker?.() ?? openWorkerCore(
      new URL(assets.wasm, location.origin),
      new URL(assets.worker, location.origin),
    );
  let worker: ReturnType<typeof openWorkerCore> | undefined;
  try {
    // Compile the deployment's core during the opening read. Only a checked
    // baseline can start the pattern or attach the worker to the transport.
    if (first) worker = startWorker();
    const screen = await (first?.screen ?? view.open(sub));
    const identifiers = new FrameReader(screen.identifiers, "payload");
    const sessionId = identifiers.identifier();
    if (
      identifiers.text() !== device.principal ||
      identifiers.identifier() !== sub.space ||
      identifiers.identifier() !== sub.instance
    ) {
      throw new Error("Unexpected pattern subscription target");
    }
    if (
      !root.isConnected || !await session.receive(sub.space, screen) ||
      !root.isConnected || callbacks.current?.() === false
    ) {
      worker?.close();
      view.close();
      return;
    }
    showReportsOf(device.principal);
    connection.keepPlans(sub.space, screen.plans);
    registerComponents();
    live.connect(socket, view);
    worker ??= startWorker();
    const notice = new RefusalNotice(pageNotice(root));
    const names = new Map<string, string>();
    let pageName: string | undefined;
    const label = (controlName?: string) =>
      [pageName, controlName].flatMap((part) => part ? [excerpt(part)] : [])
        .join(" · ") || "Pattern action";
    const refused = (reason: Reason) => {
      if (!closed && root.isConnected) notice.show(refusalMessage(reason));
    };
    const limit = new LimitNotice(root, document.createElement("p"));
    const unsaved = callbacks.unsaved ?? unsavedNotices(root);
    const guests = guestSession(
      server.base,
      device.principal,
      () => current.welcome,
      report,
      holderLocation(assets),
    );
    const provider = document.createElement("cf-theme");
    // A previous build may have registered the element in this document.
    const setTheme = (theme?: HostTheme) => {
      if (
        "setHostTheme" in provider &&
        typeof provider.setHostTheme === "function"
      ) {
        provider.setHostTheme(theme);
      } else if (theme) {
        throw new Error("The registered cf-theme does not support host themes");
      }
    };
    setTheme(callbacks.theme);
    providePeople(provider, callbacks.people);
    provideSoundPreference(
      provider,
      device.principal,
      sub.space,
      sub.instance ?? "root",
    );
    let recovery: Promise<void> | undefined;
    let settleRecovered: Recovered | undefined;
    const forwardRecovered: Recovered = (outcome, problem) =>
      settleRecovered?.(outcome, problem);
    const drawing = host = new RowClientHost({
      document,
      root: provider,
      sessionId,
      nextRequestId: () => view.nextRequest(),
      nextPartId: () => view.nextPart(),
      core: worker.core,
      releaseCore: worker.close,
      codec: browserCoreCodec,
      confirmReview: (review) =>
        device.reviewPattern(() => Promise.resolve(review)),
      onSpaceAct: onSpaceAct &&
        ((input, plan, origin) => onSpaceAct(input, plan, origin, sub.subId)),
      files: (view) => filesForView(server.base, () => current.welcome, view),
      renderer: {
        onOpenAddress(address, newTab) {
          if (!left && root.isConnected) {
            callbacks.onOpenAddress?.(address, newTab);
          }
        },
        onOpenExternalUrl(url) {
          if (!left && root.isConnected) {
            callbacks.onOpenExternalUrl?.(url);
          }
        },
        onTitleChange(title) {
          pageName = title?.trim();
          if (!left && root.isConnected) callbacks.onTitleChange?.(title);
        },
        urlParameters: callbacks.urlParameters && {
          read: (name) => callbacks.urlParameters!.read(name),
          write(name, value) {
            if (!left && root.isConnected) {
              callbacks.urlParameters!.write(name, value);
            }
          },
        },
        onPress: () => notice.hide(),
        components: componentBindings,
        guests,

        onWithheld() {
          if (!closed && root.isConnected) {
            report(new Error(withheldViewMessage));
          }
        },

        // The receipt reports the reason for a reconciled event once.
        onRefused: ({ event, reason }) => {
          // The message about a limit says more than the uniform one.
          if (event === undefined && !limit.shown) refused(reason);
        },
      },
      entryCounter: {
        count(entry) {
          performance.clearMarks("row-" + entry);
          performance.mark("row-" + entry);
        },
      },
      transport: {
        requiresStoredOwner: live.requiresStoredOwner,
        listen: live.listen.bind(live),
        close: live.close.bind(live),
        deliverySequence: live.deliverySequence.bind(live),
        get welcome() {
          return current.welcome;
        },
        send(bytes, _createdAtMs, independentOf, unanswered) {
          const message = decodeClientMessage(bytes);
          if (message.kind !== "event") return live.send(bytes);
          // The journal owns retransmission after a busy reply.
          if (
            !session.pending.some((e) =>
              e.clientEventId === message.clientEventId
            )
          ) {
            if (session.paused) return false;
            // The core supplies the binding. This mount owns its branch.
            view.track(message.clientEventId);
            issued.add(message.clientEventId);
            callbacks.onSubmit?.();
            session.submit(
              sub.branch === undefined || message.space !== sub.space
                ? message
                : { ...message, branch: sub.branch },
              names.get(message.clientEventId) ?? label(),
              independentOf,
              unanswered,
            );
            names.delete(message.clientEventId);
          }
          return true;
        },
      },
      recoverEvents(recovered, newSession, subscribed) {
        settleRecovered = recovered;
        const { socket } = current;
        recovery = session.reconnected(
          forwardRecovered,
          newSession ? socket : undefined,
          subscribed,
        );
        return recovery.catch((error) => {
          // The next connection checks the actions again.
          if (socket.readyState === WebSocket.OPEN) throw error;
        });
      },
      awaitingOutcome: (id) => session.awaitingOutcome(id),
      hasPendingReplay: (wake) => session.hasPendingReplay(wake),
      unsavedTexts: unsavedTexts(server.identity, device.principal),
      dropEvent(id) {
        issued.delete(id);
        session.drop(id);
      },
      onInvocation(id, time, controlName) {
        notice.made(id, time);
        names.set(id, label(controlName));
      },
      onUnreturned: () => notice.show(UNRETURNED),
      onRestated(event) {
        if (!closed) session.restate(event);
      },
      onOutcome(outcome) {
        if (closed) return;
        names.delete(outcome.clientEventId);
        view.acknowledge(outcome.clientEventId, outcome.kind);
        if (outcome.kind !== "busy") issued.delete(outcome.clientEventId);
        notice.settle(
          outcome,
          root.isConnected && !session.discarded(outcome.clientEventId),
        );
        session.settle(outcome).catch((error) =>
          console.error("Cannot update saved actions", error)
        );
        if (left) return;
        if (outcome.kind === "refused" || outcome.kind === "rejected") {
          if (!session.discarded(outcome.clientEventId)) {
            refused(outcome.reason);
          }
        } else if (outcome.kind === "committed") {
          callbacks.onCommit?.();
        }
      },
      onUnsavedText(notice) {
        if (closed) return;
        if (!left) return unsaved.show(notice);
        const { onUnsavedText } = callbacks;
        if (onUnsavedText) return onUnsavedText(notice);
        addReport(notice, device.principal);
      },
      onError: session.errors(
        assets.wasm,
        () => closed ? undefined : current,
        report,
      ),
      onRenderIssues: (issues) =>
        console.warn("Pattern rendering issues", issues),
      onRedrawn: () =>
        console.warn("The server's first screen differed and was drawn again"),
      onSubscriptionRefused(_, request, bound, code) {
        const ended = request === "subscribe" && !closed;
        if (ended && bound) {
          // The host draws the view again once it is within the limit.
          limit.show(bound);
          return;
        }
        report(new Error(viewRefusalMessage(bound, code)));
        if (ended) withdraw(code);
      },
      onLoadingChange(id, loading) {
        if (id === sub.subId) limit.update(loading);
      },
    });
    // The person may no longer read what the view shows.
    const withdraw = (code: RefusalCode) => {
      if (left) return;
      left = true;
      limit.remove();
      drawing.unmount(sub.subId);
      callbacks.onWithdrawn?.(code);
    };
    const stopReload = session.beforeReload(() => drawing.prepareReload());
    const detach = session.attach((outcome) => {
      issued.delete(outcome.clientEventId);
      drawing.settle(outcome);
    });
    let departure: Promise<void> | undefined;
    let ending: Promise<void> | undefined;
    drawing.subscribe(sub);
    unsaved.replaceView(provider);
    return {
      /** The socket of the session the view is on now. */
      get socket() {
        return current.socket;
      },
      /** The page and all open parts give up their subscriptions together. */
      get subscriptions() {
        return view.subscriptions;
      },

      /** The history branch the view shows, or nothing for the space itself. */
      branch: sub.branch,
      setTheme,
      whenSettled: () => left ? Promise.resolve() : drawing.whenSettled(),
      gesturesEntered: () => drawing.gesturesEntered(),
      /** The actions that are lost if the view closes now. */
      get unentered(): LostAction[] {
        return drawing.unentered.map(({ event, view }) => ({
          space: view.space,
          instance: view.instance,
          label: label(event.controlName),
        }));
      },
      journalUnsent: () => drawing.journalUnsent(),
      /**
       * Resolves once the server has what a person typed. Rejects when the
       * view shows text that was not saved. Returns nothing when no text waits,
       * and while the session sends nothing.
       */
      textSaved: () =>
        closed || session.paused ||
          current.socket.readyState !== WebSocket.OPEN
          ? undefined
          : drawing.textSaved(),
      /**
       * Keeps in the tab what the server does not have yet, for the next page
       * of the space. Returns whether nothing is missing there. With
       * `leaving`, that page comes now, and no editor asks the person to stay.
       */
      keepTexts: (leaving?: boolean) => closed || drawing.keepTexts(leaving),
      /**
       * Takes the view off the page. It stays open, also on another
       * connection, until the server has what a person typed. Then close it.
       */
      leave() {
        if (!departure) {
          // A report on the page moves to the place for views that were left.
          left = true;
          const saved = drawing.leave();
          notice.hide();
          limit.remove();
          unsaved.close(
            callbacks.onUnsavedText ??
              ((notice) => addReport(notice, device.principal)),
          );
          provider.remove();
          departure = saved ? untilSaved(saved) : Promise.resolve();
        }
        return departure;
      },
      close() {
        if (ending) return ending;
        left = true;
        // The host reports text that the tab has no room for, and gives its
        // waiting events to the journal.
        ending = drawing.close();
        closed = true;
        view.close();
        session.releaseBaseline(sub.space, sub.subId);
        session.releaseRecovered(forwardRecovered);
        stopReload();
        detach();
        notice.hide();
        limit.remove();
        if (!callbacks.unsaved) unsaved.close();
        provider.remove();
        return ending;
      },
      send: live.send.bind(live),
      async reconnect(next: DeviceConnection) {
        if (closed) {
          next.socket.close();
          throw new Error("Row session closed");
        }
        next.engine.continueAfter(current.engine);
        view = next.engine.mount(sub.subId, settleDetached, issued);
        guests.retire();
        current = next;
        live.connect(next.socket, view);
        await recovery;
      },
    };
  } catch (error) {
    worker?.close();
    live.close();
    view.close();
    throw error;
  }
}

/**
 * Asks for the changes of the first screen only if the server knows that a page
 * draws them before its core has rendered. Another server can fail the whole
 * delivery when it cannot make them.
 */
export function drawingFor(
  sub: ViewSubscription,
  offers: readonly string[] = [],
): ViewSubscription {
  return {
    ...sub,
    includeChanges: sub.includeChanges && offers.includes("first-drawing"),
  };
}

/** A view `mountPattern` drew. */
type Mounted = NonNullable<Awaited<ReturnType<typeof mountPattern>>>;

/** A resolved address's target, as the directory returns it. */
export type ResolvedTarget = Extract<
  ResolvedMessage["result"],
  { kind: "found" }
>;

/**
 * Returns the subscription that draws the interface of a resolved target, or
 * nothing when its plan exports no interface there. An instance defaults
 * to `[UI.web]` when present, then `[UI]`. An explicit export selects its own view.
 */
export function interfaceView(
  result: ResolvedTarget,
  description: Described,
  target?: string,
): ViewSubscription | undefined {
  const designation = result.target;
  const ui = interfaceExport(designation, description, target);
  if (!ui) return;
  return {
    space: result.space,
    instance: ui.origin?.instance ??
      (designation.kind === "row" ? designation.instance : result.entity),
    view: ui.id,
    subId: 1,
    parameters: new Uint8Array(),
    window: { cursor: new Uint8Array(), count: 65536 },
    includeChanges: true,
  };
}

/** Whether an attempt lost its connection, or could not make one. */
function lostConnection(error: unknown) {
  return error instanceof DeviceHandshakeInterrupted ||
    error instanceof DeploymentUnavailable ||
    error instanceof RowDisconnected;
}

/**
 * An action that may be lost with its mount. One without a `clientEventId` was
 * still on its way through the page, so the server never got it.
 */
export type LostAction =
  & Pick<UnconfirmedAction, "space" | "label">
  & Partial<UnconfirmedAction>;

/**
 * What ended a mount. `unconfirmed` lists actions that are lost unless the
 * server has run them. Actions restored from `journal` are not in it, because
 * they are still saved there, and a mount with the same `journal` sends them
 * again. After `update` it lists the actions that could not be saved.
 */
export type MountEnd = EndCause & {
  unconfirmed: readonly LostAction[];
};

type EndCause =
  /** The caller closed it. */
  | { kind: "closed" }
  /**
   * The server ended the session and the mount opens no other: an
   * `authority` closing when the device's delegation expired or was revoked,
   * a `protocol` closing when the server could not read a message, or a
   * refusal: `authentication` for a chain that does not hold, or `features`.
   * After `protocol`, an action restored from `journal` can be the message
   * that the server could not read. If the next mount ends in the same way,
   * mount with a new `journal`.
   */
  | { kind: "ended"; message: EndSession }
  /**
   * The mount needs a newer build, which is verified here. The host
   * serves it and mounts again with `journal`, which sends the actions saved
   * under it again.
   */
  | { kind: "update"; build: VerifiedBuild; journal: string }
  /**
   * Opening the address again failed, or the element left the page while
   * the mount opened it.
   */
  | { kind: "failed"; error: unknown };

/** What a mount needs besides its element and address. */
export interface MountOptions extends MountCallbacks {
  /** The row server, which may be on another origin than the page. */
  deployment: Deployment;

  /** The device every session of the mount signs with. */
  device: DeviceIdentity;

  /** The build's worker and core, served from the page's own origin. */
  assets: PatternAssets;

  /**
   * Receives a failure that does not end the mount, such as a render error. If
   * no build can read the pattern's plan, the element stays empty and only this
   * error says why. It defaults to `reportError`.
   */
  onError?: (error: unknown) => void;

  /**
   * Says that the view has lost its connection (`false`), and that it has one
   * again (`true`). In between, the view shows what it last received, or
   * nothing after the server refused the view, and its actions wait in the
   * journal. The mount says nothing of its first
   * connection, of a renewed delegation, or after it has ended.
   */
  onConnectionChange?: (connected: boolean) => void;

  /**
   * Names the journal of actions not yet confirmed. A mount given the
   * journal of a mount that ended with `update` sends the actions saved
   * there again. It defaults to a name of the mount's own.
   */
  journal?: string;
}

/** A compiled interface drawn in an element of the page. */
export interface Mount {
  /** Settles with what ended the mount. */
  readonly ended: Promise<MountEnd>;

  /** The name of the mount's journal. */
  readonly journal: string;

  /**
   * Resolves once the view has applied what the server has sent. It rejects
   * while the mount has no view, until the next one is drawn.
   */
  whenSettled(): Promise<void>;

  /** Replaces host defaults for the current view and future subscriptions. */
  setTheme(theme?: HostTheme): void;

  /**
   * Empties the mount's element, and ends its sessions once the server has
   * what a person typed. After ten seconds without an answer the tab keeps the
   * text, and the next mount of an address in the same space sends it.
   */
  close(): Promise<void>;
}

/**
 * Opens `address` on `options.deployment` as `options.device`, and draws the
 * interface it designates in `element`. An address that names only a space
 * opens the space's root. The mount leaves the page's location, history and
 * title alone. Beyond `element`, it defines the custom elements patterns
 * draw with, unless the page has, shows a pattern's review in a dialog on
 * the page, and shows why an action was refused at the top of the window.
 * Several mounts can share a page.
 *
 * A renewed delegation, a lost connection, a session the server did not
 * renew, and a server restart each move the view onto a new session. The view
 * keeps what it has drawn, focus, text not yet committed, and the values that
 * belong to this tab. While the server cannot be reached, the mount keeps the
 * view, tries again, and says so with `onConnectionChange`. While the server
 * says that it is unavailable, the first session waits too. If the element
 * leaves the page meanwhile, the mount fails when that wait is over. When the
 * server refuses the view, the mount opens the address again and draws it from
 * the start, and tries that again too while the server cannot be reached. Either
 * way the journal checks unconfirmed actions and retries eligible ordinary
 * writes under their original identifiers. Reviewed actions require a fresh
 * gesture after a conclusive miss. Any other end of a session ends the mount,
 * and `ended` says why, also when the server refused the first session.
 *
 * @throws Error when the address is on another deployment, the element is
 * not in a page, the server cannot be reached, or the address resolves to
 * nothing or to no interface.
 */
export async function mountAddress(
  element: HTMLElement,
  address: string,
  options: MountOptions,
): Promise<Mount> {
  const { deployment, device, assets } = options;
  const report = options.onError ?? reportError;
  const journal = options.journal ?? crypto.randomUUID();
  const target = parseAddressStrict(address);
  const space = target.space;
  if (!space || !address.startsWith("cf://" + deployment.base.host + "/")) {
    throw new Error("The address is not on this deployment");
  }
  if (!element.isConnected) throw new Error("The element is not in a page");
  const view = target.entity
    ? address
    : formatAddress({ ...target, entity: { kind: "root" }, tokens: [] });
  const ended = Promise.withResolvers<MountEnd>();
  const unsaved = unsavedNotices(element);
  let pattern: Mounted | undefined;
  let current: { connection: DeviceConnection; retire(): void } | undefined;
  let theme = options.theme;
  // The number of renewals the current pattern's session opened after.
  let chain = 0;
  let renewals = 0;
  let moving: Mounted | undefined;
  let done = false;
  let ending = false;
  // The host has closed the mount, which can still send what was typed.
  let closing = false;
  let restartDelay: number | undefined;
  let unstored: UnconfirmedAction[] = [];
  const unentered: LostAction[] = [];
  let connected = true;
  const backoff = new Backoff();

  function sayConnected(now: boolean) {
    if (connected === now) return;
    connected = now;
    options.onConnectionChange?.(now);
  }

  /** Closes the view, and keeps what `ended` has to name of it. */
  function closeView() {
    const active = pattern;
    pattern = undefined;
    if (!active) return;
    for (const action of active.unentered) unentered.push(action);
    return active.close().catch(report);
  }

  function release() {
    current?.retire();
    current = undefined;
    return closeView();
  }

  // The page of the host can go without closing the mount, and a hidden page
  // can go without another event.
  const keepTexts = () => void pattern?.keepTexts();
  globalThis.addEventListener("pagehide", keepTexts);
  globalThis.addEventListener("visibilitychange", keepTexts);

  function finish(cause: EndCause, listed?: readonly UnconfirmedAction[]) {
    if (done) return;
    if (closing) cause = { kind: "closed" };
    done = true;
    globalThis.removeEventListener("pagehide", keepTexts);
    globalThis.removeEventListener("visibilitychange", keepTexts);
    stopRenewals();
    // The view holds the actions made without a connection. The session takes
    // them only until it closes.
    pattern?.journalUnsent();
    const unanswered = listed ?? session.unsaved;
    session.close(pattern?.subscriptions);
    const released = release();
    const unconfirmed = [...unanswered, ...unentered];
    unsaved.close();
    if (!closing) element.replaceChildren();
    ended.resolve({ ...cause, unconfirmed });
    return released;
  }

  async function end(message: EndSession) {
    if (done || ending) return;
    // The engine closes its socket after each of these, and the view moves to
    // a new session: after the interval that the server asks for, if any, and
    // otherwise after the client's own wait, for a lease that the server did
    // not renew and for a chain that a renewal already replaced.
    if (message.kind === "closing") {
      if (message.reason === "restart" || invitesBack(message)) {
        restartDelay = message.retryAfterMs ?? 0;
        return;
      }
      if (
        message.reason === "expired" ||
        message.reason === "authority" && chain !== renewals
      ) return;
    }
    ending = true;
    const entered = pattern?.gesturesEntered();
    if (entered) {
      await entered;
      if (done) return;
    }
    // An action made from now on could not be saved for the next build.
    release();
    let replacing: boolean;
    try {
      replacing = await session.end(message);
    } catch (error) {
      finish({ kind: "failed", error });
      return;
    }
    if (replacing) return;
    finish({ kind: "ended", message });
  }

  /**
   * Opens a session unless `wanted` has ended meanwhile. A queued closing on
   * a retired socket must not end its replacement.
   */
  const connect = async (wanted = () => true) => {
    let retired = false;
    const connection = await connectDevice(
      deployment,
      device,
      space,
      (message) => retired ? Promise.resolve() : end(message),
    );
    if (done || ending || !wanted()) {
      connection.socket.close();
      throw new Error("Row session closed");
    }
    current?.retire();
    current = {
      connection,
      retire() {
        retired = true;
        closeInOrder(connection.socket);
      },
    };
    return connection;
  };

  /**
   * Boots the session, again after each restart the server announces and
   * while the server is unavailable. With `again`, the host had a view. It then
   * hears that it has no connection, and a lost connection does not end the
   * mount.
   */
  async function open(again = false) {
    while (!done && !ending) {
      await waited(restartDelay !== undefined);
      if (done || ending) return;
      if (!element.isConnected) throw new Error("The element left the page");
      try {
        await session.boot();
        return;
      } catch (error) {
        // The connection dropped while the journal checked its actions. The
        // view is drawn, and moves to the next connection.
        if (
          pattern &&
          (moving === pattern || pattern.socket.readyState !== WebSocket.OPEN)
        ) return;
        if (error instanceof ServerUnavailable) {
          restartDelay = error.retryAfterMs ?? 0;
        } else if (again && lostConnection(error)) {
          restartDelay ??= 0;
        }
        if (restartDelay === undefined) throw error;
        if (again && !done && !ending) sayConnected(false);
      }
    }
  }

  /**
   * Opens the address again after the server refused the view. After `unknown`
   * the session stays, so that sent actions get their answers, and the address
   * opens again when it ends.
   */
  function onWithdrawn(code: RefusalCode) {
    const kept = current;
    if (code !== "unknown" || !kept) return reopen();
    closeView();
    const { socket } = kept.connection;
    const closed = () => {
      if (current !== kept || done || ending) return;
      sayConnected(false);
      reopen();
    };
    if (socket.readyState === WebSocket.CLOSED) return closed();
    socket.addEventListener("close", closed, { once: true });
    // The new session of a view that moved can be the one that refuses it.
    sayConnected(true);
  }

  function reopen() {
    if (closing) return void finish({ kind: "closed" });
    release();
    open(true).catch((error) => finish({ kind: "failed", error }));
  }

  /** Moves the view to a new session when the socket it is on closes. */
  function watch(active: Mounted, renewal: number) {
    const { socket } = active;
    // Recovery can outlast the socket whose receipts it was checking.
    if (socket.readyState === WebSocket.CLOSED) {
      move(active);
      return;
    }
    sayConnected(true);
    chain = renewal;
    socket.addEventListener("close", () => {
      if (pattern !== active || active.socket !== socket || done || ending) {
        return;
      }
      sayConnected(false);
      // A move in progress decides: it ends on a new session or opens the
      // address again.
      if (moving !== active) move(active);
    }, { once: true });
    if (renewal !== renewals) move(active);
  }

  /**
   * Waits before an attempt, if there is a reason to, and forgets the wait that
   * the server asked for.
   */
  async function waited(needed = true) {
    backoff.postpone(restartDelay);
    restartDelay = undefined;
    const delay = needed ? backoff.next() : 0;
    if (delay) await new Promise((resolve) => setTimeout(resolve, delay));
  }

  /**
   * Opens a session for a view that moves. While the server cannot be reached,
   * it tries again after intervals that grow.
   */
  async function reach(active: Mounted) {
    const wanted = () => pattern === active;
    while (true) {
      await waited();
      if (!wanted() || done || ending) throw new Error("Row session closed");
      try {
        return await connect(wanted);
      } catch (error) {
        if (error instanceof ServerUnavailable) {
          restartDelay = error.retryAfterMs;
        }
        if (
          restartDelay === undefined &&
          !(error instanceof ServerUnavailable) &&
          !lostConnection(error)
        ) throw error;
      }
    }
  }

  /**
   * Moves the view onto a session under the device's newest statement and
   * keeps what it has drawn and the values of this tab. When the server
   * refuses that session, the view opens the address again from the start.
   */
  function move(active: Mounted) {
    const renewal = renewals;
    const { socket } = active;
    // A renewal moves the view while its connection is open.
    if (socket.readyState !== WebSocket.OPEN) sayConnected(false);
    moving = active;
    const settled = () => {
      if (moving === active) moving = undefined;
    };
    reach(active).then((next) => active.reconnect(next)).then(
      () => {
        settled();
        if (pattern !== active || done || ending) return;
        watch(active, renewal);
      },
      (error) => {
        settled();
        if (pattern !== active || done || ending) return;
        // The new connection can drop while the journal checks its actions.
        if (
          active.socket !== socket &&
          active.socket.readyState !== WebSocket.OPEN
        ) return move(active);
        report(error);
        reopen();
      },
    );
  }

  const session = new RowSession(
    deployment,
    device.principal,
    journal,
    {
      connect: () => Promise.resolve(),
      async subscribeFresh() {
        if (done || ending || closing) return;
        release();
        const renewal = renewals;
        const connection = await connect();
        try {
          const result = await resolveSettled(connection.driver, view);
          if (result.kind === "unavailable") {
            throw new Error("Server unavailable");
          }
          if (result.kind === "notFound") {
            connection.forgetPlans(spaceDigest(space));
            throw new Error(viewRefusalMessage());
          }
          const sub = interfaceView(
            result,
            await describeSettled(
              connection.driver,
              result.target.kind === "row" && result.target.instance ||
                result.entity,
            ),
          );
          if (!sub) throw new Error("The address has no interface to draw");
          const openingTheme = theme;
          const active = await mountPattern(
            element,
            sub,
            assets,
            deployment,
            device,
            session,
            connection,
            report,
            undefined,
            {
              ...options,
              theme,
              onWithdrawn,
              unsaved,
              current: () =>
                !done && !ending && !closing && renewal === renewals,
            },
          );
          if (!active) {
            // A fresh subscription the session asked for mounted instead,
            // unless the element left the page.
            if (!pattern && !element.isConnected) {
              finish({
                kind: "failed",
                error: new Error("The element left the page"),
              });
            }
            return;
          }
          if (done || ending || closing) {
            await active.close();
            return;
          }
          if (theme !== openingTheme) active.setTheme(theme);
          pattern = active;
          watch(active, renewal);
        } finally {
          if (
            pattern?.socket !== connection.socket &&
            current?.connection === connection
          ) {
            current.retire();
            current = undefined;
          }
        }
      },
      report,
      queryOutcome(event) {
        if (!current) throw new Error("Missing active pattern");
        return current.connection.driver.askOutcome(event);
      },
      send: (bytes) => pattern?.send(bytes) ?? false,
      discard() {
        release();
        unsaved.replaceView();
      },
      replace(build) {
        finish({ kind: "update", build, journal }, unstored);
      },
      warn(actions, proceed) {
        unstored = [...actions];
        proceed();
      },
    },
  );
  // The server ends a session at the expiry of the chain it opened with, so
  // a renewal moves the view to a session under the new statement.
  const stopRenewals = device.onRenewed(() => {
    renewals++;
    if (pattern && moving !== pattern && !done && !ending) move(pattern);
  });
  try {
    await open();
  } catch (error) {
    // A session the server ended while opening reports through `ended`.
    if (!ending) {
      finish({ kind: "failed", error });
      throw error;
    }
    await ended.promise;
  }
  return {
    ended: ended.promise,
    setTheme(next) {
      theme = next;
      pattern?.setTheme(next);
    },
    journal,
    whenSettled: () =>
      pattern?.whenSettled() ?? Promise.reject(new Error("Not mounted")),
    async close() {
      if (done || closing) return void await ended.promise;
      closing = true;
      const departure = pattern?.leave();
      element.replaceChildren();
      await departure;
      await finish({ kind: "closed" });
    },
  };
}
