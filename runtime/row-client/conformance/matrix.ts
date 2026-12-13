/** Exercises the public row contracts against the native add fixture. */

import { assert, assertEquals } from "@std/assert";

import { formatAddress, parseAddressLenient } from "../src/address/mod.ts";
import { instantiate, receive } from "../integration/directory.ts";
import { RowDriver } from "../src/driver/mod.ts";
import {
  authenticateSocket,
  discontinuity,
  sessionSocket,
} from "../src/host/transport.ts";
import { didFromDigest, parseDid, SigningKey } from "../src/identity/mod.ts";
import {
  type Bytes,
  decodeControl,
  decodeDescription,
  decodeResolution,
  decodeRows,
  decodeServerMessage,
  decodeSpaceMessage,
  type Described,
  encodeControl,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  encodeSpaceMessage,
  type EventMessage,
  type EventOutcome,
  type FirstMessage,
  FrameWriter,
  genesisSigningBytes,
  invitationKey,
  inviteArguments,
  type Positions,
  type RowDelivery,
  spaceReviewEvidence,
  spaceReviewSigningBytes,
  spaceVerbs,
} from "../src/protocol/mod.ts";

/** A test deployment with two writers and a separate owner-only target. */
export interface Deployment {
  /** Current HTTP origin, refreshed after each restart. */
  readonly origin: string;

  /** Pinned deployment DID. */
  readonly identity: string;

  /** Shared space digest. */
  readonly space: string;

  /** Test writer. */
  readonly key: SigningKey;

  /** Independent writer without access to the first writer's home. */
  readonly other: SigningKey;

  /** Reopens the same store, optionally raising its generation. */
  restart(raiseGeneration: boolean): Promise<void>;

  /** Starts a signed creation directory with the same test principals. */
  withDirectory(check: (origin: string) => Promise<void>): Promise<void>;

  /** Runs the delegated socket adapter with an operator revocation handle. */
  delegation(): Promise<void>;

  /** Runs a check against a real instance readable only by the first writer. */
  withPrivateTarget(
    check: (origin: string, space: string, instance: string) => Promise<void>,
  ): Promise<void>;
}

/** The public driver operations used for delivery, replay and recovery. */
export type Driver = Pick<
  RowDriver,
  | "root"
  | "subscribe"
  | "unsubscribe"
  | "event"
  | "invoke"
  | "queryOutcome"
  | "receive"
  | "messages"
  | "close"
>;

/** Opens an independent signed connection for one writer. */
export type Connect = (
  origin: string,
  key: SigningKey,
  identity: string,
) => Promise<Driver>;

/** A surface exposes its observations through its own public API. */
export interface Surface {
  /** Stable report name. */
  name: string;

  /** Field IDs requested by this surface for its one-row window. */
  projection: readonly number[];

  /** Only one-shot requests ask the server for a lookahead row. */
  mode: "once" | "live";

  /** Opens the fixture for the first writer and binds the selected interface. */
  open(d: Deployment, instance: string, description: Described): Promise<{
    /** Reads one durable window and returns its field IDs and position. */
    read(): Promise<
      { positions: Positions; fields: number[][]; hasMore: boolean }
    >;

    /** Returns the wire event ID and the surface's reference or handle. */
    add(
      id: string,
      createdAtMs: number,
      value: number,
    ): Promise<{ eventId: string; reference: string }>;

    /** Releases the authenticated connection. */
    close(): Promise<void>;
  }>;
}

/** One contract verdict. Pending rows carry no claim of success. */
export interface Verdict {
  /** Contract or surface name. */
  row: string;

  /** Observed result. */
  status: "pass" | "fail" | "pending";

  /** Diagnostic for failures or missing wire support. */
  detail?: string;

  /** Number of shared cases verified offline. */
  count?: number;
}

/** Records failures independently so later contracts still run. */
export async function check(
  row: string,
  run: () => Promise<void> | number,
): Promise<Verdict> {
  try {
    const count = await run();
    return {
      row,
      status: "pass",
      ...(typeof count === "number" ? { count } : {}),
    };
  } catch (error) {
    return {
      row,
      status: "fail",
      detail: error instanceof Error
        ? error.message || error.stack
        : String(error),
    };
  }
}

