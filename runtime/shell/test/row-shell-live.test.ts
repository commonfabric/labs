/** Drives the shell's join, leave and build replacement paths against a native directory. */

import { savedDevice } from "../../lib-shell/test/device.fixture.ts";
import { expect } from "@std/expect";
import { fromFileUrl, join, resolve } from "@std/path";

import { binaryRecords } from "@commonfabric/client/host";
import {
  connectDevice,
  DeviceIdentity,
  registerHome,
  RowDriver,
  RowSession,
} from "@commonfabric/lib-shell/row";
import { deriveProtocolEventId } from "@commonfabric/pattern-language/home-steps";
import { parseAddressStrict } from "@commonfabric/client/address";
import {
  type Bytes,
  decodeResolution,
  decodeRows,
  decodeServerMessage,
  decodeSpaceMessage,
  encodeMessage,
  encodeOutcomeQuery,
  encodeResolution,
  encodeSpaceMessage,
  type EventMessage,
  type EventOutcome,
  FrameReader,
  FrameWriter,
  genesisSigningBytes,
  inviteArguments,
  outcomeQuery,
  type ResultValue,
  spaceArguments,
  spaceVerbs,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  addArguments,
  committed,
  receive,
} from "../../client/conformance/matrix.ts";
import { readValue } from "../../client/src/protocol/outcome.ts";
import { provision } from "../../client/demo/serve.ts";
import { run, withServer } from "../../client/integration/browser.ts";
import {
  browserSupport,
  type buildManifest,
} from "../../client/src/boot/manifest.ts";
import {
  authenticateSocket,
  bindBootstrapKey,
  querySocketOutcome,
  signSocketInvocation,
  WebSocketRowTransport,
} from "../../client/src/host/transport.ts";
import {
  decodeDelegation,
  didFromDigest,
  didFromPublicKey,
  parseDid,
  SigningKey,
} from "../../client/src/identity/mod.ts";
import {
  acceptRowOffer,
  bootRowShell,
  directoryFor,
  type InvitationClient,
  joinRowSpace,
  leaveRowSpace,
  membershipTarget,
  personalDirectory,
  resumeRun,
} from "../src/row/mod.ts";
import { installGlobals } from "./browser-globals.ts";
import {
  checkSender,
  invite,
  publishFiles,
  withDirectory,
} from "./row-shell-directory.ts";
import {
  connect,
  type Deployment,
  open,
  receipt,
  redeem,
  resolveRoot,
  type Root,
  type Target,
} from "./row-shell-wire.ts";

/** Records every storage write, including transient ones. */
function storage() {
  const data = new Map<string, string>();
  const writes: string[] = [];
  return {
    data,
    writes,
    ...binaryRecords(data),
    getItem: (k: string) => data.get(k) ?? null,
    setItem(k: string, v: string) {
      writes.push(k, v);
      data.set(k, v);
    },
    removeItem(k: string) {
      data.delete(k);
    },
  };
}

async function link(
  disk: ReturnType<typeof storage>,
  seed: Bytes,
  home?: Deployment,
) {
  const root = new SigningKey(seed);
  if (home) {
    await registerHome(
      { base: new URL(home.url), identity: home.identity },
      root,
    );
  }
  const records: Bytes[] = [];
  const device = await DeviceIdentity.link(
    disk,
    () => Promise.resolve(root),
    BigInt(Date.now() + 120000),
    (verb, bytes) => {
      expect(verb).toBe("record-delegation");
      records.push(bytes);
      return Promise.resolve();
    },
  );
  expect(disk.writes).toHaveLength(0);
  const saved = await savedDevice(disk);
  const statement = decodeDelegation(records[0]);
  expect(statement.kind).toBe("represents");
  expect(statement.issuer).toBe(device.principal);
  expect(statement.delegate).not.toBe(device.principal);
  expect(new SigningKey(saved.deviceSeed).did).toBe(
    statement.delegate,
  );
  expect(saved).toEqual({
    principal: device.principal,
    deviceSeed: saved.deviceSeed,
    chain: records,
  });
  for (const value of disk.writes) {
    expect(value).not.toContain(seed.toHex());
    expect(value).not.toContain(seed.toBase64());
  }
  seed.fill(0);
  return device;
}

