/** Drives the shell's join, leave and build replacement paths against a native directory. */

import { expect } from "@std/expect";
import { fromFileUrl, join, resolve } from "@std/path";

import { DeviceIdentity, RowSession } from "@commonfabric/lib-shell/row";
import { deriveProtocolEventId } from "@commonfabric/pattern-language/home-steps";
import { parseAddressStrict } from "@commonfabric/row-client/address";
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
  genesisSigningBytes,
  outcomeQuery,
  type ResultValue,
  spaceArguments,
  spaceReviewEvidence,
  spaceReviewSigningBytes,
  spaceVerbs,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  addArguments,
  committed,
  receive,
} from "../../row-client/conformance/matrix.ts";
import { run, withServer } from "../../row-client/integration/browser.ts";
import {
  browserSupport,
  type buildManifest,
} from "../../row-client/src/boot/manifest.ts";
import { authenticateSocket } from "../../row-client/src/host/transport.ts";
import {
  decodeDelegation,
  didFromDigest,
  parseDid,
  SigningKey,
} from "../../row-client/src/identity/mod.ts";
import {
  bootRowShell,
  type InvitationClient,
  leaveRowSpace,
} from "../src/row/mod.ts";
import { installGlobals } from "./browser-globals.ts";
import { invite, publishFiles, withDirectory } from "./row-shell-directory.ts";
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

