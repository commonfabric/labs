/** A signed row session for driving a live server without prediction. */

import {
  encodePresence,
  type PresenceMessage,
  type PresentMessage,
} from "../protocol/presence.ts";
import {
  checkedSpaceKey,
  discontinuity,
  sessionSocket,
  socketWelcome,
} from "../host/transport.ts";
import { SigningQueue } from "../host/signing-queue.ts";
import {
  saveOutcomeQuery,
  signInvocation,
  signSave,
} from "../trusted/interaction.ts";
import {
  didFromDigest,
  type SessionKey,
  type SigningKey,
} from "../identity/mod.ts";
import {
  type Bytes,
  type Column,
  decodeRows,
  type Describe,
  type Described,
  type EditorRequest,
  encodeDescription,
  encodeMessage,
  encodeOutcomeQuery,
  encodeResolution,
  encodeSpaceMessage,
  encodeTextEdit,
  type EventMessage,
  eventProvenance,
  type FrameMessage,
  FrameReader,
  type KnownClientMessage,
  listItems,
  type LockMode,
  type OutcomeQuery,
  outcomeQuery,
  type Positions,
  type ReadableExport,
  type Reason,
  type RefusalMessage,
  type Resolve,
  type ResultValue,
  type SavePattern,
  type SourceBundle,
  spacePosition,
  type SpaceRequest,
  spaceVerbs,
  type SubscribeMessage,
  type TextEdit,
  textHandler,
  viewRefusalMessage,
  type ViewWindow,
  type Welcome,
} from "../protocol/mod.ts";

import {
  Connection,
  type Delivery,
  type SessionOptions,
} from "./connection.ts";

import type { EngineSession } from "./engine.ts";

export type { SessionOptions } from "./connection.ts";

interface Root {
  instanceId: string;
  planHash: string;
  rootViewId: number;
}

/** Outgoing messages on one authenticated connection. */
type Request =
  | KnownClientMessage
  | OutcomeQuery
  | Resolve
  | Describe
  | Extract<SpaceRequest, { kind: "create" }>;

type SubscriptionOptions = Partial<
  Pick<
    SubscribeMessage,
    | "space"
    | "instance"
    | "branch"
    | "once"
    | "projection"
    | "view"
    | "window"
    | "parameters"
    | "includeChanges"
    | "heldPlanHashes"
  >
>;

/** Optional destination and evidence for an invocation. */
type CallOptions = Pick<EventMessage, "branch" | "planHash" | "evidence"> & {
  instance?: string;
};

/** The server supplied a reason for an action that did not commit. */
export class ActionRefused extends Error {
  readonly #reason: Reason;

  constructor(reason: Reason) {
    super(reason.class);
    this.#reason = reason;
  }

  /** The reason disclosed to this session. */
  get reason() {
    return this.#reason;
  }
}

/** A directory lookup or view unavailable to this session. */
export class RowUnavailable extends Error {
  /**
   * A missing instance or cursor leaves `code` unset so a paged read can
   * resume from an earlier position.
   */
  constructor(
    message: string,
    readonly code?:
      | "unavailable"
      | "budget"
      | "no-view"
      | "not-supported"
      | "unknown",
  ) {
    super(message);
  }
}

/**
 * A lookup or view that the server cannot serve yet, because it has no capacity
 * or the space is moving or waking. The same request can succeed later.
 */
export class DirectoryBusy extends Error {
  /** `retryAfterMs` is the delay that the server named, if it named one. */
  constructor(readonly retryAfterMs?: number) {
    super("Directory busy");
  }
}

/** Returns the error for a view that the server refused or cannot serve yet. */
export function refusedView(refusal: RefusalMessage) {
  return refusal.reason === "busy"
    ? new DirectoryBusy(refusal.retryAfterMs)
    : unavailable(viewRefusalMessage(), refusal);
}

function unavailable(message: string, refusal: RefusalMessage) {
  const code = refusal.reason === "refused" ? refusal.code : undefined;
  return new RowUnavailable(
    code
      ? viewRefusalMessage(
        refusal.reason === "refused" && refusal.code === "budget"
          ? refusal.bound
          : undefined,
        code,
      )
      : message,
    code === "not-found" ? undefined : code,
  );
}

/** Rows that arrived, or the update of one of them. */
type Rows = Pick<ReturnType<typeof decodeRows>, "edits" | "hasMore">;
type RowUpdate = Extract<Rows["edits"][number], { kind: "update" }>;

/** How often a listing goes back without finding a new row before it fails. */
const MAX_STEPS_BACK = 64;

/**
 * Yields each row of a view of the space instance once, in the view's order.
 * `read` reads the page after the row whose ID it gets, or the first page. The
 * server refuses a page after a row that was removed since, so the reader then
 * goes back to an earlier row. The rows of the view have to keep their places
 * (READ-21).
 */
export async function* pagedRows(
  read: (cursor: Bytes) => Promise<Rows>,
): AsyncGenerator<RowUpdate> {
  const yielded = new Set<string>();
  const path: string[] = [];
  // How many rows the next pages can repeat because the reader went back.
  let repeats = 0;
  let step = 1;
  let stepsBack = 0;
  while (true) {
    const last = path.at(-1);
    let rows: Rows;
    try {
      rows = await read(last ? Uint8Array.fromHex(last) : new Uint8Array());
    } catch (error) {
      if (
        !last || !(error instanceof RowUnavailable) || error.code ||
        ++stepsBack > MAX_STEPS_BACK
      ) throw error;
      repeats += path.splice(-step).length;
      step *= 2;
      continue;
    }
    step = 1;
    const updates = new Map(
      rows.edits.filter((e) => e.kind === "update").map((e) => [e.id, e]),
    );
    const placed = rows.edits.filter((e) => e.kind === "place").sort((a, b) =>
      a.at - b.at
    );
    const known = yielded.size;
    for (const { id } of placed) {
      const update = updates.get(id);
      if (!update) throw new TypeError("Missing row fields");
      path.push(id);
      if (!yielded.has(id)) {
        yielded.add(id);
        stepsBack = 0;
        yield update;
      }
    }
    if (!rows.hasMore) return;
    if (yielded.size > known) continue;
    repeats -= placed.length;
    if (!placed.length || repeats < 0) {
      throw new Error("Incomplete space listing");
    }
  }
}