/** The shell receives the same trusted click notification as a browser button. */
async function joinPage(
  url: URL,
  disk: ReturnType<typeof storage>,
  redeem: InvitationClient["join"],
  expectedRequests = ["fetch", "socket", "socket"],
) {
  type Button = {
    textContent: string;
    onclick: (event: { isTrusted: boolean }) => Promise<void>;
  };
  let children: Button[] = [];
  const page = {};
  const location = new URL(url);
  const fragment = location.hash.slice(1);
  expect(location.search).not.toContain(fragment);
  const requests: string[] = [];
  const restore = installGlobals({
    localStorage: disk,
    sessionStorage: disk,
    top: page,
    self: page,
    location,
    history: {
      replaceState(_state: unknown, _title: string, next: string) {
        location.href = next;
      },
    },
    document: {
      createElement: () => ({ remove() {} }),
      body: {
        replaceChildren(...nodes: Button[]) {
          children = nodes;
        },
      },
    },
    addEventListener() {},
    fetch: new Proxy(fetch, {
      apply(target, receiver, args) {
        requests.push("fetch");
        return Reflect.apply(target, receiver, args);
      },
    }),
    WebSocket: new Proxy(WebSocket, {
      construct(target, args) {
        requests.push("socket");
        return Reflect.construct(target, args);
      },
    }),
  });
  let calls = 0;
  let failure: unknown;
  try {
    const boot = bootRowShell({
      preview() {
        requests.push("preview");
        throw new Error("Unexpected preview");
      },
      async join(request) {
        calls++;
        try {
          await redeem(request);
        } catch (error) {
          failure = error;
          throw error;
        }
      },
    }, () => {
      throw new Error("Unexpected ordinary boot");
    });
    expect(location.href).toBe(url.origin + "/join");
    await boot;
    const button = children.find((c) => c.textContent === "Join")!;
    await button.onclick({ isTrusted: false });
    expect(calls).toBe(0);
    expect(requests).toEqual([]);
    await button.onclick({ isTrusted: true });
    if (failure) throw failure;
    // A linked device resolves the public invitation coordinates on a
    // direct session. Only the represented session redeems the invitation.
    expect(requests).toEqual(expectedRequests);
  } finally {
    restore();
  }
  expect(calls).toBe(1);
  expect(children.some((c) => c.textContent === "Joined")).toBe(true);
}

async function baseline(
  socket: WebSocket,
  { space, instance, view, description }: Root,
  subId: number,
) {
  socket.send(
    encodeMessage({
      kind: "subscribe",
      space,
      instance,
      view,
      subId,
      requestId: subId + 2,
      once: true,
      parameters: new Uint8Array(),
      window: { count: 10, cursor: new Uint8Array() },
      includeChanges: false,
      heldPlanHashes: [],
    }),
  );
  const first = decodeServerMessage(await receive(socket));
  if (first.kind !== "first") throw new Error("Missing root baseline");
  const rows = decodeRows(first, subId, description);
  expect(rows.instance).toBe(instance);
  expect(rows.view).toBe(view);
  return {
    first,
    counts: rows.edits.flatMap((edit) => {
      if (edit.kind !== "update") return [];
      const key = edit.fields.get(0)?.value;
      const count = edit.fields.get(1)?.value;
      if (key?.kind !== "int" || count?.kind !== "int") {
        throw new Error("Missing grouped count");
      }
      return [[key.value, count.value]];
    }).sort(([a], [b]) => Number(a - b)),
  };
}