/** Formats an absolute identifier using the deployment's current authority. */
export function target(origin: string, space: string, instance: string) {
  const { hostname, port } = new URL(origin);
  return formatAddress({
    authority: { host: hostname, port: port ? Number(port) : null },
    space: didFromDigest(Uint8Array.fromHex(space)),
    entity: { kind: "row", id: Uint8Array.fromHex(instance) },
    tokens: [],
  });
}

export { receive };

/** Pins discovery and owns the socket through the final close notification. */
async function wire<T>(
  d: Deployment,
  run: (socket: WebSocket) => Promise<T>,
  authenticate = true,
  key = d.key,
  origin = d.origin,
) {
  const socket = await sessionSocket(origin, d.identity);
  const closed = Promise.withResolvers<void>();
  socket.binaryType = "arraybuffer";
  socket.addEventListener("close", () => closed.resolve(), { once: true });
  try {
    if (authenticate) {
      const welcome = await authenticateSocket(socket, {
        key,
        identity: d.identity,
      });
      assertEquals(welcome.principal, key.did);
      assert(welcome.retryWindowMs > 0n && welcome.limits.window > 0);
    }
    return await run(socket);
  } finally {
    socket.close();
    await closed.promise;
  }
}

/** Requires an explicit authentication refusal for each invalid open. */
async function handshake(d: Deployment) {
  for (const wrongOrigin of [false, true]) {
    await wire(d, async (socket) => {
      const challenge = decodeControl(await receive(socket));
      assert(
        challenge.kind === "challenge" && challenge.identity === d.identity,
      );
      const text = new TextEncoder();
      const host = wrongOrigin ? "other.invalid" : new URL(socket.url).host;
      const signature = d.key.sign(Uint8Array.of(
        ...text.encode("cf-row/open\0"),
        ...challenge.nonce,
        ...text.encode(d.identity + host),
      ));
      if (!wrongOrigin) signature[signature.length - 1] ^= 1;
      socket.send(encodeControl({
        kind: "open",
        clientKind: "row",
        clientNonce: crypto.getRandomValues(new Uint8Array(16)),
        signingKey: d.key.did,
        signature,
        understands: ["base"],
        requires: ["base"],
        chain: [],
      }));
      const reply = decodeControl(await receive(socket));
      assert(reply.kind === "refused" && reply.reason === "authentication");
    }, false);
  }
}

/** Compares the same private designation across authenticated principals. */
async function resolution(d: Deployment, instance: string) {
  const resolve = (origin: string, key: SigningKey, canonical: string) =>
    wire(
      d,
      async (socket) => {
        const input = canonical.replace("cf:", "CF:") + "/";
        const address = formatAddress(parseAddressLenient(input));
        assertEquals(address, canonical);
        socket.send(
          encodeResolution({ kind: "resolve", requestId: 1, address }),
        );
        const reply = decodeResolution(await receive(socket));
        assert(
          reply.kind === "resolved" && reply.seq === 1n &&
            reply.requestId === 1,
        );
        return reply.result;
      },
      true,
      key,
      origin,
    );
  const canonical = target(d.origin, d.space, instance);
  const result = await resolve(d.origin, d.key, canonical);
  assert(result.kind === "found" && result.target.kind === "instance");
  assertEquals([result.canonical, result.entity, result.space], [
    canonical,
    instance,
    d.space,
  ]);
  const missing = await resolve(
    d.origin,
    d.key,
    target(d.origin, d.space, "ff".repeat(32)),
  );
  assertEquals(missing, { kind: "notFound" });
  await d.withPrivateTarget(async (origin, space, id) => {
    const address = target(origin, space, id);
    const owner = await resolve(origin, d.key, address);
    assert(owner.kind === "found" && owner.canonical === address);
    assertEquals(await resolve(origin, d.other, address), missing);
  });
}

/** Uses only the identifier dictionary and structural interface to read rows. */
function baseline(first: FirstMessage, description: Described) {
  assertEquals(first.plans, new Uint8Array(4));
  assert(first.positions.generation !== undefined);
  return decodeRows(first, first.subId, description);
}