async function link(disk: ReturnType<typeof storage>, seed: Bytes) {
  const records: Bytes[] = [];
  const device = await DeviceIdentity.link(
    disk,
    () => Promise.resolve(new SigningKey(seed)),
    BigInt(Date.now() + 10000),
    (verb, bytes) => {
      expect(verb).toBe("record-delegation");
      records.push(bytes);
      return Promise.resolve();
    },
  );
  expect(disk.writes).toHaveLength(2);
  const saved = JSON.parse(disk.writes[1]);
  const statement = decodeDelegation(records[0]);
  expect(statement.kind).toBe("represents");
  expect(statement.issuer).toBe(device.principal);
  expect(statement.delegate).not.toBe(device.principal);
  expect(new SigningKey(Uint8Array.fromHex(saved.deviceSeed)).did).toBe(
    statement.delegate,
  );
  expect(saved).toEqual({
    principal: device.principal,
    deviceSeed: saved.deviceSeed,
    chain: [records[0].toBase64()],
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
  redeem: InvitationClient["redeem"],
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
      async redeem(request) {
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
    expect(location.href).toBe(url.origin + "/row/join");
    await boot;
    const button = children.find((c) => c.textContent === "Join")!;
    await button.onclick({ isTrusted: false });
    expect(calls).toBe(0);
    expect(requests).toEqual([]);
    await button.onclick({ isTrusted: true });
    if (failure) throw failure;
    expect(requests).toEqual(["fetch", "socket"]);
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
    const device = DeviceIdentity.restore(disk)!;
    const { socket } = stack.use(await connect(deployment));
    let root: Root;
    const session = new RowSession(
      { identity, base: new URL(url) },
      device.principal,
      "tab",
      {
        async connect(principal) {
          expect(await open(socket, identity, device)).toMatchObject({
            kind: "welcome",
            principal,
          });
        },
        async subscribeFresh() {
          root = await resolveRoot(socket, invitation);
          const { first, counts } = await baseline(socket, root, 1);
          expect(counts).toEqual(original ? [] : [[11n, 1n]]);
          expect(await session.receive(space, first)).toBe(true);
          expect(session.baseline(space, 1)).toEqual(first.rows);
        },
        send(bytes) {
          if (sent.length >= capacity) return false;
          sent.push(bytes.slice());
          socket.send(bytes);
          return true;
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
      DeviceIdentity.restore(disk)!,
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
  const { socket, session, root } = await boot(stack, false);
  const receipts = [];
  for (const [index, event] of events.entries()) {
    expect(sent[index]).toEqual(encodeMessage(event));
    const frame = await receipt(socket);
    capacity++;
    receipts.push(committed(event, frame.outcomes[0]));
    expect(await session.receive(space, frame)).toBe(true);
    expect(session.pending.map((a) => a.clientEventId)).toEqual(
      ids.slice(index + 1),
    );
  }
  expect(receipts[0]).toEqual(lost);
  expect(disk.data.size).toBe(1);
  const after = await baseline(socket, root, 2);
  expect(new Set(receipts.map((r) => r.minted[0].id)).size).toBe(3);
  expect(sent).toHaveLength(3);
  expect(after.counts).toEqual([[11n, 1n], [22n, 1n], [33n, 1n]]);
  socket.send(sent[1]);
  expect((await receipt(socket)).outcomes).toEqual([receipts[1]]);
  const again = await baseline(socket, root, 3);
  expect(again.counts).toEqual(after.counts);
  expect(again.first.positions).toEqual(after.first.positions);
}

/** Keeps signing and directory files across process restarts. */
async function directory(
  dir: string,
  owner: string,
  principal: string,
  { plan, outsider }: { plan?: string; outsider?: string },
) {
  await Deno.mkdir(dir, { recursive: true });
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const identity = new SigningKey(seed).did;
  const peer = new SigningKey().did;
  const config = join(dir, "server.json");
  const assets = join(dir, "public");
  await publishFiles(assets, {
    "index.html": Uint8Array.of(32),
    "main.js": Uint8Array.of(32),
    "worker.js": Uint8Array.of(32),
    "commonfabric_core_wasm.wasm": Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0),
  });
  await Deno.writeFile(join(dir, "seed"), seed, { mode: 0o600 });
  await Deno.writeFile(
    join(dir, "pair"),
    crypto.getRandomValues(new Uint8Array(32)),
    { mode: 0o600 },
  );
  await Deno.writeTextFile(join(dir, "revocations"), "[]");
  let configData;
  if (plan) {
    const space = crypto.getRandomValues(new Uint8Array(32)).toHex();
    const lock = JSON.parse(await Deno.readTextFile(join(dir, "root.lock")));
    const relation = lock.relations.active["entry#Home/PerSpace"];
    const field = lock.fields[relation].active.owner;
    configData = {
      space,
      database: join(dir, "store.sqlite"),
      plans: [plan],
      pattern_owners: { [space]: principal },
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
          subject: principal,
          fields: { [field]: { context: "principal" } },
        }],
      },
    };
  } else {
    await Deno.writeTextFile(
      join(dir, "creation.json"),
      JSON.stringify({ creators: { [owner]: 1 } }),
    );
    configData = { plans_dir: dir, spaces: [] };
  }
  await Deno.writeTextFile(
    config,
    JSON.stringify({
      listen: "127.0.0.1:0",
      server: identity,
      principals: [
        ...new Set([owner, principal, ...(outsider ? [outsider] : [])]),
      ],
      static_dir: assets,
      ...configData,
      known_peers: { [peer]: "127.0.0.1:0" },
      peer_secrets: { [peer]: join(dir, "pair") },
      peer_homes: [{
        issuer: principal,
        peer,
        generation: 0,
        journal: join(dir, "revocations"),
      }],
    }),
  );
  return (server: string, visit: (d: Deployment) => Promise<void>) =>
    withServer(
      server,
      ["--compile-mode", "in-process", config],
      (host) => visit({ identity, url: "http://" + host }),
      { CF_ROW_SIGNING_SEED_FILE: join(dir, "seed") },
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
      signature: key.sign(genesisSigningBytes(genesis)).toHex(),
    },
  }));
  const reply = decodeSpaceMessage(await receive(socket));
  if (reply.kind !== "created" || reply.result.kind !== "created") {
    throw new Error("Creation failed");
  }
  return { space, instance: reply.result.spaceInstance };
}

/** Coordinates shared across server restarts. */
type Instance = Awaited<ReturnType<typeof createSpace>>;

/** A configured pattern instance and the plan admitted at installation. */
type Installed = Instance & { planHash: string };

/** Waits for durable admission before the next setup operation. */
async function write(
  socket: WebSocket,
  target: Instance | Installed,
  handler: number,
  args: Bytes,
  evidence?: Bytes,
) {
  const clientEventId = crypto.getRandomValues(new Uint8Array(32)).toHex();
  socket.send(encodeMessage({
    kind: "event",
    ...target,
    handler,
    clientEventId,
    arguments: args,
    evidence,
    createdAtMs: Date.now(),
    dependencies: [],
    sessionValues: new Uint8Array(),
  }));
  const outcome = (await receipt(socket)).outcomes[0];
  expect(outcome).toMatchObject({ kind: "committed", clientEventId });
  if (outcome.kind !== "committed") throw new Error("Setup failed");
  return outcome;
}