async function reload(
  deployment: Deployment,
  disk: ReturnType<typeof storage>,
  invitation: Target,
  manifest: ReturnType<typeof buildManifest>,
) {
  const { identity, url } = deployment;
  const { space } = invitation;
  let replaced = false;
  const sent: Bytes[] = [];
  // Allow one outstanding frame. Settlement releases the next replay.
  let capacity = 1;
  async function boot(stack: AsyncDisposableStack, original: boolean) {
    const device = (await DeviceIdentity.restore(disk))!;
    const { socket } = stack.use(await connect(deployment));
    let root: Root;
    const live = new WebSocketRowTransport();
    const session = new RowSession(
      { identity, base: new URL(url) },
      device.principal,
      "tab",
      {
        async connect(principal) {
          expect(await open(socket, identity, device, null)).toMatchObject({
            kind: "welcome",
            principal,
          });
        },
        async subscribeFresh() {
          root = await resolveRoot(socket, invitation);
          live.connect(socket);
          const { first, counts } = await baseline(socket, root, 1);
          expect(counts).toEqual(original ? [] : [[11n, 1n]]);
          expect(await session.receive(space, first)).toBe(true);
          expect(session.baseline(space, 1)).toEqual(first.rows);
        },
        async queryOutcome(event) {
          const state = await querySocketOutcome(socket, event);
          if (state.kind === "found") {
            receipts.push(committed(event, state.outcome));
          }
          return state;
        },
        send(bytes) {
          if (sent.length >= capacity) return false;
          sent.push(bytes.slice());
          return live.send(bytes);
        },
        discard() {
          throw new Error("Unexpected discontinuity");
        },
        replace(build) {
          expect(build.manifest).toEqual(manifest);
          replaced = true;
        },
        warn() {
          throw new Error("Unable to persist");
        },
      },
      disk,
    );
    stack.defer(() => session.close());
    await session.boot();
    return { socket, session, root: root! };
  }
  const events: EventMessage[] = [];
  const ids: string[] = [];
  async function interrupt() {
    await using stack = new AsyncDisposableStack();
    const { socket, session, root } = await boot(stack, true);
    for (const value of [11, 22, 33]) {
      const clientEventId = crypto.getRandomValues(new Uint8Array(32)).toHex();
      const event: EventMessage = {
        kind: "event",
        space,
        instance: root.instance,
        handler: root.handler,
        planHash: root.description.planHash,
        clientEventId,
        arguments: addArguments(value),
        createdAtMs: Date.now(),
        dependencies: [],
        sessionValues: new Uint8Array(),
      };
      events.push(event);
      ids.push(clientEventId);
      session.submit(event, "Add " + value);
    }
    // The server committed the first call, but the shell missed its receipt.
    const lost = committed(events[0], (await receipt(socket)).outcomes[0]);
    expect(session.pending.map((a) => a.clientEventId)).toEqual(ids);
    await using old = await connect(deployment);
    const end = await open(
      old.socket,
      identity,
      (await DeviceIdentity.restore(disk))!,
      { ...browserSupport, formats: [99] },
    );
    if (end.kind !== "refused" || end.reason !== "update-required") {
      throw new Error("Expected update-required");
    }
    expect(await session.end(end)).toBe(true);
    expect(replaced).toBe(true);
    return lost;
  }
  const lost = await interrupt();
  expect(sent).toEqual([encodeMessage(events[0])]);
  sent.length = 0;
  await using stack = new AsyncDisposableStack();
  const receipts: typeof lost[] = [];
  const { socket, session, root } = await boot(stack, false);
  expect(receipts).toEqual([lost]);
  for (const [index, event] of events.slice(1).entries()) {
    expect(sent[index]).toEqual(encodeMessage(event));
    const frame = await receipt(socket);
    capacity++;
    receipts.push(committed(event, frame.outcomes[0]));
    expect(await session.receive(space, frame)).toBe(true);
    expect(session.pending.map((a) => a.clientEventId)).toEqual(
      ids.slice(index + 2),
    );
  }
  expect(receipts[0]).toEqual(lost);
  expect(disk.data.size).toBe(0);
  const after = await baseline(socket, root, 2);
  expect(new Set(receipts.map((r) => r.minted[0].id)).size).toBe(3);
  expect(sent).toHaveLength(2);
  expect(after.counts).toEqual([[11n, 1n], [22n, 1n], [33n, 1n]]);
  socket.send(await signSocketInvocation(socket, events[1]));
  expect((await receipt(socket)).outcomes).toEqual([receipts[1]]);
  const again = await baseline(socket, root, 3);
  expect(again.counts).toEqual(after.counts);
  expect(again.first.positions).toEqual(after.first.positions);
}

/** Keeps signing and directory files across process restarts. */
async function directory(
  dir: string,
  owner: string,
  personalSeed?: Bytes,
) {
  await Deno.mkdir(dir, { recursive: true });
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const identity = new SigningKey(seed).did;
  const config = join(dir, "server.json");
  const assets = join(dir, "public");
  await publishFiles(assets, {
    "index.html": Uint8Array.of(32),
    "main.js": Uint8Array.of(32),
    "worker.js": Uint8Array.of(32),
    "commonfabric_core_wasm.wasm": Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0),
  });
  if (personalSeed) {
    await Deno.writeFile(join(dir, "viewer-0.seed"), personalSeed, {
      mode: 0o600,
    });
    const lock = JSON.parse(await Deno.readTextFile(join(dir, "root.lock")));
    const relation = lock.relations.active["entry#Home/PerSpace"];
    const field = lock.fields[relation].active.owner;
    const settings = {
      lineage: lock.lineage,
      plans: [
        join(dir, "root.plan"),
        ...JSON.parse(await Deno.readTextFile(join(dir, "manifest.json"))).links
          .map((link: { plan: string }) => join(dir, link.plan)),
      ],
      bootstrap: {
        inputs: ["input", "state"].map(
          (prefix) => [
            lock.exports.active[prefix + ":entry#Home.owner"],
            relation,
            field,
          ],
        ),
        rows: [{
          relation,
          subject: owner,
          fields: { [field]: { context: "principal" } },
        }],
      },
    };
    await Deno.writeTextFile(join(dir, "demo.json"), JSON.stringify(settings));
    return async (server: string, visit: (d: Deployment) => Promise<void>) => {
      await using resources = new AsyncDisposableStack();
      const { child, signers } = await provision(
        resources,
        [{ dir, owner: 0 }],
        dir,
        server,
      );
      await visit({ identity: signers.identity, url: child.native });
    };
  }
  await Deno.writeFile(join(dir, "seed"), seed, { mode: 0o600 });
  await Deno.writeTextFile(
    join(dir, "creation.json"),
    JSON.stringify({
      creators: { [owner]: 1 },
      invitation_lifetime_ms: 120000,
      invitation_by_secret: true,
    }),
  );
  await Deno.writeTextFile(
    config,
    JSON.stringify({
      listen: "127.0.0.1:0",
      server: identity,
      static_dir: assets,
      data_dir: dir,
    }),
  );
  return (server: string, visit: (d: Deployment) => Promise<void>) =>
    withServer(
      server,
      ["--compile-mode", "in-process", config],
      (host) => visit({ identity, url: "http://" + host }),
      { CF_SIGNING_SEED_FILE: join(dir, "seed") },
    );
}