/** Issues a bounded read with an explicit projection and no held plan. */
async function subscribe(
  socket: WebSocket,
  space: string,
  root: Driver["root"],
  once: boolean,
) {
  socket.send(encodeMessage({
    kind: "subscribe",
    requestId: 1,
    subId: 1,
    space,
    instance: root.instanceId,
    view: root.rootViewId,
    parameters: new Uint8Array(),
    window: { count: 1, cursor: new Uint8Array() },
    includeChanges: false,
    heldPlanHashes: [],
    once,
    projection: once ? [0] : [],
  }));
  const first = decodeServerMessage(await receive(socket));
  assert(
    first.kind === "first" && first.seq === 1n && first.requestId === 1 &&
      first.subId === 1,
  );
  return first;
}

/** Establishes demand before asking for the interface of the released ID. */
function describe(d: Deployment, root: Driver["root"]) {
  return wire(d, async (socket) => {
    const first = await subscribe(socket, d.space, root, false);
    socket.send(
      encodeDescription({
        kind: "describe",
        requestId: 2,
        space: d.space,
        instance: root.instanceId,
      }),
    );
    const reply = decodeDescription(await receive(socket));
    assert(
      reply.kind === "described" && reply.seq === 2n && reply.requestId === 2,
    );
    assertEquals(reply.planHash, root.planHash);
    const verb = reply.exports.find((e) => e.name === "add");
    assert(
      verb?.kind === "verb" && verb.callable === "meets" &&
        verb.event.kind === "record" && verb.result.kind === "reference",
    );
    assertEquals(verb.id, 0);
    const view = reply.exports.find((e) =>
      e.kind !== "verb" && e.id === root.rootViewId
    );
    assert(
      view && view.kind !== "verb" && view.rows.kind === "record",
      "Missing structural view",
    );
    assertEquals(view.rows.fields.map((f) => f.id), [0, 1]);
    assertEquals(baseline(first, reply).instance, root.instanceId);
    return reply;
  });
}

/** Encodes the fixture's integer argument at field zero. */
export function addArguments(value: number) {
  const w = new FrameWriter("payload");
  w.u32(1);
  w.u32(0);
  w.u8(2);
  w.u64(BigInt(value));
  return w.finish();
}

/** Checks that the returned reference is the allocation from this exact event. */
export function committed(event: EventMessage, result: EventOutcome) {
  assertEquals(result.clientEventId, event.clientEventId);
  assert(result.kind === "committed", result.kind);
  assertEquals(result.minted.length, 1);
  assertEquals(result.result, {
    kind: "value",
    value: { kind: "ref", value: result.minted[0].id },
  });
  return result;
}

/** Closes the client before a deployment can be restarted. */
async function usingDriver<T>(
  d: Deployment,
  connect: Connect,
  run: (driver: Driver) => Promise<T>,
  key = d.key,
) {
  const driver = await connect(d.origin, key, d.identity);
  try {
    return await run(driver);
  } finally {
    await driver.close();
  }
}

/** Checks a nonempty, truncated projection and probes for leftover demand. */
async function readOnce(
  d: Deployment,
  root: Driver["root"],
  description: Described,
) {
  await wire(d, async (socket) => {
    const first = await subscribe(socket, d.space, root, true);
    const rows = baseline(first, description);
    assertEquals(columns(rows), [[0]]);
    assert(rows.hasMore, "Missing window lookahead");
    assert(
      rows.edits.some((e) =>
        e.kind === "update" && e.fields.get(0)?.value?.kind === "int"
      ),
      "Missing projected value",
    );
    socket.send(
      encodeMessage({
        kind: "window",
        requestId: 2,
        subId: 1,
        window: { count: 2, cursor: new Uint8Array() },
      }),
    );
    const reply = decodeServerMessage(await receive(socket));
    assert(
      reply.kind === "refusal" && reply.requestId === 2 && reply.subId === 1 &&
        reply.reason === "refused",
    );
  });
}

