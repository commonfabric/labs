/** Drives the shell's join and build replacement paths against a native directory. */

import { expect } from "@std/expect";

import { DeviceIdentity, RowSession } from "@commonfabric/lib-shell/row";
import { parseAddressStrict } from "@commonfabric/row-client/address";
import {
  type Bytes,
  decodeResolution,
  decodeRows,
  decodeServerMessage,
  encodeMessage,
  encodeResolution,
  type EventMessage,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  addArguments,
  committed,
  receive,
} from "../../row-client/conformance/matrix.ts";
import {
  browserSupport,
  type buildManifest,
} from "../../row-client/src/boot/manifest.ts";
import {
  decodeDelegation,
  SigningKey,
} from "../../row-client/src/identity/mod.ts";
import { bootRowShell, type InvitationClient } from "../src/row/mod.ts";
import { installGlobals } from "./browser-globals.ts";
import { invite, withDirectory } from "./row-shell-directory.ts";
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

describe("row-shell-live", () => {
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