/** Creates an empty space on an authenticated owner's session. */
async function createSpace(socket: WebSocket, owner: SigningKey) {
  const key = new SigningKey();
  const space = parseDid(key.did)!.toHex();
  const genesis = {
    space,
    firstOwner: parseDid(owner.did)!.toHex(),
    createdAtMs: BigInt(Date.now()),
  };
  socket.send(encodeSpaceMessage({
    kind: "create",
    requestId: 1,
    genesis: {
      ...genesis,
      spaceKey: key.publicKey.toHex(),
      signature: key.signBare(genesisSigningBytes(genesis)).toHex(),
    },
  }));
  const reply = decodeSpaceMessage(await receive(socket));
  if (reply.kind !== "created" || reply.result.kind !== "created") {
    throw new Error("Creation failed");
  }
  return {
    space,
    instance: reply.result.spaceInstance,
    publicKey: key.publicKey,
  };
}

/** Coordinates shared across server restarts. */
type Instance = Awaited<ReturnType<typeof createSpace>>;

/** A configured pattern instance and the plan admitted at installation. */
type Installed = Omit<Instance, "publicKey"> & { planHash: string };

/** Waits for durable admission before the next setup operation. */
async function write(
  socket: WebSocket,
  target: Instance | Installed,
  handler: number,
  args: Bytes,
  reviewed = false,
) {
  const clientEventId = crypto.getRandomValues(new Uint8Array(32)).toHex();
  socket.send(
    await signSocketInvocation(socket, {
      kind: "event",
      ...target,
      handler,
      clientEventId,
      arguments: args,
      createdAtMs: Date.now(),
      dependencies: [],
      sessionValues: new Uint8Array(),
    }, reviewed),
  );
  const outcome = (await receipt(socket)).outcomes[0];
  expect(outcome).toMatchObject({ kind: "committed", clientEventId });
  if (outcome.kind !== "committed") throw new Error("Setup failed");
  return outcome;
}

/** Grants an entry or issues one reviewed invitation for the test room. */
async function grant(
  socket: WebSocket,
  target: Instance,
  member?: string,
  invitationId?: string,
  secret?: Bytes,
) {
  const verbId = invitationId ? spaceVerbs.invite : spaceVerbs.grant;
  const args = invitationId
    ? inviteArguments({
      id: Uint8Array.fromHex(invitationId),
      role: 2,
      addressee: member ? parseDid(member)!.toHex() : undefined,
      secret,
      note: "Invitation",
      uses: 1,
      expiresAtMs: BigInt(Date.now() + 100000),
    })
    : spaceArguments(
      new Map<number, ResultValue>([
        [1, {
          kind: "bytes",
          value: member ? parseDid(member)! : new Uint8Array(),
        }],
        [2, { kind: "enum", value: member ? 2 : 1 }],
      ]),
    );
  await write(socket, target, verbId, args, true);
}

/** Reads the configured installation on the owner's verified session. */
async function installation(
  d: Deployment,
  socket: WebSocket,
  token: Bytes,
  space: string,
): Promise<Installed> {
  const response = await fetch(d.url + "/spaces/" + space + "/api/bootstrap", {
    headers: { Authorization: "Bearer " + token.toHex() },
  });
  const info = await response.json();
  bindBootstrapKey(socket, info);
  return {
    space: info.spaceId,
    instance: info.instances[0].instanceId,
    planHash: info.instances[0].planHash,
  };
}