/** One retained main batch. */
export type HistoryTick = { position: bigint; timeMs: bigint };

/** Private branch ownership and durable event count. */
export type SpaceBranch = {
  id: bigint;
  basePosition: bigint;
  principal: string;
  events: bigint;
};

/** One replay verdict, in branch ingress order. */
export type MergeOutcome = {
  ingress: bigint;
  status: "committed" | "refused" | "undisclosed";
  reason?: number;
};

/** Requests trusted confirmation of the exact recovery target. */
export type ConfirmRecovery = (
  space: string,
  position: bigint,
) => boolean | Promise<boolean>;

/** Keeps extension requests on the same sequence as subscriptions. */
function encodeRequest(request: Request) {
  switch (request.kind) {
    case "outcome":
      return encodeOutcomeQuery(request);
    case "describe":
      return encodeDescription(request);
    case "resolve":
      return encodeResolution(request);
    case "create":
      return encodeSpaceMessage(request);
    default:
      return encodeMessage(request);
  }
}

/** Reads a fixed-width unsigned identifier from a reserved record. */
function unsigned(value?: ResultValue) {
  if (value?.kind !== "bytes" || value.value.length !== 8) {
    throw new TypeError("Invalid unsigned identifier");
  }
  return new FrameReader(value.value, "payload").u64();
}

function integer(value?: ResultValue) {
  if (value?.kind !== "int") throw new TypeError("Expected an integer");
  return value.value;
}

const digest = /^[a-f0-9]{64}$/;

/** Resolves a configured plan to the instance minted for this space. */
async function bootstrap(base: string, token: string, planHash?: string) {
  const response = await fetch(base + "/api/bootstrap", {
    headers: { Authorization: "Bearer " + token },
  });
  if (!response.ok) throw new Error("Bootstrap failed with " + response.status);
  const { spaceId, spaceKey, instances }: {
    spaceId: string;
    spaceKey?: string;
    instances: Root[];
  } = await response.json();
  const root = planHash === undefined
    ? instances[0]
    : instances.find((item) => item.planHash === planHash);
  if (
    !root || !digest.test(spaceId) || !digest.test(root.planHash) ||
    !digest.test(root.instanceId) || !Number.isInteger(root.rootViewId)
  ) {
    throw new Error("Missing or invalid bootstrap root");
  }
  return { spaceId, spaceKey, root };
}

/** One request namespace and ordered transcript for an authenticated session. */
interface Transcript {
  devicePrincipal?: string;
  readonly signing: SigningQueue;
  readonly pendingEvents: Set<string>;
  readonly messages: Delivery[];
  readonly rooms: Set<(message: PresenceMessage) => void>;
  readonly listeners: Set<(frame: FrameMessage) => void>;
  changed: PromiseWithResolvers<void>;
  failure?: Error;
  request: number;
}

/** An invocation whose outcome can be asked for again. */
type Uncertain =
  | EventMessage
  | Pick<SavePattern, "kind" | "branch" | "space"> & { clientEventId: string };

/** A space on a deployment session, with its own verified signing coordinates. */
export class RowDriver {
  readonly #connection: Connection;
  #preparing = 0;
  readonly #welcome?: Welcome;
  readonly #space: string;
  readonly #root?: Root;
  readonly #key: SessionKey;
  #reserved?: { instance: string; planHash: string };
  #spaceKey?: Bytes;
  #lookup?: Promise<void>;
  #reservedPlan?: string;
  readonly #transcript: Transcript;