/** Grants the device principal a personal entry or everyone read access. */
async function grant(
  socket: WebSocket,
  target: Instance,
  key: SigningKey,
  member?: string,
) {
  const { space } = target;
  const verbId = spaceVerbs.grant;
  socket.send(
    encodeSpaceMessage({ kind: "review", space, verbId, requestId: 2 }),
  );
  const challenge = decodeSpaceMessage(await receive(socket));
  if (challenge.kind !== "nonce") throw new Error("Missing grant review");
  const args = spaceArguments(
    new Map<number, ResultValue>([
      [1, {
        kind: "bytes",
        value: member ? parseDid(member)! : new Uint8Array(),
      }],
      [2, { kind: "enum", value: member ? 2 : 1 }],
    ]),
  );
  const signed = spaceReviewSigningBytes({
    space,
    verbId,
    arguments: args,
    nonce: challenge.nonce,
    gestureTimeMs: BigInt(Date.now()),
    surface: "shell",
  });
  await write(
    socket,
    target,
    verbId,
    args,
    spaceReviewEvidence(signed, key.sign(signed)),
  );
}

/** Reads the configured installation on the owner's verified session. */
async function installation(
  d: Deployment,
  token: Bytes,
): Promise<Installed> {
  const response = await fetch(d.url + "/api/bootstrap", {
    headers: { Authorization: "Bearer " + token.toHex() },
  });
  const info = await response.json();
  return {
    space: info.spaceId,
    instance: info.instances[0].instanceId,
    planHash: info.instances[0].planHash,
  };
}

/** Records identical metadata for every join to isolate the occurrence ID. */
async function record(socket: WebSocket, home: Installed, space: string) {
  socket.send(encodeMessage({
    kind: "subscribe",
    requestId: 1,
    subId: 1,
    ...home,
    view: 1780424312,
    once: true,
    parameters: new Uint8Array(),
    window: { count: 1, cursor: new Uint8Array() },
    includeChanges: false,
    heldPlanHashes: [],
  }));
  expect(decodeServerMessage(await receive(socket)).kind).toBe("first");
  const args = spaceArguments(
    new Map<number, ResultValue>(
      ["writer", "room", space, "Room"].map((
        value,
        i,
      ) => [i, { kind: "text", value }]),
    ),
  );
  const result = await write(socket, home, 15699518, args);
  expect(result.minted).toHaveLength(1);
  const subject = Uint8Array.fromHex(space + result.minted[0].id);
  return deriveProtocolEventId(subject, "leave").toHex();
}