/** Links a new key and retains only the device and its public identifier. */
async function newDevice(seed: Bytes) {
  const disk = storage();
  const device = await link(disk, seed.slice());
  const statement = (await savedDevice(disk)).chain[0];
  return { device, delegate: decodeDelegation(statement).delegate };
}

/** Compares the wire replies for a private target and a missing space. */
async function checkOutsider(
  server: Deployment,
  key: SigningKey,
  target: Instance,
  clientEventId: string,
) {
  /** Opens a fresh session so both replies carry the same sequence numbers. */
  async function probe(publicKey: Bytes) {
    const space = parseDid(didFromPublicKey(publicKey))!.toHex();
    await using session = await connect(server);
    const { socket } = session;
    await authenticateSocket(socket, {
      key,
      identity: server.identity,
      spaceKeys: [publicKey],
    });
    const did = didFromDigest(Uint8Array.fromHex(space));
    socket.send(encodeResolution({
      kind: "resolve",
      requestId: 3,
      address: `cf://${new URL(server.url).host}/${did}/~space`,
    }));
    const resolution = await receive(socket);
    expect(decodeResolution(resolution)).toMatchObject({
      kind: "resolved",
      requestId: 3,
      result: { kind: "notFound" },
    });
    const event: EventMessage = {
      kind: "event",
      space,
      instance: target.instance,
      planHash: "00".repeat(32),
      handler: spaceVerbs.leave,
      clientEventId,
      arguments: spaceArguments(new Map()),
      createdAtMs: Date.now(),
      dependencies: [],
      sessionValues: new Uint8Array(),
    };
    socket.send(encodeOutcomeQuery(await outcomeQuery(1, event)));
    const query = await receive(socket);
    expect(decodeServerMessage(query)).toMatchObject({
      kind: "refusal",
      requestId: 1,
      subId: 0,
      reason: "refused",
      code: "not-found",
    });
    socket.send(await signSocketInvocation(socket, event));
    const reply = await receive(socket);
    expect(decodeServerMessage(reply)).toMatchObject({
      kind: "frame",
      outcomes: [{
        clientEventId,
        kind: "rejected",
        reason: { class: "not-found" },
      }],
    });
    return [resolution, query, reply];
  }
  expect(await probe(target.publicKey)).toEqual(
    await probe(new SigningKey().publicKey),
  );
}

/** The single-space engine addresses handlers directly. The directory uses verbs. */
async function openPersonal(
  d: Deployment,
  home: Installed,
  device: DeviceIdentity,
  lock: {
    handlers: { active: Record<string, number> };
    views: { active: Record<string, number> };
  },
) {
  const connection = await connect(d);
  try {
    const { socket } = connection;
    expect(await open(socket, d.identity, device)).toMatchObject({
      kind: "welcome",
      principal: device.principal,
    });
    const driver = device.driver(
      socket,
      didFromDigest(Uint8Array.fromHex(home.space)),
    );
    const instance = home.instance;
    const view = lock.views.active["entry#Home.spaces"];
    const first = await driver.subscribe(1, undefined, { instance, view });
    expect(first.kind).toBe("first");
    const description = await driver.describe(instance);
    driver.unsubscribe(1);
    const personal = personalDirectory({
      principal: device.principal,
      description,
      async read(view) {
        const exp = description.exports.find((e) =>
          e.id === view && e.kind !== "verb"
        )!;
        const slot = lock.views.active["entry#Home." + exp.name];
        const first = await driver.subscribe(2, undefined, {
          instance,
          view: slot,
          once: true,
        });
        if (first.kind !== "first") throw new Error("Missing Home baseline");
        // The engine supplies the session and executable coordinates followed by
        // private state and one view. Check the coordinates before projecting it.
        const ids = new FrameReader(first.identifiers, "payload");
        ids.identifier();
        expect(ids.text()).toBe(device.principal);
        expect(ids.identifier()).toBe(home.space);
        expect(ids.identifier()).toBe(instance);
        expect(ids.bytes(32).toHex()).toBe(description.planHash);
        expect(ids.u32()).toBe(slot);
        const rows = new FrameReader(first.rows, "payload");
        // Skip each state row (relation, id, version, label, optional occurrence
        // and expiry) and its labeled fields. The remaining bytes are view edits.
        rows.list(() => {
          rows.bytes(48);
          if (rows.bool()) rows.u64();
          if (rows.bool()) rows.u64();
          rows.list(() => {
            rows.bytes(8);
            if (rows.bool()) readValue(rows);
          });
        });
        const body = new FrameWriter("payload");
        body.u32(0);
        body.bytes(rows.rest());
        const metadata = new FrameWriter("payload");
        metadata.u32(2);
        metadata.bytes(Uint8Array.fromHex(instance));
        metadata.bytes(Uint8Array.fromHex(description.planHash));
        metadata.u32(view);
        metadata.u8(0);
        return decodeRows(
          { ...first, identifiers: metadata.finish(), rows: body.finish() },
          2,
          description,
        );
      },
      invoke(name, args, id) {
        const handler = lock.handlers.active["model.ts#" + name] ??
          lock.handlers.active["inbox.ts#" + name];
        return driver.invoke(
          driver.event(handler, args, id, {
            instance,
            planHash: home.planHash,
          }),
        );
      },
    });
    return { ...connection, personal };
  } catch (error) {
    await connection[Symbol.asyncDispose]();
    throw error;
  }
}