/** Extracts the delivered column identifiers of each row. */
export function columns(rows: RowDelivery) {
  return rows.edits.flatMap((e) =>
    e.kind === "update" ? [[...e.fields.keys()]] : []
  );
}

/** Requires an unsolicited row change at the committed position. */
async function change(
  driver: Driver,
  index: number,
  description: Described,
  value: number,
) {
  const frame = await driver.receive(index);
  assert(frame.kind === "frame", "Expected a live delta");
  assertEquals(frame.plans, new Uint8Array(4));
  const delta = frame.deltas.find((item) => item.subId === 1);
  assert(delta && delta.requestId === undefined && delta.delta.length > 0);
  const rows = decodeRows(frame, 1, description);
  assert(rows.edits.some((e) => {
    const field = e.kind === "update" ? e.fields.get(0)?.value : undefined;
    return field?.kind === "int" && field.value === BigInt(value);
  }));
  return delta.positions;
}

/** Replays the same bytes and verifies the durable position independently. */
async function call(driver: Driver, value: number) {
  const first = await driver.subscribe(1);
  assert(first.kind === "first");
  const event = driver.event(0, addArguments(value));
  const result = committed(event, await driver.invoke(event));
  assert(result.positions.space > first.positions.space);
  assertEquals(result.generation, first.positions.generation);
  assertEquals(await driver.invoke(event), result);
  const after = await driver.subscribe(2);
  assert(after.kind === "first");
  assertEquals(after.positions.space, result.positions.space);
}

/** Drops the submitting socket before reading a reply. A separate follower
 * establishes commit without retrying the write or polling for its receipt. */
async function recover(
  d: Deployment,
  connect: Connect,
  description: Described,
) {
  const { event, positions } = await usingDriver(
    d,
    connect,
    async (observer) => {
      const first = await observer.subscribe(1);
      assert(first.kind === "first");
      const event = observer.event(0, addArguments(30));
      const index = observer.messages.length;
      await wire(d, async (socket) => {
        await subscribe(socket, d.space, observer.root, false);
        socket.send(encodeMessage(event));
        socket.close();
      });
      const positions = await change(observer, index, description, 30);
      assert(positions.space > first.positions.space);
      return { event, positions };
    },
  );
  const result = await usingDriver(d, connect, async (driver) => {
    const reply = await driver.queryOutcome(event);
    assert(reply.kind === "found");
    const result = committed(event, reply.outcome);
    assertEquals(result.positions.space, positions.space);
    assertEquals(result.generation, positions.generation);
    assertEquals(await driver.invoke(event), result);
    return result;
  });
  await usingDriver(d, connect, async (driver) => {
    const unseen = await driver.queryOutcome(event);
    assert(unseen.kind === "not-recorded");
    const missing = driver.event(event.handler, event.arguments);
    assertEquals(await driver.queryOutcome(missing), unseen);
  }, d.other);
  return { event, result, positions };
}

/** Compares durable receipts after restart and requires a fresh baseline on restore. */
async function restart(
  d: Deployment,
  connect: Connect,
  held: Awaited<ReturnType<typeof recover>>,
) {
  await d.restart(false);
  await usingDriver(d, connect, async (driver) => {
    assertEquals(await driver.queryOutcome(held.event), {
      kind: "found",
      outcome: held.result,
    });
    assertEquals(await driver.invoke(held.event), held.result);
    const first = await driver.subscribe(1);
    assert(first.kind === "first");
    assertEquals(first.positions, held.positions);
  });
  await d.restart(true);
  return await usingDriver(d, connect, async (driver) => {
    const resume = await driver.subscribe(1, held.positions);
    const incoming = driver.messages[0];
    assert(incoming.kind === "first", "A stale generation needs a baseline");
    assertEquals(
      discontinuity(held.positions, incoming.positions),
      "generation",
    );
    assert(resume.kind === "first", "Expected a replacement baseline");
    assertEquals(resume.positions, incoming.positions);
    driver.unsubscribe(1);
    const reply = await driver.subscribe(1);
    assert(reply.kind === "first");
    assertEquals(discontinuity(held.positions, reply.positions), "generation");
    assert(
      reply.positions.generation !== undefined &&
        reply.positions.generation > held.result.generation,
    );
    assertEquals(reply.positions.space, held.positions.space);
    assertEquals(reply.positions, incoming.positions);
  });
}