/** Links a new key and retains only the device and its public identifier. */
async function newDevice(seed: Bytes) {
  const disk = storage();
  const device = await link(disk, seed.slice());
  const statement = Uint8Array.fromBase64(JSON.parse(disk.writes[1]).chain[0]);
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
  async function probe(space: string) {
    await using session = await connect(server);
    const { socket } = session;
    await authenticateSocket(socket, { key, identity: server.identity });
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
    socket.send(encodeMessage(event));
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
  expect(await probe(target.space)).toEqual(await probe("00".repeat(32)));
}

/** Opens independent signed sessions and observes the target reply on the wire. */
async function attempt(
  targetServer: Deployment,
  homeServer: Deployment,
  target: Instance,
  home: Instance,
  device: DeviceIdentity,
  interrupt = false,
) {
  const principal = device.principal;
  await using destination = await connect(targetServer);
  expect(await open(destination.socket, targetServer.identity, device))
    .toMatchObject({ kind: "welcome", principal });
  await using directory = await connect(homeServer);
  expect(await open(directory.socket, homeServer.identity, device))
    .toMatchObject({ kind: "welcome", principal });
  const outcomes: EventOutcome[] = [];
  destination.socket.addEventListener("message", ({ data }) => {
    const reply = decodeServerMessage(new Uint8Array(data));
    if (reply.kind === "frame") {
      for (const outcome of reply.outcomes) outcomes.push(outcome);
      if (interrupt) directory.socket.close();
    }
  });
  const leave = () =>
    leaveRowSpace({ ...target, principal, socket: destination.socket }, {
      ...home,
      principal,
      socket: directory.socket,
    });
  if (interrupt) await expect(leave()).rejects.toThrow("Session closed");
  else {
    await leave();
    // A completed cleanup must make another leave a no-op.
    await leave();
  }
  expect(outcomes).toHaveLength(1);
  return outcomes[0];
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
        principal.did,
        { outsider: outsider.did },
      );
      const entry = new URL(
        "../../../patterns-row/system/home-protocols/",
        import.meta.url,
      );
      const out = join(dir, "personal");
      await run(join(build, "debug", "commonfabric-compiler"), [
        "--compile",
        fromFileUrl(new URL("main.tsx", entry)),
        "--check-lock",
        fromFileUrl(new URL("root.lock", entry)),
        "--out-dir",
        out,
      ]);
      const personal = await directory(
        out,
        principal.did,
        principal.did,
        { plan: join(out, "root.plan") },
      );
      const both = (visit: (a: Deployment, b: Deployment) => Promise<void>) =>
        room(server, (a) => personal(server, (b) => visit(a, b)));
      let target: Instance;
      let home: Installed;
      let first: EventOutcome;
      let firstDelegate: string;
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
        if (access === "everyone") await grant(admin.socket, target, owner);
        await grant(admin.socket, target, owner, principal.did);
        home = await installation(b, welcome.token);
        const expected = await record(user.socket, home, target.space);
        const { device, delegate } = await newDevice(seed);
        firstDelegate = delegate;
        const wrong = { ...target, instance: "00".repeat(32) };
        await expect(attempt(a, b, wrong, home, device)).rejects.toThrow(
          "Target instance unconfirmed",
        );
        first = await attempt(a, b, target, home, device, true);
        expect(first).toMatchObject({
          kind: "committed",
          clientEventId: expected,
        });
      });
      await both(async (a, b) => {
        const { device, delegate } = await newDevice(seed);
        expect(delegate).not.toBe(firstDelegate);
        if (access === "private") {
          await checkOutsider(a, outsider, target, first.clientEventId);
        }
        const retry = await attempt(a, b, target, home, device);
        if (access === "private") {
          expect(retry).toEqual({
            kind: "rejected",
            clientEventId: first.clientEventId,
            reason: { class: "not-found" },
          });
        } else {
          expect(retry).toEqual(first);
        }
        await using admin = await connect(a);
        await authenticateSocket(admin.socket, {
          key: owner,
          identity: a.identity,
        });
        await using user = await connect(b);
        await authenticateSocket(user.socket, {
          key: principal,
          identity: b.identity,
        });
        await grant(admin.socket, target, owner, principal.did);
        // The prior cleanup left Home empty. The new grant is already live.
        await expect(attempt(a, b, target, home, device)).rejects.toThrow(
          "Target absence unconfirmed",
        );
        const expected = await record(user.socket, home, target.space);
        const next = await attempt(a, b, target, home, device);
        expect(next).toMatchObject({
          kind: "committed",
          clientEventId: expected,
        });
        expect(next.clientEventId).not.toBe(first.clientEventId);
      });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  }

  it("recovers a private space leave on another device after both servers restart", () =>
    recoverLeave("private"));

  it("recovers a leave on another device after both native servers restart", () =>
    recoverLeave("everyone"));

  it("joins by fragment with a linked device and recovers three gestures across a required update", async () => {
    const owner = new SigningKey();
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const principal = new SigningKey(seed).did;
    await withDirectory(owner, principal, async (deployment, manifest) => {
      const url = await invite(deployment, owner);
      const disk = storage();
      const device = await link(disk, seed);
      let consumed: Bytes | undefined;
      let target: Target | undefined;
      await joinPage(url, disk, async (request) => {
        const { space } = parseAddressStrict(request.address);
        if (!space) throw new Error("Missing invitation space");
        expect(request.verb).toBe("redeem");
        const { secret } = request.arguments;
        consumed = secret;
        await using guest = await connect(deployment);
        const { socket } = guest;
        expect(await open(socket, deployment.identity, device)).toMatchObject({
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
      expect(consumed).toEqual(new Uint8Array(64));
      if (!target) throw new Error("Missing redeemed target");
      await reload(deployment, disk, target, manifest);
      expect(disk.writes.join("")).not.toContain(url.hash.slice(1));
    });
  });
});