/** Tracks submissions while reading membership through the shell's real target. */
async function openTarget(
  d: Deployment,
  target: Instance,
  root: SigningKey,
) {
  const connection = await connect(d);
  const { socket } = connection;
  const principal = root.did;
  const did = didFromDigest(Uint8Array.fromHex(target.space));
  const driver = await RowDriver.authenticate(
    socket,
    target.space,
    root,
    d.identity,
  );
  const authority = new URL(d.url).host;
  const room = membershipTarget(
    driver,
    principal,
    authority,
    did,
    target.instance,
  );
  const outcomes: EventOutcome[] = [];
  return {
    ...connection,
    outcomes,
    room: {
      ...room,
      async send(handler: number, args: Bytes, id: string) {
        const outcome = await room.send(handler, args, id);
        outcomes.push(outcome);
        return outcome;
      },
    },
  };
}

describe("row-shell-live", () => {
  /** Repeats an interrupted leave with only the durable state on the two servers. */
  async function recoverLeave(access: "private" | "everyone") {
    const dir = await Deno.makeTempDir();
    try {
      const build = resolve(
        Deno.env.get("CARGO_TARGET_DIR") ?? join(dir, "target"),
      );
      await run("cargo", [
        "build",
        "--locked",
        "--target-dir",
        build,
        "-p",
        "commonfabric-core-server",
        "-p",
        "commonfabric-core-compiler",
      ], new URL("../../core/", import.meta.url));
      const server = join(build, "debug", "commonfabric-row-server");
      const seed = crypto.getRandomValues(new Uint8Array(32));
      const principal = new SigningKey(seed.slice());
      const owner = new SigningKey();
      const outsider = new SigningKey();
      const room = await directory(
        join(dir, "room"),
        owner.did,
      );
      const entry = new URL(
        "../../../patterns/system/home/",
        import.meta.url,
      );
      const out = join(dir, "personal");
      await run(join(build, "debug", "commonfabric-compiler"), [
        "--compile",
        fromFileUrl(new URL("main.tsx", entry)),
        "--out-dir",
        out,
      ]);
      const personal = await directory(
        out,
        principal.did,
        seed,
      );
      const both = (visit: (a: Deployment, b: Deployment) => Promise<void>) =>
        room(server, (a) => personal(server, (b) => visit(a, b)));
      const lock = JSON.parse(await Deno.readTextFile(join(out, "root.lock")));

      expect(await checkSender(out, lock.relations.active)).toBe(
        lock.handlers.active["inbox.ts#offer"],
      );
      expect(lock.exports.active["output:entry#Home.verbRoles"])
        .toBeUndefined();
      let target: Instance;
      let home: Installed;
      let first: EventOutcome;
      let firstDelegate: string;
      let firstRun: string;
      let old: string;
      const token = crypto.getRandomValues(new Uint8Array(32));
      await both(async (a, b) => {
        await using admin = await connect(a);
        await authenticateSocket(admin.socket, {
          key: owner,
          identity: a.identity,
        });
        await using user = await connect(b);
        const welcome = await authenticateSocket(user.socket, {
          key: principal,
          identity: b.identity,
        });
        target = await createSpace(admin.socket, owner);
        if (access === "everyone") await grant(admin.socket, target);
        await grant(admin.socket, target, principal.did);
        home = await installation(
          b,
          user.socket,
          welcome.token,
          parseDid(principal.did)!.toHex(),
        );
        const { device, delegate } = await newDevice(seed);
        firstDelegate = delegate;
        // The room server has no lease on the personal server's revocations.
        await using foreign = await connect(a);
        expect(await open(foreign.socket, a.identity, device, null))
          .toMatchObject({
            kind: "refused",
            reason: "authentication",
          });
        await using session = await openPersonal(b, home, device, lock);
        const { personal } = session;
        await using remote = await openTarget(a, target, principal);
        const { room } = remote;
        old = (await room.me())!.membershipId;
        await joinRowSpace(room, personal);
        expect(await personal.spaces()).toEqual([{
          did: room.did,
          name: "",
          role: "writer",
          membershipId: old,
        }]);
        await using wrong = await openTarget(
          a,
          { ...target, instance: "00".repeat(32) },
          principal,
        );
        await expect(wrong.room.me()).rejects.toThrow(
          "Target instance unconfirmed",
        );
        await expect(leaveRowSpace({
          ...room,
          async send(handler, args, id) {
            const receipt = await room.send(handler, args, id);
            session.socket.close();
            return receipt;
          },
        }, personal)).rejects.toThrow();
        expect(remote.outcomes).toHaveLength(1);
        first = remote.outcomes[0];
        expect(first.kind).toBe("committed");
        await using inspect = await openPersonal(b, home, device, lock);
        await grant(
          admin.socket,
          target,
          principal.did,
          "56".repeat(16),
        );
        await grant(
          admin.socket,
          target,
          undefined,
          "78".repeat(16),
          token,
        );
        await inspect.personal.offer(
          room.did,
          room.instance,
          "56".repeat(16),
          "Invitation",
        );
        const [pending] = await inspect.personal.pending();
        firstRun = pending.id;
        expect(first.clientEventId).toBe(
          deriveProtocolEventId(Uint8Array.fromHex(firstRun), "leave").toHex(),
        );
      });
      await both(async (a, b) => {
        const { device, delegate } = await newDevice(seed);
        expect(delegate).not.toBe(firstDelegate);
        if (access === "private") {
          await checkOutsider(a, outsider, target, first.clientEventId);
        }
        await using session = await openPersonal(b, home, device, lock);
        const { personal } = session;
        await using remote = await openTarget(a, target, principal);
        const { room } = remote;
        expect(await room.me()).toBeUndefined();
        if (access === "private") {
          await resumeRun(personal, room, firstRun);
          expect(await personal.spaces()).toEqual([]);
        }
        const [delivery] = await personal.offers();
        expect(delivery).toMatchObject({
          note: "Invitation",
          did: room.did,
          fromName: "",
          fromPrincipal: principal.did,
        });
        await expect(acceptRowOffer(
          {
            ...room,
            async send(handler, args, id) {
              expect((await room.send(handler, args, id)).kind).toBe(
                "committed",
              );
              throw new Error("Interrupted after redeem");
            },
          },
          personal,
          delivery.delivery,
        )).rejects.toThrow("Interrupted after redeem");
        const accepted = (await personal.pending()).find((r) =>
          r.kind === "join"
        )!;
        expect(remote.outcomes[0].clientEventId).toBe(
          deriveProtocolEventId(Uint8Array.fromHex(accepted.id), "redeem")
            .toHex(),
        );
        const third = await newDevice(seed);
        await using secondSession = await openPersonal(
          b,
          home,
          third.device,
          lock,
        );
        await using secondTarget = await openTarget(
          a,
          target,
          principal,
        );
        const next = (await secondTarget.room.me())!.membershipId;
        expect(next).not.toBe(old);
        await resumeRun(secondSession.personal, secondTarget.room, accepted.id);
        expect(secondTarget.outcomes).toEqual([]);
        expect(await personal.offers()).toEqual([]);
        // The first leave can arrive after the second membership.
        await resumeRun(personal, room, firstRun);
        expect(remote.outcomes).toHaveLength(1);
        expect((await personal.spaces()).map((r) => r.membershipId)).toEqual([
          next,
        ]);
        await expect(leaveRowSpace({
          ...room,
          async send(handler, args, id) {
            expect((await room.send(handler, args, id)).kind).toBe("committed");
            throw new Error("Interrupted after leave");
          },
        }, personal)).rejects.toThrow("Interrupted after leave");
        const [last] = await secondSession.personal.pending();
        expect(last.id).not.toBe(firstRun);
        await resumeRun(secondSession.personal, secondTarget.room, last.id);
        await leaveRowSpace(room, personal);
        expect(remote.outcomes).toHaveLength(2);
        expect(remote.outcomes[1].clientEventId).not.toBe(first.clientEventId);
        expect(remote.outcomes[1].clientEventId).toBe(
          deriveProtocolEventId(Uint8Array.fromHex(last.id), "leave").toHex(),
        );
        expect(await room.me()).toBeUndefined();
        expect(await personal.spaces()).toEqual([]);
        expect(await personal.pending()).toEqual([]);
        const open = await personal.join(
          room.did,
          room.instance,
          "78".repeat(16),
          true,
        );
        expect(await resumeRun(secondSession.personal, secondTarget.room, open))
          .toBe("needs-secret");
        expect((await personal.pending()).map((r) => r.id)).toEqual([open]);
        await using fresh = await openTarget(
          a,
          target,
          principal,
        );
        await joinRowSpace(
          fresh.room,
          secondSession.personal,
          "78".repeat(16),
          token,
        );
        expect(fresh.outcomes).toHaveLength(1);
        expect(fresh.outcomes[0].clientEventId).toBe(
          deriveProtocolEventId(Uint8Array.fromHex(open), "redeem").toHex(),
        );
        expect(fresh.outcomes[0].clientEventId).not.toBe(
          remote.outcomes[0].clientEventId,
        );
        expect(await personal.pending()).toEqual([]);
        const finalId = (await fresh.room.me())!.membershipId;
        expect([old, next]).not.toContain(finalId);
        expect((await personal.spaces()).map((r) => r.membershipId)).toEqual([
          finalId,
        ]);
      });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  }

  it("recovers a private space leave on another device after both servers restart", () =>
    recoverLeave("private"));

  it("recovers a leave on another device after both native servers restart", () =>
    recoverLeave("everyone"));

  it("opens the first delegated session for a new principal and a second device", async () => {
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const principal = new SigningKey(seed).did;
    await withDirectory(new SigningKey(), principal, async (deployment) => {
      for (const disk of [storage(), storage()]) {
        const device = await link(disk, seed.slice(), deployment);
        await using guest = await connect(deployment);
        expect(await open(guest.socket, deployment.identity, device, null))
          .toMatchObject({ kind: "welcome", principal });
      }
    });
  });

  it("records an invitation in a fresh principal's Home on the same server", async () => {
    const owner = new SigningKey();
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const principal = new SigningKey(seed).did;
    await withDirectory(owner, principal, async (deployment) => {
      const url = await invite(deployment, owner);
      const disk = storage();
      const device = await link(disk, seed, deployment);
      const server = {
        base: new URL(deployment.url),
        identity: deployment.identity,
      };
      await joinPage(url, disk, async (request) => {
        const { space } = parseAddressStrict(request.address);
        if (!space || !request.instance) {
          throw new Error("Missing invitation target");
        }
        await using sessions = new AsyncDisposableStack();
        const connect = async (did: string) => {
          const connection = await connectDevice(
            server,
            device,
            did,
            () => Promise.resolve(),
          );
          sessions.defer(() => connection.driver.close());
          return connection;
        };
        const remote = await connect(space);
        const personal = await directoryFor(connect, principal);
        const target = membershipTarget(
          remote.driver,
          principal,
          location.host,
          space,
          request.instance,
        );
        const { invitationId, secret } = request.arguments;
        expect(await joinRowSpace(target, personal, invitationId, secret)).toBe(
          "complete",
        );
        const membership = await target.me();
        expect(membership?.role).toBe("writer");
        expect(await personal.spaces()).toMatchObject([{
          did: space,
          role: "writer",
          membershipId: membership?.membershipId,
        }]);
        expect(await personal.pending()).toEqual([]);
      }, ["fetch", "socket", "fetch", "socket", "socket"]);
    });
  });

  it("joins by fragment with a linked device and recovers three gestures across a required update", async () => {
    const owner = new SigningKey();
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const principal = new SigningKey(seed).did;
    await withDirectory(owner, principal, async (deployment, manifest) => {
      const url = await invite(deployment, owner);
      const disk = storage();
      const device = await link(disk, seed.slice(), deployment);
      let consumed: Bytes | undefined;
      let target: Target | undefined;
      await joinPage(url, disk, async (request) => {
        const { space } = parseAddressStrict(request.address);
        if (!space) throw new Error("Missing invitation space");

        const { secret } = request.arguments;
        consumed = secret;
        await using guest = await connect(deployment);
        const { socket } = guest;
        expect(await open(socket, deployment.identity, device, null))
          .toMatchObject({
            kind: "welcome",
            principal,
          });
        socket.send(
          encodeResolution({
            kind: "resolve",
            requestId: 9,
            address: request.address,
          }),
        );
        expect(decodeResolution(await receive(socket))).toMatchObject({
          kind: "resolved",
          requestId: 9,
          result: { kind: "notFound" },
        });
        target = await redeem(socket, space, request);
        const root = await resolveRoot(socket, target);
        expect((await baseline(socket, root, 1)).counts).toEqual([]);
      });
      expect(consumed).toEqual(new Uint8Array(32));
      if (!target) throw new Error("Missing redeemed target");
      await reload(deployment, disk, target, manifest);
      expect(disk.writes.join("")).not.toContain(url.hash.slice(1));
    });
  });
});