/** Applies the same window, write and replay assertions to every adapter. */
async function surface(
  d: Deployment,
  adapter: Surface,
  observer: Driver,
  description: Described,
  value: number,
) {
  const first = await observer.subscribe(1);
  assert(first.kind === "first", "Missing surface observation baseline");
  const session = await adapter.open(d, observer.root.instanceId, description);
  try {
    const before = await session.read();
    assertEquals(before.positions, first.positions);
    assertEquals(before.fields, [adapter.projection]);
    if (adapter.mode === "once") {
      assert(before.hasMore, "Missing window lookahead");
    }
    const id = crypto.getRandomValues(new Uint8Array(32)).toHex();
    const created = Date.now();
    const index = observer.messages.length;
    const action = await session.add(id, created, value);
    assert(action.reference.length > 0, "Missing created reference");
    const event = observer.event(0, addArguments(value), action.eventId);
    const settled = await observer.queryOutcome(event);
    assert(settled.kind === "found", "Missing surface receipt");
    const result = committed(event, settled.outcome);
    const after = await session.read();
    assert(
      after.positions.space > before.positions.space,
      "Write did not advance the view",
    );
    assertEquals(after.positions.space, result.positions.space);
    assertEquals(
      after.positions,
      await change(observer, index, description, value),
    );
    assertEquals(await session.add(id, created, value), action);
    assertEquals(await session.read(), after);
    assertEquals(await observer.queryOutcome(event), settled);
  } finally {
    await session.close();
  }
}

/** Runs a signed owner request in a fresh space with an optional installed root. */
export async function withCreatedSpace(
  d: Deployment,
  origin: string,
  rooted: boolean,
  run: (
    owner: WebSocket,
    space: string,
    instance: string,
    did: string,
    generation: bigint,
  ) => Promise<void>,
) {
  // Compile once to obtain the lineage for the signed genesis. The new
  // space checks the same lock before the owner designates its first root.
  const entry = "main.tsx";
  const modules = new Map([[
    entry,
    new TextEncoder().encode(
      `import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
type State={items:Default<{title:string}[],[]>};
const append=handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List=pattern((s:PatternState<State>)=>({add:append(s),items:s.items.map(i=>i.title)}));`,
    ),
  ]]);
  const save = async (driver: RowDriver, lock?: Bytes) => {
    const { result } = await driver.save(
      { entry, modules, lock },
      lock ? "check" : "init",
      undefined,
      {
        condition: { kind: "first" },
        clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
      },
    );
    assert(
      result.kind === "accepted" && result.outcome.kind === "committed",
      result.kind,
    );
    return result.lock;
  };
  let lock: Bytes | undefined;
  if (rooted) {
    const driver = await RowDriver.connectDirectory(
      d.origin,
      d.key,
      d.identity,
      d.space,
    );
    try {
      lock = await save(driver);
    } finally {
      await driver.close();
    }
  }
  const signer = new SigningKey();
  const space = parseDid(signer.did)!.toHex();
  const genesis = {
    space,
    firstOwner: parseDid(d.key.did)!.toHex(),
    root: lock ? JSON.parse(new TextDecoder().decode(lock)).lineage : undefined,
    createdAtMs: BigInt(Date.now()),
  };
  await wire(
    d,
    async (owner) => {
      owner.send(encodeSpaceMessage({
        kind: "create",
        requestId: 1,
        genesis: {
          ...genesis,
          signature: signer.sign(genesisSigningBytes(genesis)).toHex(),
        },
      }));
      const reply = decodeSpaceMessage(await receive(owner));
      assert(reply.kind === "created" && reply.result.kind === "created");
      assertEquals(reply.result.space, space);
      const instance = reply.result.spaceInstance;
      if (lock) {
        const driver = await RowDriver.connectDirectory(
          origin,
          d.key,
          d.identity,
          space,
        );
        try {
          await save(driver, lock);
          await instantiate(driver, genesis.root);
        } finally {
          await driver.close();
        }
      }
      await run(owner, space, instance, signer.did, reply.result.generation);
    },
    true,
    d.key,
    origin,
  );
}