  private constructor(
    connection: Connection,
    space: string,
    key: SessionKey,
    welcome?: Welcome,
    root?: Root,
    transcript?: Transcript,
  ) {
    this.#key = key;
    this.#connection = connection;
    this.#welcome = welcome;
    this.#space = space;
    if (
      digest.test(space) && key.did === didFromDigest(Uint8Array.fromHex(space))
    ) {
      this.#spaceKey = key.publicKey;
    }
    this.#root = root;
    this.#transcript = transcript ?? {
      signing: new SigningQueue(),
      pendingEvents: new Set(),
      messages: [],
      rooms: new Set(),
      listeners: new Set(),
      changed: Promise.withResolvers<void>(),
      request: 0,
    };
    if (transcript) return;
    connection.bind(this.session, (message) => {
      if (
        !connection.engine &&
        message.seq !== BigInt(this.#transcript.messages.length + 1)
      ) {
        throw new Error("Unexpected session sequence " + message.seq);
      }
      this.#transcript.messages.push(message);
      this.#transcript.changed.resolve();
      this.#transcript.changed = Promise.withResolvers<void>();
      if (message.kind === "frame") {
        for (const listener of this.#transcript.listeners) listener(message);
      }
    }, (error) => {
      this.#transcript.listeners.clear();
      this.#transcript.failure = error;
      this.#transcript.changed.resolve();
      this.#transcript.rooms.clear();
    }, (message) => {
      for (const listener of this.#transcript.rooms) listener(message);
    });
  }

  //
  // Instance members
  //

  /**
   * Addresses another space under the same proof (CONN-12). The caller
   * shares the session's transcript, subscription IDs and close lifetime.
   * Root defaults and signing coordinates stay scoped to the space.
   */
  forSpace(space: string): RowDriver {
    if (!digest.test(space)) throw new TypeError("Invalid space ID");
    if (this.#transcript.failure) throw this.#transcript.failure;
    if (space === this.#space) return this;
    return new RowDriver(
      this.#connection,
      space,
      this.#key,
      this.#welcome,
      undefined,
      this.#transcript,
    );
  }

  /** Connection-local number assigned to this transcript. */
  get session() {
    return this.#welcome?.session ?? 0;
  }

  /** Maximum number of simultaneous sessions advertised by the deployment. */
  get maxSessions() {
    return this.#connection.maxSessions;
  }

  /** Subscribes to unsequenced deltas separately from the event transcript. */
  onPresence(listener: (message: PresenceMessage) => void) {
    this.#transcript.rooms.add(listener);
    return () => this.#transcript.rooms.delete(listener);
  }

  /** Sends a best-effort publication for a subscribed room. */
  present(message: PresentMessage) {
    const limits = this.#welcome?.limits.presence;
    if (
      !this.#welcome?.offers?.includes("presence") || !limits ||
      (message.value?.length ?? 0) > limits.maxPresenceBytes
    ) {
      return false;
    }
    try {
      this.#connection.send(
        encodePresence({ ...message, session: this.session }),
        this.#welcome,
      );
      return true;
    } catch {
      return false;
    }
  }

  /** Acting principal verified against the deployment's welcome. */
  get principal() {
    return this.#welcome?.principal ?? this.#key.did;
  }

  /** The selected root and the executable currently installed there. */
  get root(): Readonly<Root> {
    if (!this.#root) throw new Error("Specify the directory instance and view");
    return this.#root;
  }

  /** All known deliveries, including streams and unrelated deltas. */
  get messages(): readonly Delivery[] {
    return this.#transcript.messages;
  }

  /** Opens a directory session with explicit instance coordinates on the same socket. */
  async openFurtherSession(key: SigningKey, options: SessionOptions = {}) {
    if (this.#transcript.failure) throw this.#transcript.failure;
    const welcome = await this.#connection.open(key, options);
    return new RowDriver(
      this.#connection,
      this.#space,
      key,
      welcome,
    );
  }

  /** Observes new frames, including changes committed by another session. */
  onFrame(listener: (frame: FrameMessage) => void) {
    this.#transcript.listeners.add(listener);
    return () => this.#transcript.listeners.delete(listener);
  }

  /** Resolves a canonical address on main or in a private branch. */
  async resolve(address: string, { branch }: { branch?: bigint } = {}) {
    const engine = this.#connection.engine;
    const opening = branch === undefined && engine?.resolveFirst(address);
    const requestId = opening ? 1 : this.#nextRequest();
    const reply = await this.#request(
      {
        kind: "resolve",
        requestId,
        address,
        branch,
        coordinates: !this.#spaceKey,
      },
      (m) => m.kind === "resolved" && m.requestId === requestId ? m : undefined,
      { opening },
    );
    const { result } = reply;
    if (opening) {
      engine?.resolvedFirst(
        result.kind === "found"
          ? {
            space: result.space,
            designation: result.target,
            instance: result.target.kind === "row" && result.target.instance ||
              result.entity,
          }
          : undefined,
      );
    }
    if (
      reply.spaceKey && result.kind === "found" && result.space === this.#space
    ) {
      this.bindSpaceKey(reply.spaceKey);
      this.#reservedPlan = reply.reservedPlan;
    }
    if (
      branch === undefined && result.kind === "found" &&
      result.target.kind === "instance" && result.space === this.#space &&
      digest.test(this.#space) && address === this.#reservedAddress()
    ) {
      this.#reserved = {
        instance: result.entity,
        planHash: result.target.plan,
      };
    }
    return result;
  }

  /** Coordinates from the connected root are local to its space. */
  #rootFor(space = this.#space) {
    if (space !== this.#space) {
      throw new Error("Cannot use root defaults in another space");
    }
    return this.root;
  }

  /** Requests the structural interface in a space on this deployment. */
  async describe(
    instance?: string,
    { branch, space = this.#space }: { branch?: bigint; space?: string } = {},
  ) {
    instance ??= this.#rootFor(space).instanceId;
    const opening = branch === undefined &&
      this.#connection.engine?.describeFirst(space, instance);
    const requestId = opening ? 2 : this.#nextRequest();
    const description = await this.#request(
      { kind: "describe", requestId, instance, space, branch },
      (m) =>
        m.kind === "described" && m.requestId === requestId ? m : undefined,
      { opening },
    );
    if (opening) this.#connection.engine?.describedFirst(description);
    // A read in another space leaves this driver's signing target unchanged.
    if (space === this.#space && description.spaceKey) {
      this.bindSpaceKey(description.spaceKey);
    }
    return description;
  }

  /** Reads a projected baseline without retaining a subscription. */
  async read(
    view: number,
    options: Partial<
      Pick<
        SubscribeMessage,
        "space" | "instance" | "branch" | "window" | "parameters" | "projection"
      >
    > = {},
    description?: Described,
  ) {
    const instance = options.instance ??
      this.#rootFor(options.space).instanceId;
    const subId = 0xffff_ffff - this.#transcript.request;
    const first = await this.subscribe(subId, undefined, {
      ...options,
      instance,
      view,
      once: true,
    });
    if (first.kind === "refusal") throw refusedView(first);
    if (first.kind !== "first") throw new Error("Missing read baseline");
    const rows = decodeRows(
      first,
      subId,
      description ?? await this.describe(instance, options),
    );
    if (rows.instance !== instance || rows.view !== view) {
      throw new Error("Unexpected row target");
    }
    return rows;
  }

  #reservedAddress() {
    const did = didFromDigest(Uint8Array.fromHex(this.#space));
    return `cf://${this.#connection.authority}/${did}/~space`;
  }

  /** Resolves the permanent space instance independently of the app root. */
  async spaceInstance() {
    if (this.#reserved) return this.#reserved.instance;
    const target = await this.resolve(this.#reservedAddress());
    if (target.kind === "unavailable") {
      throw new DirectoryBusy(target.retryAfterMs);
    }
    if (
      target.kind !== "found" || target.space !== this.#space ||
      target.target.kind !== "instance"
    ) throw new RowUnavailable("Space unavailable");
    return target.entity;
  }

  /** Returns all retained main positions, oldest first. */
  history(): Promise<HistoryTick[]> {
    return this.#listing(10, (fields) => ({
      position: integer(fields.get(1)?.value),
      timeMs: integer(fields.get(2)?.value),
    }));
  }

  /** Lists the owner's retained branches, including their replay lengths. */
  branches(): Promise<SpaceBranch[]> {
    return this.#listing(11, (fields) => {
      const principal = fields.get(3)?.value;
      if (principal?.kind !== "bytes") {
        throw new TypeError("Missing branch principal");
      }
      return {
        id: unsigned(fields.get(1)?.value),
        basePosition: integer(fields.get(2)?.value),
        principal: didFromDigest(principal.value),
        events: integer(fields.get(4)?.value),
      };
    });
  }

  /** Forks a private preview at a retained main position. */
  async branch(position: bigint) {
    return unsigned(
      await this.#admin(spaceVerbs.branch, spacePosition(position)),
    );
  }

  /** Removes one private branch without replay. */
  async discard(id: bigint) {
    await this.#admin(spaceVerbs.discard, spacePosition(id));
  }

  /** Replays the branch in order and preserves each disclosure decision. */
  async merge(id: bigint): Promise<MergeOutcome[]> {
    const value = await this.#admin(spaceVerbs.merge, spacePosition(id));
    if (value.kind !== "array") throw new TypeError("Invalid merge result");
    return value.items.map((item) => {
      if (item?.kind !== "record") throw new TypeError("Invalid merge record");
      const ingress = unsigned(item.fields.get(1));
      const status = item.fields.get(2);
      const reason = item.fields.get(3);
      if (
        status?.kind !== "text" ||
        (status.value !== "committed" && status.value !== "refused" &&
          status.value !== "undisclosed") ||
        (reason && reason.kind !== "enum")
      ) throw new TypeError("Invalid merge verdict");
      return {
        ingress,
        status: status.value,
        ...(reason && { reason: reason.value }),
      };
    });
  }

  /** Signs a fresh shell review only after confirmation of the target. */
  async recover(position: bigint, confirm: ConfirmRecovery) {
    if (!this.#reserved) await this.spaceInstance();
    const { instance, planHash } = this.#reserved!;
    const result = await this.reviewSpace(
      { instance, planHash, handler: spaceVerbs.recover },
      spacePosition(position),
      (space) => Promise.resolve(confirm(space, position)),
    );
    if (!result) return false;
    if (result.kind !== "committed") {
      if ("reason" in result) throw new ActionRefused(result.reason);
      throw new Error("Space recovery " + result.kind);
    }
    return true;
  }

  /** Reads the invitation on ~space even when the issuer omitted its instance ID. */
  previewInvitation(instance: string | undefined, parameters: Bytes) {
    return this.#view({
      kind: "subscribe",
      space: this.#space,
      instance,
      view: 5,
      once: true,
      parameters,
      subId: 0xffff_ffff - this.#transcript.request,
      requestId: this.#nextRequest(),
      window: { cursor: new Uint8Array(), count: 1 },
      heldPlanHashes: [],
      includeChanges: false,
      ...(this.#connection.engine && { rows: true }),
    });
  }

  #subscription(
    subId: number,
    positions: Positions | undefined,
    options: SubscriptionOptions,
  ): SubscribeMessage {
    const space = options.space ?? this.#space;
    return {
      kind: "subscribe",
      subId,
      requestId: this.#nextRequest(),
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 50 },
      heldPlanHashes: positions && this.#root && space === this.#space
        ? [this.#root.planHash]
        : [],
      includeChanges: false,
      positions,
      ...options,
      ...(this.#connection.engine && { rows: true }),
      space,
      instance: options.instance ?? this.#rootFor(space).instanceId,
      view: options.view ?? this.#rootFor(space).rootViewId,
    };
  }

  /** Subscribes from a baseline or resumes using retained positions. */
  async subscribe(
    subId: number,
    positions?: Positions,
    options: SubscriptionOptions = {},
  ) {
    const request = this.#subscription(subId, positions, options);
    const reply = await this.#view(request);
    const next = reply.kind === "first"
      ? reply.positions
      : reply.kind === "frame"
      ? reply.deltas.find((d) => d.subId === subId)?.positions
      : undefined;
    const reason = next && discontinuity(positions, next);
    if (reason) {
      if (reason === "regression") {
        console.error("Server position regressed within one generation");
      }
      return this.#view({
        ...request,
        requestId: this.#nextRequest(),
        positions: undefined,
        heldPlanHashes: [],
      });
    }
    return reply;
  }

  /**
   * Follows one export until the caller exits the loop. Like read(), the
   * subscription takes its ID from the descending end of the session's
   * request range, leaving low IDs for caller-managed subscriptions.
   */
  async *follow(
    instance: string,
    view: number,
    options: { signal?: AbortSignal; wholeList?: boolean } = {},
  ) {
    const { signal } = options;
    if (signal?.aborted) return;
    const subId = 0xffff_ffff - this.#transcript.request;
    const count = options.wholeList && this.#welcome?.limits.window;
    // Wake the reader on an idle connection too. Readers of other exports
    // recheck their own position before taking the next delivery.
    const wake = () => {
      this.#transcript.changed.resolve();
      this.#transcript.changed = Promise.withResolvers<void>();
    };
    signal?.addEventListener("abort", wake);
    let opened = false;
    try {
      const request = this.#subscription(subId, undefined, {
        instance,
        view,
        ...(count && { window: { count, cursor: new Uint8Array() } }),
      });
      const first = await this.#view(request, signal);
      if (signal?.aborted) return;
      if (first.kind === "refusal") throw refusedView(first);
      if (first.kind !== "first") throw new RowUnavailable("View unavailable");
      opened = true;
      yield { subId, message: first };
      // Renderer-only deliveries do not occupy directory history.
      let index = this.#transcript.messages.lastIndexOf(first) + 1;
      while (!signal?.aborted) {
        const message = await this.#delivery(index++, signal);
        if (signal?.aborted) return;
        if (message.kind === "first" && message.subId === subId) {
          yield { subId, message };
        } else if (
          message.kind === "refusal" && message.subId === subId &&
          message.requestId === first.requestId
        ) {
          // A space that moves ends the subscriptions it had answered. The
          // refusal of a later window request leaves the view open.
          throw refusedView(message);
        } else if (message.kind === "frame") {
          if (message.refusals?.some((r) => r.subId === subId)) {
            throw new RowUnavailable("View unavailable");
          }
          if (message.deltas.some((d) => d.subId === subId)) {
            yield { subId, message };
          }
        }
      }
    } catch (error) {
      if (!signal?.aborted) throw error;
    } finally {
      signal?.removeEventListener("abort", wake);
      if ((opened || signal?.aborted) && !this.#transcript.failure) {
        this.unsubscribe(subId);
      }
    }
  }

  /** Moves a window and waits for the corresponding delivery. */
  window(subId: number, window: ViewWindow) {
    return this.#view({
      kind: "window",
      subId,
      requestId: this.#nextRequest(),
      window,
    });
  }

  /** Releases a subscription without waiting for an acknowledgment. */
  unsubscribe(subId: number) {
    this.#post({ kind: "unsubscribe", subId });
  }

  /** Builds a retryable invocation with a fixed creation time and event ID. */
  event(
    handler: number,
    args: Bytes,
    clientEventId = crypto.getRandomValues(new Uint8Array(32)).toHex(),
    options: CallOptions = {},
  ): EventMessage {
    return {
      ...(this.session && { session: this.session }),
      kind: "event",
      clientEventId,
      space: this.#space,
      instance: options.instance ?? this.root.instanceId,
      planHash: options.planHash ??
        (options.instance
          ? (options.instance === this.#reserved?.instance
            ? this.#reserved.planHash
            : undefined)
          : this.root.planHash),
      ...(options.branch !== undefined && { branch: options.branch }),
      ...(options.evidence && { evidence: options.evidence }),
      handler,
      createdAtMs: Date.now(),
      arguments: args,
      sessionValues: new Uint8Array(),
      dependencies: [],
    };
  }

  /** Sends a room operation or requests a fresh text baseline. */
  editor(request: EditorRequest) {
    this.#post(request);
  }

  /** Builds a retryable versioned edit with ordinary event identity. */
  textEvent(edit: TextEdit, options: CallOptions = {}) {
    return this.event(textHandler, encodeTextEdit(edit), undefined, options);
  }

  /** Invokes a fresh gesture using the executable that supplied its binding. */
  call(handler: number, args: Bytes, options: CallOptions = {}) {
    return this.invoke(this.event(handler, args, undefined, options));
  }

  /** Whether an event or a save waits here for the space's key or a plan. */
  get holdsWrites(): boolean {
    return this.#preparing > 0;
  }

  /** Returns the full receipt or admission response for this event. */
  invoke(event: EventMessage) {
    return this.#exchange(
      event,
      (message) =>
        message.kind === "frame"
          ? message.outcomes.find((item) =>
            item.clientEventId === event.clientEventId
          )
          : undefined,
    );
  }

  /** SPACE-25. The trusted shell confirms the exact terms before signing. */
  async reviewSpace(
    target: { instance: string; planHash: string; handler: 1 | 2 | 4 | 5 | 6 },
    args: Bytes,
    confirm: (space: string, handler: number, terms: Bytes) => Promise<boolean>,
    clientEventId?: string,
  ) {
    const { instance, planHash, handler } = target;
    const terms = args.slice();
    if (
      !this.#connection.interaction(this.session) ||
      // IDENT-9 permits the confirmed device to sign as its principal.
      // The server separately denies reviewed actions under acts-for grants.
      this.#key.did !== this.principal &&
        this.#transcript.devicePrincipal !== this.principal
    ) {
      throw new Error("Missing signed space session");
    }
    if (!await confirm(this.#space, handler, terms.slice())) return;
    const event = this.event(handler, terms, clientEventId, {
      instance,
      planHash,
    });
    return this.#exchange(
      event,
      (message) =>
        message.kind === "frame"
          ? message.outcomes.find((item) =>
            item.clientEventId === event.clientEventId
          )
          : undefined,
      true,
    );
  }

  /** Signs the terms confirmed by the trusted shell against this space. */
  async invokeReviewed(action: {
    space: string;
    handler: 1 | 2 | 4 | 5 | 6;
    arguments: Bytes;
    createdAtMs: number;
    dispose(): void;
  }, clientEventId?: string) {
    let args: Bytes | undefined;
    try {
      const { space, handler, createdAtMs } = action;
      if (space !== this.#space) throw new Error("Wrong reviewed space");
      args = action.arguments;
      action.dispose();
      const instance = await this.spaceInstance();
      const event = {
        ...this.event(handler, args, clientEventId, { instance }),
        createdAtMs,
      };
      return await this.#exchange(
        event,
        (m) =>
          m.kind === "frame"
            ? m.outcomes.find((o) => o.clientEventId === event.clientEventId)
            : undefined,
        true,
      );
    } finally {
      args?.fill(0);
      action.dispose();
    }
  }

  /**
   * Looks up a main invocation on any session of its principal, and waits
   * while its space cannot answer.
   */
  async queryOutcome(event: Uncertain) {
    while (true) {
      const answer = await this.askOutcome(event);
      if (answer.kind !== "busy") return answer;
      await this.#pause(answer.retryAfterMs);
    }
  }

  /** Waits for `ms`, and throws as soon as the session ends. */
  async #pause(ms: number) {
    let over = false;
    const elapsed = Promise.withResolvers<void>();
    // A longer delay would end at once. The next answer states the rest.
    const timer = setTimeout(() => {
      over = true;
      elapsed.resolve();
    }, Math.min(ms, 2 ** 31 - 1));
    try {
      while (!over) {
        if (this.#transcript.failure) throw this.#transcript.failure;
        await Promise.race([
          elapsed.promise,
          this.#transcript.changed.promise,
        ]);
      }
    } finally {
      clearTimeout(timer);
    }
  }

  /**
   * Looks up a main invocation once. The answer is `busy`, with the time to ask
   * again, while its space cannot answer.
   */
  async askOutcome(event: Uncertain) {
    // The lookup envelope has no branch scope. The same ID can exist on main.
    if (event.branch !== undefined) {
      throw new Error(
        "Retry the original branch event to retrieve its receipt",
      );
    }
    const requestId = this.#nextRequest();
    const query = event.kind === "save"
      ? saveOutcomeQuery(requestId, event.space, event.clientEventId)
      : await outcomeQuery(requestId, event);
    return this.#exchange(
      query,
      (message) => {
        if (message.kind === "refusal" && message.requestId === requestId) {
          if (message.reason === "busy") {
            return {
              kind: "busy",
              retryAfterMs: message.retryAfterMs,
            } as const;
          }
          if (message.code === "not-found") {
            return {
              kind: "rejected",
              reason: { class: "not-found" },
            } as const;
          }
          if (message.code === "unknown") return { kind: "unknown" } as const;
        }
        if (message.kind !== "settled" || message.requestId !== requestId) {
          return;
        }
        if (
          message.state.kind === "found" &&
          message.state.outcome.clientEventId !== query.clientEventId
        ) {
          throw new Error("Mismatched outcome identifier");
        }
        if (message.state.kind !== "found") return message.state;
        return {
          kind: "found",
          outcome: {
            ...message.state.outcome,
            clientEventId: event.clientEventId,
          },
        } as const;
      },
    );
  }

  /** Compiles and installs a source bundle. */
  save(
    bundle: SourceBundle,
    lockMode: LockMode,
    expectedPlanHash?: string,
    options: Pick<
      SavePattern,
      "branch" | "condition" | "check" | "clientEventId"
    > = {},
  ) {
    const requestId = this.#nextRequest();
    return this.#exchange(
      {
        kind: "save",
        clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
        requestId,
        space: this.#space,
        bundle,
        lockMode,
        expectedPlanHash,
        ...options,
      },
      (message) =>
        message.kind === "saved" && message.requestId === requestId
          ? message
          : undefined,
    );
  }

  /** Requests source for a delivered plan. */
  source(planHash = this.root.planHash) {
    const requestId = this.#nextRequest();
    return this.#exchange(
      {
        kind: "source",
        requestId,
        space: this.#space,
        planHash,
      },
      (message) =>
        message.kind === "bundle" && message.requestId === requestId
          ? message
          : undefined,
    );
  }

  /** Waits for the next delivery, including unsolicited frames and streams. */
  async receive(index = this.#transcript.messages.length): Promise<Delivery> {
    if (!Number.isSafeInteger(index) || index < 0) {
      throw new RangeError("Invalid transcript index");
    }
    return await this.#delivery(index);
  }

  /** A follow wakes the transcript on cancellation, even before its baseline. */
  async #delivery(index: number, signal?: AbortSignal): Promise<Delivery> {
    while (index >= this.#transcript.messages.length) {
      signal?.throwIfAborted();
      if (this.#transcript.failure) throw this.#transcript.failure;
      await this.#transcript.changed.promise;
    }
    return this.#transcript.messages[index];
  }

  /** Closes the shared socket and all its sessions. */
  close() {
    // The queue holds only the call that closes the socket. A shared
    // connection waits for the queue, and must not wait for its own end.
    const connection = this.#connection;
    const queue = this.#signing;
    if (!queue) return connection.close();
    queue.run(() => void connection.close());
    return connection.closed;
  }

  /** Reads complete windows in server order, advancing by the last row ID. */
  async #listing<T>(
    view: number,
    project: (fields: ReadonlyMap<number, Column | undefined>) => T,
  ) {
    const instance = await this.spaceInstance();
    const description = await this.describe(instance);
    const result: T[] = [];
    const pages = pagedRows((cursor) =>
      this.read(
        view,
        { instance, window: { count: 1024, cursor } },
        description,
      )
    );
    for await (const { fields } of pages) result.push(project(fields));
    return result;
  }

  /**
   * Reads every item of an exported list in its order. The result is the same
   * whether the pattern delivers the list as one array or as a row per item.
   */
  async list(
    view: ReadableExport,
    options: { instance?: string } = {},
    description?: Described,
  ) {
    if (view.kind === "query") throw new TypeError("Expected an exported list");
    // One read sees one position. Pages could repeat or miss an item.
    const count = this.#welcome?.limits.window;
    const rows = await this.read(view.id, {
      instance: options.instance ?? view.origin?.instance,
      ...(count && { window: { count, cursor: new Uint8Array() } }),
    }, description);
    if (rows.hasMore) throw new Error("The list is longer than one window");
    return listItems(view.name, view.rows, rows.edits);
  }

  /** Requires an acknowledged space operation before changing local state. */
  async #admin(handler: number, args: Bytes, evidence?: Bytes) {
    // During pagehide a preview's discard has to be under way before the
    // shared transport is told to close, which then waits for its signature.
    // History has already resolved the reserved instance.
    const instance = this.#reserved?.instance ?? await this.spaceInstance();
    const outcome = await this.call(handler, args, {
      instance,
      planHash: this.#reserved!.planHash,
      evidence,
    });
    if (outcome.kind !== "committed") {
      if ("reason" in outcome) throw new ActionRefused(outcome.reason);
      throw new Error("Space action " + outcome.kind);
    }
    if (outcome.result.kind !== "value") {
      throw new Error("Space result withheld");
    }
    return outcome.result.value;
  }

  /** Installs the full SPACE-1 key after checking the directory address. */
  bindSpaceKey(key: Bytes) {
    this.#spaceKey = checkedSpaceKey(this.#space, key);
    this.#connection.engine?.learn(this.#space, this.#spaceKey);
  }

  /** A redeeming principal knows the reserved instance before membership. */
  async #coordinates(instance?: string) {
    const requestId = this.#nextRequest();
    const invitation = instance &&
      this.#connection.invitation(this.#space, instance);
    if (invitation) {
      const { spaceKey, reservedPlan } = await invitation;
      this.bindSpaceKey(spaceKey);
      this.#reservedPlan = reservedPlan;
      return;
    }
    const address = instance
      ? this.#reservedAddress().replace(/~space$/, "cfrow1:" + instance)
      : this.#reservedAddress();
    const reply = await this.#exchange(
      { kind: "resolve", requestId, address, coordinates: true },
      (m) => m.kind === "resolved" && m.requestId === requestId ? m : undefined,
    );
    const { result } = reply;
    if (!reply.spaceKey) {
      throw result.kind === "unavailable"
        ? new DirectoryBusy(result.retryAfterMs)
        : new RowUnavailable("Space signing coordinates unavailable");
    }
    this.bindSpaceKey(reply.spaceKey);
    this.#reservedPlan = reply.reservedPlan;
    if (
      !instance && result.kind === "found" && result.space === this.#space &&
      result.target.kind === "instance"
    ) {
      this.#reserved = {
        instance: result.entity,
        planHash: result.target.plan,
      };
    }
  }

  #nextRequest() {
    this.#transcript.request++;
    return this.#connection.engine?.nextRequest() ?? this.#transcript.request;
  }

  /** The order of signed messages, which every view of an engine shares. */
  get #signing() {
    const { engine } = this.#connection;
    return engine ? engine.signing : this.#transcript.signing;
  }

  /**
   * Sends a request in the session's order.
   *
   * @returns A promise only where the request waits for a signature.
   */
  #send(request: Request, reviewedSpace = false): void | Promise<void> {
    if (this.#transcript.failure) throw this.#transcript.failure;
    const binding = this.#connection.interaction(this.session);
    const queue = this.#signing;
    const send = (bytes: Bytes) => this.#connection.send(bytes, this.#welcome);
    if (request.kind === "event" || request.kind === "save" && !request.check) {
      const spaceKey = this.#spaceKey;
      if (!binding || !queue || !spaceKey || request.space !== this.#space) {
        throw new Error("Missing signing session or space key");
      }
      if (request.kind === "save") {
        return queue.next(
          (sequence) =>
            signSave(request, spaceKey, binding, this.#key, sequence),
          send,
        );
      }
      const requestId = this.#nextRequest();
      const states = this.#welcome?.offers?.includes(eventProvenance);
      return queue.next(
        (sequence) =>
          signInvocation(
            states ? request : { ...request, statement: undefined },
            spaceKey,
            binding,
            this.#key,
            sequence,
            requestId,
            reviewedSpace,
            !!this.#connection.engine,
          ),
        send,
      );
    }
    if (reviewedSpace) throw new Error("Missing signed space session");
    const bytes = encodeRequest({ ...request, session: this.session });
    return queue ? queue.run(() => send(bytes)) : send(bytes);
  }

  /**
   * Sends a request that nothing waits for. Where the session ends before the
   * request goes out, the transcript reports the end.
   */
  #post(request: Request) {
    const sent = this.#send(request);
    if (sent) sent.catch(() => {});
  }

  /** Matches window and resume deltas by both subscription and request. */
  #view(
    request: Extract<KnownClientMessage, { kind: "subscribe" | "window" }>,
    signal?: AbortSignal,
  ) {
    const matches = (item: { subId: number; requestId?: number }) =>
      item.subId === request.subId && item.requestId === request.requestId;
    return this.#request(
      request,
      (message) => {
        const end = message.kind === "frame" && message.refusals?.find(matches);
        if (end) {
          return {
            kind: "refusal" as const,
            reason: "refused" as const,
            seq: message.seq,
            ...end,
          };
        }
        if (message.kind === "frame" && message.deltas.some(matches)) {
          return message;
        }
        if (
          (message.kind === "first" || message.kind === "refusal") &&
          matches(message)
        ) return message;
      },
      { signal },
    );
  }

  /** A receipt names only the event ID, even on a session spanning spaces. */
  async #exchange<T>(
    request: Request,
    select: (message: Delivery) => T | undefined,
    reviewedSpace = false,
  ): Promise<T> {
    const id =
      request.kind === "event" || request.kind === "save" && !request.check
        ? request.clientEventId
        : undefined;
    if (id === undefined) {
      return this.#request(request, select, { reviewedSpace });
    }
    const pending = this.#transcript.pendingEvents;
    if (pending.has(id)) throw new Error("Event ID already in flight");
    pending.add(id);
    try {
      return await this.#request(request, select, { reviewedSpace });
    } finally {
      pending.delete(id);
    }
  }

  /** Opening replies can arrive before enrollment hands the socket to the shell. */
  async #request<T>(
    request: Request,
    select: (message: Delivery) => T | undefined,
    { reviewedSpace, opening, signal }: {
      reviewedSpace?: boolean;
      opening?: boolean;
      signal?: AbortSignal;
    },
  ): Promise<T> {
    if (request.kind === "event" || request.kind === "save" && !request.check) {
      this.#preparing++;
      try {
        const redeem = request.kind === "event" &&
          request.handler === spaceVerbs.redeem && !request.planHash;
        if (!this.#spaceKey || redeem && !this.#reservedPlan) {
          this.#lookup ??= this.#coordinates(
            redeem && request.kind === "event" ? request.instance : undefined,
          ).finally(() => this.#lookup = undefined);
          await this.#lookup;
        }
        if (request.kind === "event" && !request.planHash) {
          const planHash = redeem
            ? this.#reservedPlan
            : request.instance === this.#reserved?.instance
            ? this.#reserved.planHash
            : (await this.describe(request.instance, request)).planHash;
          request = { ...request, planHash };
        }
      } finally {
        this.#preparing--;
      }
    }
    let index = opening ? 0 : this.#transcript.messages.length;
    if (!opening) {
      const sent = this.#send(request, reviewedSpace);
      if (sent) await sent;
    }
    while (true) {
      const message = await this.#delivery(index++, signal);
      if (
        (request.kind === "describe" || request.kind === "resolve" ||
          request.kind === "source") &&
        message.kind === "refusal" && message.requestId === request.requestId &&
        message.subId === 0
      ) {
        if (opening) this.#connection.engine?.abandonFirst();
        if (message.reason === "busy") {
          throw new DirectoryBusy(message.retryAfterMs);
        }
        throw unavailable("Request refused", message);
      }
      if (
        message.kind === "interaction-failure" &&
        (request.kind === "event" || request.kind === "save") &&
        message.clientEventId.toHex() === request.clientEventId
      ) {
        throw new RowUnavailable(message.reason);
      }
      const match = select(message);
      if (match !== undefined) return match;
    }
  }

  //
  // Static members
  //

  /** Takes ownership of a freshly authenticated directory socket. */
  static directory(
    socket: WebSocket,
    space: string,
    key: SessionKey,
    engine?: EngineSession,
    devicePrincipal?: string,
    authority?: string,
  ) {
    if (!digest.test(space)) throw new TypeError("Invalid space ID");
    // Pooled channels expose their physical slot only on Welcome. All
    // deliveries inside the channel use the logical session zero.
    const verified = socketWelcome(socket);
    if (devicePrincipal && verified?.principal !== devicePrincipal) {
      throw new Error("Unexpected device principal");
    }
    const driver = new RowDriver(
      new Connection(socket, undefined, engine, authority),
      space,
      key,
      verified && { ...verified, session: 0 },
    );
    driver.#transcript.devicePrincipal = devicePrincipal;
    return driver;
  }

  /** Authenticates a fresh socket against a pinned deployment. */
  static async authenticate(
    socket: WebSocket,
    space: string,
    key: SigningKey,
    server: string,
    options: Pick<SessionOptions, "releaseSession" | "authority"> = {},
  ) {
    if (!digest.test(space)) throw new TypeError("Invalid space ID");
    const connection = new Connection(
      socket,
      server,
      undefined,
      options.authority,
    );
    const welcome = await connection.open(key, options);
    return new RowDriver(connection, space, key, welcome);
  }

  /** Opens a signed directory session with explicit instance coordinates. */
  static async connectDirectory(
    url: string,
    key: SigningKey,
    server: string,
    space: string,
  ) {
    const socket = await sessionSocket(url, server);
    try {
      return await RowDriver.authenticate(socket, space, key, server, {
        authority: new URL(url).host,
      });
    } catch (error) {
      socket.close();
      throw error;
    }
  }

  /** Opens a space URL and signs the challenge for the pinned server DID. */
  static async connect(
    url: string,
    key: SigningKey,
    server: string,
    planHash?: string,
  ) {
    const base = url.replace(/\/$/, "");
    const socket = await sessionSocket(base, server);
    try {
      const connection = new Connection(
        socket,
        server,
        undefined,
        new URL(base).host,
      );
      const welcome = await connection.open(key);
      const { spaceId, spaceKey, root } = await bootstrap(
        base,
        welcome.token.toHex(),
        planHash,
      );
      if (socket.readyState !== WebSocket.OPEN) {
        throw new Error("Row session closed during bootstrap");
      }
      const driver = new RowDriver(connection, spaceId, key, welcome, root);
      if (spaceKey !== undefined) {
        driver.bindSpaceKey(Uint8Array.fromHex(spaceKey));
      }
      return driver;
    } catch (error) {
      socket.close();
      throw error;
    }
  }
}