/** Opens the designated application or redeems a named invitation. */
async function createSpace(d: Deployment, origin: string, rooted: boolean) {
  await withCreatedSpace(
    d,
    origin,
    rooted,
    async (owner, space, instance, did) => {
      const read = async (
        socket: WebSocket,
        instance: string,
        view: number,
      ) => {
        socket.send(encodeMessage({
          kind: "subscribe",
          space,
          instance,
          view,
          subId: 1,
          requestId: 4,
          parameters: new Uint8Array(),
          window: { count: 5, cursor: new Uint8Array() },
          includeChanges: false,
          heldPlanHashes: [],
          once: true,
        }));
        return decodeServerMessage(await receive(socket));
      };
      const invoke = async (
        socket: WebSocket,
        instance: string,
        handler: number,
        args: Bytes,
        evidence?: Bytes,
      ) => {
        const clientEventId = crypto.getRandomValues(new Uint8Array(32))
          .toHex();
        socket.send(encodeMessage({
          kind: "event",
          space,
          instance,
          handler,
          clientEventId,
          createdAtMs: Date.now(),
          arguments: args,
          evidence,
          sessionValues: new Uint8Array(),
          dependencies: [],
        }));
        const frame = decodeServerMessage(await receive(socket));
        assert(frame.kind === "frame");
        assertEquals(frame.outcomes[0]?.clientEventId, clientEventId);
        assertEquals(frame.outcomes[0]?.kind, "committed");
      };
      if (rooted) {
        assertEquals((await read(owner, instance, 2)).kind, "first");
        owner.send(encodeResolution({
          kind: "resolve",
          requestId: 2,
          address: "cf://" + new URL(origin).host + "/" + did + "/~root",
        }));
        const resolved = decodeResolution(await receive(owner));
        assert(
          resolved.kind === "resolved" && resolved.result.kind === "found",
        );
        const { entity, target } = resolved.result;
        assert(entity !== instance && target.kind === "instance");
        assertEquals(target.lineage.length, 64);
        owner.send(
          encodeDescription({
            kind: "describe",
            space,
            instance: entity,
            requestId: 3,
          }),
        );
        const description = decodeDescription(await receive(owner));
        assert(description.kind === "described");
        assertEquals(description.planHash, target.plan);
        const view = description.exports.find((e) => e.kind !== "verb");
        assert(
          view &&
            description.exports.some((e) =>
              e.kind === "verb" && e.name === "add"
            ),
        );
        const first = await read(owner, entity, view.id);
        assert(first.kind === "first", "Created root failed to open");
        assertEquals(baseline(first, description).instance, entity);
        return;
      }
      await wire(
        d,
        async (guest) => {
          assertEquals((await read(guest, instance, 1)).kind, "refusal");
          const verbId = spaceVerbs.invite;
          owner.send(
            encodeSpaceMessage({ kind: "review", requestId: 2, space, verbId }),
          );
          const nonce = decodeSpaceMessage(await receive(owner));
          assert(nonce.kind === "nonce");
          const id = crypto.getRandomValues(new Uint8Array(16));
          const args = inviteArguments({
            id,
            role: 1,
            addressee: parseDid(d.other.did)!.toHex(),
            uses: 1,
            expiresAtMs: BigInt(Date.now() + 60_000),
            note: "Join",
          });
          const signed = spaceReviewSigningBytes({
            space,
            verbId,
            arguments: args,
            nonce: nonce.nonce,
            gestureTimeMs: BigInt(Date.now()),
            surface: "terminal",
          });
          await invoke(
            owner,
            instance,
            verbId,
            args,
            spaceReviewEvidence(signed, d.key.sign(signed)),
          );
          await invoke(guest, instance, spaceVerbs.redeem, invitationKey(id));
          const me = await read(guest, instance, 1);
          assert(me.kind === "first" && me.rows.length > 0);
        },
        true,
        d.other,
        origin,
      );
    },
  );
}

/** Requires one verdict per live contract and public adapter, in any order. */
export function requireLiveRoster(rows: readonly Verdict[]) {
  const required = [
    "connect",
    "resolve",
    "describe",
    "read",
    "follow",
    "call",
    "outcome-recovery",
    "restart-and-generation",
    "surface-adapters",
    "surface/RowDriver",
    "surface/cf-harness",
    "surface/cf",
    "create",
    "invite-and-redeem",
    "delegation",
  ];
  assertEquals(
    rows.map(({ row }) => row).sort(),
    required.sort(),
    "Incomplete live conformance roster",
  );
}

/** Reports each live contract and each surface adapter. */
export async function runMatrix(
  d: Deployment,
  adapters: readonly Surface[],
  connect: Connect = RowDriver.connect,
) {
  const rows: Verdict[] = [];
  const test = async (row: string, run: () => Promise<void>) => {
    rows.push(await check(row, run));
  };
  let root: Driver["root"] | undefined;
  let description: Described | undefined;
  let recovered: Awaited<ReturnType<typeof recover>> | undefined;
  await test("connect", async () => {
    root = await usingDriver(
      d,
      connect,
      (driver) => Promise.resolve(driver.root),
    );
    await handshake(d);
  });
  await test("resolve", async () => {
    assert(root, "Missing bootstrap");
    await resolution(d, root.instanceId);
  });
  await test("describe", async () => {
    assert(root, "Missing bootstrap");
    description = await describe(d, root);
  });
  await test("read", async () => {
    assert(root && description, "Missing interface");
    await usingDriver(d, connect, async (driver) => {
      await driver.subscribe(1);
      for (const value of [1, 2]) {
        const event = driver.event(0, addArguments(value));
        committed(event, await driver.invoke(event));
      }
    });
    await readOnce(d, root, description);
  });
  await test("follow", () =>
    usingDriver(d, connect, async (driver) => {
      assert(description, "Missing interface");
      const first = await driver.subscribe(1);
      assert(first.kind === "first");
      baseline(first, description);
      const index = driver.messages.length;
      const event = driver.event(0, addArguments(10));
      const result = committed(event, await driver.invoke(event));
      const next = await change(driver, index, description, 10);
      assertEquals(next.space, result.positions.space);
      assertEquals(next.generation, result.generation);
      driver.unsubscribe(1);
    }));
  await test("call", () =>
    usingDriver(d, connect, async (driver) => {
      await call(driver, 20);
      const invalid = driver.event(0, new Uint8Array());
      const reply = await driver.invoke(invalid);
      assert(reply.kind === "rejected" && reply.reason.class === "invalid");
      assertEquals((await driver.queryOutcome(invalid)).kind, "not-recorded");
      const refused = {
        ...driver.event(0, addArguments(21)),
        evidence: Uint8Array.of(1),
      };
      const denial = await driver.invoke(refused);
      assert(denial.kind === "refused" && denial.reason.class === "evidence");
      assertEquals(await driver.queryOutcome(refused), {
        kind: "found",
        outcome: denial,
      });
    }));
  await test("outcome-recovery", async () => {
    assert(description, "Missing interface");
    recovered = await recover(d, connect, description);
  });

  await test("restart-and-generation", async () => {
    assert(recovered, "Missing recovered outcome");
    await restart(d, connect, recovered);
  });
  const results: Verdict[] = [];
  for (const [index, adapter] of adapters.entries()) {
    results.push(
      await check("surface/" + adapter.name, async () => {
        const schema = description;
        assert(schema, "Missing interface");
        await usingDriver(
          d,
          connect,
          (observer) => surface(d, adapter, observer, schema, 40 + index),
        );
      }),
    );
  }
  await test("surface-adapters", () => {
    assert(
      results.every((r) => r.status === "pass"),
      "Surface contract failure",
    );
    return Promise.resolve();
  });
  for (const result of results) rows.push(result);
  await test("create", () =>
    d.withDirectory((origin) => createSpace(d, origin, true)));
  await test("invite-and-redeem", () =>
    d.withDirectory((origin) => createSpace(d, origin, false)));
  await test("delegation", () => d.delegation());
  requireLiveRoster(rows);
  return rows;
}
