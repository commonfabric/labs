import {
  committed as requireCommit,
  creationError,
  installed,
} from "../src/row/members.ts";
import { ActionRefused } from "../../client/src/driver/mod.ts";
import {
  boundWelcome,
  deviceKeys,
  recordStore,
  savedDevice,
} from "../../lib-shell/test/device.fixture.ts";
import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import {
  type Deployment,
  type DeviceConnection,
  DeviceIdentity,
  didFromDigest,
  DirectoryBusy,
  generateRecoveryPhrase,
  hostChannel,
  hostProofBytes,
  RowDisconnected,
  type RowDriver,
  RowSession,
  RowUnavailable,
  ServerUnavailable,
  spaceDigest,
  whenAvailable,
} from "@commonfabric/lib-shell/row";
import { interaction, type SignedDescription } from "@commonfabric/client";
import { binaryRecords } from "@commonfabric/client/host";
import {
  type Bytes,
  coseToBeSigned,
  decodeControl,
  decodeResolution,
  type Described,
  encodeControl,
  encodeMessage,
  encodeResolution,
  type EndSession,
  invitationKey,
  joseToBeSigned,
  jws,
  readSpaceArguments,
  spaceVerbs,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { bindSigningSocket } from "../../client/src/host/transport.ts";
import {
  decodeDelegation,
  descriptionStatement,
  DeviceKey,
  parseDid,
  SigningKey,
  verifyChain,
  verifySignature,
  welcomeStatement,
} from "../../client/src/identity/mod.ts";
import {
  identityConnections,
  matchesDelegation,
  openingAddress,
  openingSpace,
  sendRowAction,
  spaceActFor,
  startRowShell,
} from "../src/row/entry.ts";
import { consumeDeviceLinkFragment } from "../src/lib/device-link.ts";
import { hasPendingInvitation } from "../src/row/join-link.ts";
import { openExternalUrl } from "../src/row/location.ts";
import {
  bootRowShell,
  choosesToForget,
  consumeRowJoin,
  type InvitationClient,
  joinRowSpace,
  pageParameters,
  readLocation,
  resumeRun,
  rowLocation,
  showLocation,
  showUnconfirmed,
  startSession,
} from "../src/row/mod.ts";
import {
  describeRunnable,
  empty,
  type LoadingNotice,
  registrationStatus,
  reservedInstance,
  resolveOpening,
  whenRunnable,
  whileLoading,
} from "../src/row/panels.ts";
import { previewExport } from "../src/row/pattern-history.ts";
import { appearanceControl } from "../src/row/theme.ts";
import { proposalEvent } from "../src/row/proposals.ts";
import { openWithNotice } from "../src/row/busy.ts";
import {
  deviceLogin,
  openEnrolledConnection,
  promptRoot,
} from "../src/row/sign-in.ts";
import { installGlobals } from "./browser-globals.ts";

const space = "did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL";
const address = "cf://server.invalid/" + space + "/~space";
const origin = "https://host.invalid";
const invitationId = "05".repeat(16);
const link = "https://shell.invalid/join?address=" +
  encodeURIComponent(address) + "&invite=" + invitationId;
const secret = new Uint8Array(24).fill(0xab);
const fragment = secret.toBase64({ alphabet: "base64url", omitPadding: true });

/** A browser control with independent trusted and synthetic click paths. */
class Control {
  textContent = "";
  className = "";
  open = false;
  style = {};
  children: Control[] = [];
  parentNode?: Control;
  disabled = false;
  onclick?: (e: { isTrusted: boolean }) => void;
  onclose?: () => void;

  append(...children: Control[]) {
    for (const child of children) {
      child.parentNode = this;
      this.children.push(child);
    }
  }

  replaceChildren(...children: Control[]) {
    for (const child of this.children) child.parentNode = undefined;
    this.children = [];
    this.append(...children);
  }

  showModal() {
    this.open = true;
  }

  close() {
    this.open = false;
    this.onclose?.();
  }

  remove() {
    const parent = this.parentNode;
    if (parent) parent.children = parent.children.filter((c) => c !== this);
    this.parentNode = undefined;
  }

  setAttribute() {}
  addEventListener() {}

  querySelector() {
    return null;
  }

  get isConnected() {
    return this.parentNode !== undefined;
  }
}

/** A control of a dialog that asks for the person's key. */
class DialogControl extends Control {
  value = "";
  files: File[] = [];
  onchange?: () => Promise<void>;
  prepend() {}
  focus() {}
  closest() {
    return this;
  }
}

/** Finds a button of the join page by its label. */
function joinButton(body: Control, label: string) {
  return body.children.find((control) => control.textContent === label)!;
}

/** What a page says that needs more of a document than `browser()` has. */
const undrawable = "document.createElementNS is not a function";

/** Installs a top-level shell document and a single replaceable history entry. */
function browser(
  href = "https://shell.invalid/",
  session = new Map<string, string>(),
) {
  const body = new Control();
  const location = new URL(href);
  const entries = [location.href];
  const writes: unknown[] = [];
  const requests: unknown[] = [];
  const logs: unknown[] = [];
  const shown = Promise.withResolvers<Control>();
  const activation = { isActive: true };
  const view = {
    navigator: { userActivation: activation },
    addEventListener() {},
    removeEventListener() {},
  };
  const observe = class {
    observe(dialog: Control) {
      shown.resolve(dialog);
    }
    disconnect() {}
    takeRecords() {
      return [];
    }
  };
  let state: unknown = null;
  const restore = installGlobals({
    self: view,
    top: view,
    location,
    MutationObserver: observe,
    navigator: view.navigator,
    document: {
      body,
      head: new Control(),
      documentElement: { style: { removeProperty() {} } },
      getElementById: () => null,
      hasFocus: () => true,
      createElement: () => new Control(),
      defaultView: view,
      addEventListener() {},
      removeEventListener() {},
    },
    history: {
      get state() {
        return state;
      },
      replaceState(next: unknown, _title: string, url = location.href) {
        state = next;
        writes.push(next, url);
        location.href = url;
        entries[0] = location.href;
      },
    },
    localStorage: { setItem: (...args: unknown[]) => writes.push(args) },
    sessionStorage: {
      getItem: (key: string) => session.get(key) ?? null,
      setItem: (key: string, value: string) => session.set(key, value),
      removeItem: (key: string) => session.delete(key),
    },
    console: {
      log: (...args: unknown[]) => logs.push(args),
      error: (...args: unknown[]) => logs.push(args),
      warn: (...args: unknown[]) => logs.push(args),
    },
    fetch: (...args: unknown[]) => requests.push(args),
    WebSocket: class {
      static readonly OPEN = 1;
      constructor(...args: unknown[]) {
        requests.push(args);
      }
    },
  });
  return {
    body,
    location,
    entries,
    writes,
    session,
    requests,
    logs,
    activation,
    shown: shown.promise,
    [Symbol.dispose]: restore,
  };
}

/**
 * Opens a page for a signed-in device on a server that ends the page's
 * connections one after the other, without a message for `"cut"`. It admits a
 * session for `"open"`, and the test ends that one through `sockets`.
 * `opening` resolves when the page has started, and `step()` runs the next
 * timer. `opened` holds the time at which each connection opened, from the
 * start of the page, `ended` counts the ones that have closed, and
 * `discoveries` counts the requests for the server's description.
 */
async function endedPage(
  ends: readonly (
    | Extract<EndSession, { kind: "refused" }>
    | "cut"
    | "open"
  )[],
) {
  const time = new FakeTime();
  const key = new SigningKey();
  const root = new SigningKey();
  const storage = { getItem: () => null, removeItem() {}, setItem() {} };
  await DeviceIdentity.link(
    storage,
    () => Promise.resolve(root),
    key.did,
    BigInt(Date.now() + 30 * 86_400_000),
    () => Promise.resolve(),
  );
  const stored = await binaryRecords(storage).readAll(deviceKeys);
  const url = "https://shell.invalid/" + new SigningKey().did;
  const page = browser(url);
  const description = {
    identity: key.did,
    requires: ["base"],
    socket: "/socket",
  };
  const signature = key.sign(
    joseToBeSigned(descriptionStatement("shell.invalid", description)),
  );
  const body = JSON.stringify({
    ...description,
    ...jws(signature, key.publicKey),
  });
  const start = Date.now();
  const opened: number[] = [];
  let discoveries = 0;
  let ended = 0;
  const sockets: Socket[] = [];
  const principal = didFromDigest(parseDid(root.did)!);
  const nonce = new Uint8Array(16);
  class Socket extends EventTarget {
    static readonly CONNECTING = 0;
    static readonly OPEN = 1;
    static readonly CLOSING = 2;
    static readonly CLOSED = 3;
    readyState = Socket.OPEN;
    bufferedAmount = 0;
    /** Whether the page has opened its session. */
    opened = false;
    readonly #end = ends[opened.length];
    constructor(readonly url: string) {
      super();
      opened.push(Date.now() - start);
      sockets.push(this);
      setTimeout(() => {
        if (this.#end === "cut") return this.close();
        this.deliver(
          this.#end === "open"
            ? {
              kind: "challenge",
              identity: key.did,
              nonce,
              time: BigInt(Date.now()),
              offers: ["base"],
              requires: [],
            }
            : this.#end,
        );
      });
    }
    deliver(message: Parameters<typeof encodeControl>[0]) {
      this.dispatchEvent(
        new MessageEvent("message", {
          data: encodeControl(message).slice().buffer,
        }),
      );
    }
    send(bytes: Bytes) {
      if (this.opened) return;
      this.opened = true;
      const open = decodeControl(bytes);
      if (open.kind !== "open") throw new Error("Expected open");
      this.deliver(boundWelcome(
        {
          kind: "welcome",
          principal,
          expires: BigInt(Date.now() + 3_600_000),
          renewalNonce: nonce,
          retryWindowMs: 1n,
          limits: { message: 65536, window: 1, eventsPerSecond: 1 },
          token: new Uint8Array(32),
          serverKey: key.publicKey,
          serverSignature: key.signCoseSign1(
            welcomeStatement(open.clientNonce, principal),
          ),
        },
        key.did,
        nonce,
        open,
      ));
    }
    close() {
      if (this.readyState === Socket.CLOSED) return;
      this.readyState = Socket.CLOSED;
      ended++;
      this.dispatchEvent(new CloseEvent("close"));
    }
  }
  const restore = installGlobals({
    // A page in a frame adds no listener for its fragment, which would outlive
    // the test.
    self: {},
    document: {
      ...document,
      querySelector: (selector: string) =>
        selector === "body > .row-interruption" &&
          page.body.children.find((c) => c.className === "row-interruption") ||
        null,
    },
    indexedDB: recordStore(new Map(deviceKeys.map((k, i) => [k, stored[i]]))),
    localStorage: storage,
    fetch: () => {
      discoveries++;
      return Promise.resolve(new Response(body));
    },
    WebSocket: Socket,
  });
  const opening = startRowShell(
    url,
    { worker: "/worker.js", wasm: "/core.wasm" },
    { kind: "absent" },
    {
      body,
      origin: page.location.origin,
      date: Date.now(),
      received: performance.now(),
    },
  );
  return {
    opening,
    opened,
    sockets,
    get ended() {
      return ended;
    },
    get discoveries() {
      return discoveries;
    },
    text: () => page.body.children.map((node) => node.textContent),
    step: () => time.nextAsync(),
    runMicrotasks: () => time.runMicrotasks(),
    [Symbol.dispose]() {
      globalThis.dispatchEvent(new Event("pagehide"));
      restore();
      page[Symbol.dispose]();
      time.restore();
    },
  };
}

/** The deployment that `linked` links a device to. */
const deployment = new SigningKey();

/** Links the shell and exposes only the authenticator prompt count and public records. */
async function linked(now = () => BigInt(Date.now())) {
  const root = new SigningKey(new Uint8Array(32).fill(67));
  let prompts = 0;
  const storage = { getItem: () => null, removeItem: () => {} };
  const records: Bytes[] = [];
  const prompt = () => {
    prompts++;
    return Promise.resolve(root);
  };
  const record = (_verb: string, statement: Bytes) => {
    records.push(statement);
    return Promise.resolve();
  };
  const expires = now() + 60_000n;
  const device = await DeviceIdentity.link(
    storage,
    prompt,
    deployment.did,
    expires,
    record,
    now,
  );
  return {
    device,
    prompt,
    record,
    expires,
    records,
    get prompts() {
      return prompts;
    },
    key: DeviceKey.restore((await savedDevice(storage)).deviceKey),
  };
}

/** A directory lease with a fixed reserved instance and observable signed requests. */
function directory(identity: Awaited<ReturnType<typeof linked>>) {
  const { key } = identity;
  const owner = new SigningKey();
  const digest = parseDid(owner.did)!;
  const instance = new Uint8Array(32).fill(3);
  const planHash = new Uint8Array(32).fill(4);
  const binding = { sessionSlot: 0, sessionAnchor: new Uint8Array(32).fill(5) };
  const empty = new Uint8Array();
  let seq = 0n;
  const signed = Promise.withResolvers<
    ReturnType<typeof interaction.decodeSigned>
  >();
  function deliver(bytes: Bytes) {
    socket.onmessage!(new MessageEvent("message", { data: bytes.buffer }));
  }
  const socket = Object.assign(new EventTarget(), {
    url: "ws://localhost",
    readyState: WebSocket.OPEN,
    send(bytes: Bytes) {
      if (bytes[5] === 20) {
        const request = decodeResolution(bytes);
        if (request.kind !== "resolve") throw new Error("Expected resolve");
        deliver(encodeResolution({
          kind: "resolved",
          requestId: request.requestId,
          seq: ++seq,
          result: {
            kind: "found",
            space: digest.toHex(),
            entity: instance.toHex(),
            canonical: request.address,
            target: {
              kind: "instance",
              lineage: planHash.toHex(),
              plan: planHash.toHex(),
            },
          },
        }));
        return;
      }
      const event = interaction.decodeSigned(bytes);
      if (event.kind !== "event") throw new Error("Expected signed event");
      signed.resolve(event);
      deliver(
        encodeMessage({
          kind: "frame",
          seq: ++seq,
          plans: empty,
          labels: empty,
          identifiers: empty,
          deltas: [],
          outcomes: [{
            kind: "undisclosed",
            generation: 1n,
            clientEventId: event.clientEventId.toHex(),
          }],
        }),
      );
    },
  }) as WebSocket;
  bindSigningSocket(
    socket,
    {
      kind: "welcome",
      principal: identity.device.principal,
      session: 7,
      expires: 60000n,
      renewalNonce: new Uint8Array(16),
      retryWindowMs: 100n,
      token: empty,
      limits: { message: 65536, window: 50, eventsPerSecond: 1 },
      serverSignature: empty,
    },
    binding,
    key,
  );
  const driver = identity.device.driver(socket, owner.did);
  expect(driver.principal).toBe(identity.device.principal);
  expect(driver.session).toBe(0);
  driver.bindSpaceKey(owner.publicKey);
  const target = {
    digest: interaction.spaceDigest(owner.publicKey),
    instance,
    planHash,
  };
  return {
    driver,
    socket,
    space: digest.toHex(),
    instance: instance.toHex(),
    planHash: planHash.toHex(),
    async signed() {
      const event = await signed.promise;
      if (event.kind !== "event") throw new Error("Expected event");
      expect(interaction.verify(event, binding, key.publicKey, target)).toBe(
        true,
      );
      expect(
        interaction.verify(
          { ...event, createdAtMs: event.createdAtMs + 1n },
          binding,
          key.publicKey,
          target,
        ),
      ).toBe(false);
      return event;
    },
  };
}

/** Records argument copies at the transport boundary before the shell clears them. */
function invitations() {
  const wire: unknown[] = [];
  const buffers: Bytes[] = [];
  const terms = {
    note: "Welcome",
    role: "reader",
    issuer: space,
    expires: 1234n,
    rootLineage: "abcd",
  };
  const client: InvitationClient = {
    preview(request) {
      buffers.push(request.arguments.secret);
      wire.push(structuredClone(request));
      return Promise.resolve(terms);
    },
    join(request) {
      buffers.push(request.arguments.secret);
      wire.push(structuredClone(request));
      return Promise.resolve();
    },
  };
  return { wire, buffers, terms, client };
}

/** The event of a page that the browser keeps or, unless `persisted`, ends. */
function pageEvent(type: "pagehide" | "pageshow", persisted = true) {
  return Object.assign(new Event(type), { persisted });
}

describe("resumeRun()", () => {
  const instance = "12".repeat(32);
  const membershipId = "34".repeat(16);
  const run = {
    kind: "leave",
    did: space,
    instance,
    invitationId: "",
    needsSecret: false,
    membershipId,
    id: "23".repeat(32),
  } as const;

  /** A person who has asked to leave a space that Home still lists. */
  function leaving(leaves: boolean, instanceOfSpace = instance) {
    let runs = [run];
    let saved = [{ did: space, name: "Garden", membershipId, role: "writer" }];
    let member = true;
    const sent: number[] = [];
    const outcome = (clientEventId: string) => ({
      kind: "committed",
      generation: 0n,
      clientEventId,
      minted: [],
      positions: { space: 1n },
      result: { kind: "withheld" },
    } as const);
    const unexpected = () => {
      throw new Error("Unexpected join");
    };
    return {
      sent,
      home: {
        principal: "guest",
        pending: () => Promise.resolve(runs),
        spaces: () => Promise.resolve(saved),
        join: unexpected,
        record: unexpected,
        remove(_run: unknown, clientEventId: string) {
          runs = [];
          saved = [];
          return Promise.resolve(outcome(clientEventId));
        },
      },
      target: {
        principal: "guest",
        did: space,
        instance: instanceOfSpace,
        me: () =>
          Promise.resolve(
            member ? { membershipId, role: "writer" } : undefined,
          ),
        send(handler: number, _args: Uint8Array, clientEventId: string) {
          sent.push(handler);
          member = !leaves;
          return Promise.resolve(outcome(clientEventId));
        },
      },
    };
  }

  it("removes a space from Home once the person is no longer a member", async () => {
    const { home, target, sent } = leaving(true);
    expect(await resumeRun(home, target, run.id)).toBe("complete");
    expect(sent).toEqual([spaceVerbs.leave]);
    expect(await home.spaces()).toEqual([]);
    // A run that has finished sends nothing more.
    expect(await resumeRun(home, target, run.id)).toBe("complete");
    expect(sent).toHaveLength(1);
  });

  it("keeps a space in Home while the person is still a member", async () => {
    const { home, target } = leaving(false);
    await expect(resumeRun(home, target, run.id)).rejects.toThrow(
      "Leave unconfirmed (committed)",
    );
    expect(await home.pending()).toEqual([run]);
    expect(await home.spaces()).toHaveLength(1);
  });

  it("sends nothing to another instance than the one the person left", async () => {
    const { home, target, sent } = leaving(true, "45".repeat(32));
    await expect(resumeRun(home, target, run.id)).rejects.toThrow(
      "Target instance unconfirmed",
    );
    expect(sent).toEqual([]);
    expect(await home.spaces()).toHaveLength(1);
  });
});

describe("Space operations", () => {
  it("tells an unanswered operation from a refusal and a server fault", () => {
    expect(() => requireCommit({ kind: "fault", generation: 1n })).toThrow(
      "wrong on this server",
    );
    expect(() => requireCommit({ kind: "plan-changed", generation: 1n }))
      .toThrow("changed at the same time");
    expect(() =>
      requireCommit({ kind: "busy", clientEventId: "ab", retryAfterMs: 10 })
    ).toThrow("cannot be reached");
    expect(() =>
      requireCommit({
        kind: "refused",
        generation: 1n,
        reason: { class: "handler", detail: "Enter a title" },
      })
    ).toThrow("Enter a title");
    expect(creationError("busy").message).toContain("cannot be reached");
    expect(creationError("refused").message).toContain("declined to create");
  });

  it("reports what prevented a pattern update", () => {
    expect(() => installed({ kind: "rejected", diagnostics: [] })).toThrow(
      "compiled",
    );
    expect(() =>
      installed({
        kind: "mismatch",
        expectedPlanHash: "a",
        planHash: "b",
        compilerVersion: "test",
      })
    ).toThrow("differs");
    expect(() => installed({ kind: "busy", retryAfterMs: 5 })).toThrow(
      "cannot be reached",
    );
    expect(() => installed({ kind: "fault" })).toThrow("wrong on this server");
    expect(() => installed({ kind: "refused" })).toThrow(
      "declined this pattern update",
    );
  });
});

describe("joinRowSpace()", () => {
  const principal = "guest";
  const instance = "12".repeat(32);
  const pending = {
    kind: "join",
    did: space,
    instance,
    invitationId,
    needsSecret: true,
    membershipId: "",
    id: "23".repeat(32),
  } as const;

  const member = { membershipId: "34".repeat(16), role: "writer" };

  function committed(clientEventId: string) {
    return {
      kind: "committed",
      generation: 0n,
      clientEventId,
      minted: [],
      positions: { space: 1n },
      result: { kind: "withheld" },
    } as const;
  }

  /** Home starts with one interrupted join and no recorded membership. */
  function interruptedJoin() {
    type Directory = Parameters<typeof joinRowSpace>[1];
    const runs: Awaited<ReturnType<Directory["pending"]>> = [pending];
    const saved: Awaited<ReturnType<Directory["spaces"]>> = [];
    const directory: Directory = {
      principal,
      pending: () => Promise.resolve(runs),
      spaces: () => Promise.resolve(saved),
      join(did, instance, invitationId, needsSecret) {
        const id = "56".repeat(32);
        runs.push({
          kind: "join",
          did,
          instance,
          invitationId,
          needsSecret,
          membershipId: "",
          id,
        });
        return Promise.resolve(id);
      },
      remove() {
        throw new Error("Unexpected removal");
      },
      record(run, entry, clientEventId) {
        const index = runs.findIndex((item) => item.id === run.id);
        if (index < 0) throw new Error("Missing join");
        runs.splice(index, 1);
        saved.push({ did: run.did, name: "", ...entry });
        return Promise.resolve(committed(clientEventId));
      },
    };
    return directory;
  }

  it("records an existing membership using the pending instance without redeeming again", async () => {
    const home = interruptedJoin();
    const result = await joinRowSpace(
      {
        did: space,
        open(route) {
          expect(route).toBe(instance);
          return Promise.resolve({
            principal,
            did: space,
            instance,
            me: () => Promise.resolve(member),
            send() {
              throw new Error("Already redeemed");
            },
          });
        },
      },
      home,
      invitationId,
      secret,
    );
    expect(result).toBe("complete");
    expect(await home.pending()).toEqual([]);
    expect(await home.spaces()).toEqual([{ did: space, name: "", ...member }]);
  });

  it("leaves a different invitation pending when a fresh preview fails", async () => {
    const home = interruptedJoin();
    await expect(joinRowSpace(
      {
        did: space,
        open(route) {
          expect(route).toBeUndefined();
          throw new Error("Invitation unavailable");
        },
      },
      home,
      "67".repeat(16),
      secret,
    )).rejects.toThrow("Invitation unavailable");
    expect(await home.pending()).toEqual([pending]);
  });

  it("redeems an explicit instance separately when Home names a different one", async () => {
    const home = interruptedJoin();
    const explicit = "45".repeat(32);
    let redeemed = false;
    await joinRowSpace(
      {
        did: space,
        instance: explicit,
        open(route) {
          expect(route).toBe(explicit);
          return Promise.resolve({
            principal,
            did: space,
            instance: explicit,
            me: () => Promise.resolve(redeemed ? member : undefined),
            send(handler, args, eventId) {
              expect(handler).toBe(spaceVerbs.redeem);
              expect(args).toEqual(
                invitationKey(Uint8Array.fromHex(invitationId), secret),
              );
              redeemed = true;
              return Promise.resolve(committed(eventId));
            },
          });
        },
      },
      home,
      invitationId,
      secret,
    );
    expect(await home.pending()).toEqual([pending]);
    expect(await home.spaces()).toEqual([{ did: space, name: "", ...member }]);
  });
});

describe("matchesDelegation()", () => {
  const pending = Uint8Array.of(1, 2, 3);
  const stored = { kind: "bytes", value: pending.slice() } as const;
  const active = { kind: "bool", value: false } as const;

  it("accepts only the exact signed statement", () => {
    expect(matchesDelegation(pending, stored, active)).toBe(true);
    expect(matchesDelegation(Uint8Array.of(1, 2, 4), stored, active)).toBe(
      false,
    );
    expect(matchesDelegation(pending.slice(0, 2), stored, active)).toBe(false);
    expect(matchesDelegation(pending, undefined, active)).toBe(false);
  });

  it("requires a visible negative revocation flag", () => {
    expect(matchesDelegation(pending, stored, { kind: "bool", value: true }))
      .toBe(false);
    expect(matchesDelegation(pending, stored, undefined)).toBe(false);
  });
});

describe("previewExport()", () => {
  const terminal = {
    kind: "view",
    name: "[UI.terminal]",
    id: 1,
    parameters: [],
    effects: [],
    requirements: [],
    work: {
      rowsReturned: true,
      changesSinceRead: false,
      relationsScanned: [],
      referenceHops: 0,
      otherSpaces: 0,
      firstResultRoundTrips: 1,
    },
    rows: { kind: "record", fields: [] },
  } as const;
  const api: Described = {
    kind: "described",
    requestId: 1,
    seq: 1n,
    lineage: "page",
    planHash: "hash",
    exports: [terminal, { ...terminal, id: 2, name: "[UI.swiftUI]" }],
  };

  it("leaves the browser history preview empty for other targets", () => {
    expect(previewExport(api)).toBeUndefined();
  });

  it("prefers a view to an output even when presentations come first", () => {
    const data = {
      ...terminal,
      kind: "output",
      name: "terminal",
      id: 3,
    } as const;
    const list = { ...terminal, name: "entries", id: 4 };
    const exports = [...api.exports, data];
    expect(previewExport({ ...api, exports })).toBe(data);
    expect(previewExport({ ...api, exports: [...exports, list] })).toBe(list);
  });
});

describe("resolveOpening()", () => {
  it("shows one notice until the space answers, then removes it", async () => {
    using _browser = browser();
    const panel = new Control();
    new Control().append(panel);
    const asked: string[] = [];
    const notices: string[][] = [];
    const driver = {
      resolve(address: string): ReturnType<RowDriver["resolve"]> {
        asked.push(address);
        if (asked.length < 3) {
          return Promise.resolve({ kind: "unavailable", retryAfterMs: 10 });
        }
        return Promise.resolve({ kind: "notFound" });
      },
    };
    const answer = await resolveOpening(
      panel as unknown as HTMLElement,
      driver,
      "page",
      () => notices.push(panel.children.map((line) => line.textContent)),
      0,
    );
    expect(answer.kind).toBe("notFound");
    expect(asked).toEqual(["page", "page", "page"]);
    expect(notices).toEqual([[
      "This page is not available right now",
      "The server cannot open its space. The page opens when it can.",
    ]]);
    expect(panel.children).toEqual([]);
  });

  it("stops retrying when the page has closed", async () => {
    using _browser = browser();
    const panel = new Control();
    const opening = resolveOpening(
      panel as unknown as HTMLElement,
      {
        resolve: () =>
          Promise.resolve({ kind: "unavailable", retryAfterMs: 10 }),
      },
      "page",
      undefined,
      0,
    );
    await expect(opening).rejects.toThrow("Server unavailable");
    expect(panel.children).toEqual([]);
  });
});

describe("describeRunnable()", () => {
  it("preserves the same message for a missing or private page", async () => {
    using _browser = browser();
    const panel = new Control();
    const message = "This page does not exist, or you cannot open it.";
    await expect(describeRunnable(
      panel as unknown as HTMLElement,
      { describe: () => Promise.reject(new RowUnavailable(message)) },
      "page",
    )).rejects.toThrow(message);
    expect(panel.children).toEqual([]);
  });

  it("says so only for an instance that the server cannot run", async () => {
    using _browser = browser();
    const panel = new Control();
    const describe = (error: Error) =>
      describeRunnable(
        panel as unknown as HTMLElement,
        { describe: () => Promise.reject(error) },
        "page",
      );
    await expect(describe(new RowUnavailable("Request refused"))).rejects
      .toThrow("Request refused");
    expect(panel.children).toEqual([]);
    const stopped = new RowUnavailable("Request refused", "unavailable");
    expect(await describe(stopped)).toBeUndefined();
    expect(panel.children.map((line) => line.textContent)).toEqual([
      "This page is not available right now",
      "The server cannot run it. Its data has not changed.",
    ]);
  });
});

describe("empty()", () => {
  it("offers to set the root only where the space lists its patterns", async () => {
    using _browser = browser();
    const row = (field: number, id: number) => {
      const value = { kind: "bytes", value: new Uint8Array(32).fill(id) };
      return { kind: "update", fields: new Map([[field, { value }]]) };
    };
    const offered = async (exports: { name: string }[]) => {
      const panel = new Control();
      // The space's root pattern is 7. It also has the pattern 8.
      const driver = {
        describe: () => Promise.resolve({ exports }),
        read: (view: number) =>
          Promise.resolve({
            edits: view === 2 ? [row(2, 7)] : [row(1, 8), row(1, 7)],
          }),
      };
      await empty(
        panel as unknown as HTMLElement,
        driver as unknown as Parameters<typeof empty>[1],
        "space",
      );
      return panel.children.map((line) => line.textContent)
        .filter((text) => text.startsWith("Set root"));
    };
    expect(await offered([])).toEqual([]);
    expect(await offered([{ name: "lineages" }])).toEqual([
      "Set root " + "07".repeat(32),
    ]);
  });

  it("sets the installed pattern as root and opens the space again", async () => {
    using page = browser();
    let opened = 0;
    Object.assign(page.location, { reload: () => opened++ });
    const lineage = { kind: "bytes", value: new Uint8Array(32).fill(7) };
    const calls: { verb: number; fields: Map<number, unknown> }[] = [];
    const outcomes = [{
      kind: "refused",
      reason: { class: "role", case: "owner" },
    }, { kind: "committed" }];
    const driver = {
      describe: () => Promise.resolve({ exports: [{ name: "lineages" }] }),
      read: (view: number) =>
        Promise.resolve({
          edits: [{
            kind: "update",
            fields: new Map([[view === 2 ? 2 : 1, { value: lineage }]]),
          }],
        }),
      call: (verb: number, args: Bytes) => {
        calls.push({ verb, fields: readSpaceArguments(args) });
        return Promise.resolve(outcomes.shift());
      },
    };
    const panel = new Control();
    await empty(
      panel as unknown as HTMLElement,
      driver as unknown as Parameters<typeof empty>[1],
      "space",
    );
    const [button, status] = panel.children.slice(-2);
    await button.onclick!({ isTrusted: true });
    expect(status.textContent).toBe("Only an owner of this space can do this.");
    expect(opened).toBe(0);
    await button.onclick!({ isTrusted: true });
    expect(status.textContent).toBe("");
    expect(opened).toBe(1);
    expect(calls.map(({ verb }) => verb)).toEqual([
      spaceVerbs.instantiate,
      spaceVerbs.instantiate,
    ]);
    // The new instance becomes the root of the space.
    expect(calls[1].fields.get(1)).toEqual(lineage);
    expect(calls[1].fields.get(3)).toEqual({ kind: "bool", value: true });
  });
});

describe("appearanceControl()", () => {
  it("applies and saves a choice, and follows the device again on System", () => {
    const saved = new Map([["cf-theme-preference", "dark"]]);
    const told: string[] = [];
    let blocked = false;
    const store = (write: () => void) => {
      if (blocked) throw new Error("Storage is blocked");
      write();
    };
    const root = { dataset: { theme: "dark" } as { theme?: string } };
    const restore = installGlobals({
      localStorage: {
        setItem: (key: string, value: string) =>
          store(() => saved.set(key, value)),
        removeItem: (key: string) => store(() => saved.delete(key)),
      },
      document: {
        documentElement: root,
        createElement: () => {
          const children: unknown[] = [];
          return { children, append: (node: unknown) => children.push(node) };
        },
        dispatchEvent: (event: CustomEvent) => told.push(event.detail),
      },
    });
    try {
      const select = appearanceControl().children[0] as HTMLSelectElement;
      const choose = (value: string) => {
        select.value = value;
        select.onchange!(new Event("change"));
      };
      expect(select.value).toBe("dark");
      choose("light");
      expect(root.dataset.theme).toBe("light");
      expect([...saved.values()]).toEqual(["light"]);
      choose("auto");
      expect(root.dataset).toEqual({});
      expect([...saved]).toEqual([]);
      // Without storage a choice still applies to this page.
      blocked = true;
      choose("dark");
      expect(root.dataset.theme).toBe("dark");
      expect(told).toEqual(["light", "auto", "dark"]);
    } finally {
      restore();
    }
  });
});

describe("LoadingNotice", () => {
  /** An empty page whose status lines the test can read. */
  function emptyPage() {
    const lines = new Set<{ textContent: string; role?: string }>();
    let changed = () => {};
    const restore = installGlobals({
      document: {
        createElement: () => {
          const line = {
            textContent: "",
            role: "",
            setAttribute(name: "role", value: string) {
              line[name] = value;
            },
            remove: () => lines.delete(line),
          };
          return line;
        },
      },
      MutationObserver: class {
        constructor(callback: () => void) {
          changed = callback;
        }
        observe() {}
        disconnect() {
          changed = () => {};
        }
      },
    });
    const app = {
      textContent: "",
      after: (line: { textContent: string }) => lines.add(line),
      querySelector: () => null,
    };
    return {
      app: app as unknown as HTMLElement,
      addTheme: () => changed(),
      draw() {
        app.textContent = "Three plants";
        changed();
      },
      status: () =>
        [...lines].map(({ role, textContent }) => role + ": " + textContent),
      [Symbol.dispose]: restore,
    };
  }

  /** Opens a page, runs `during` while it opens, and then ends opening it. */
  const opening = (
    app: HTMLElement,
    during: (notice: LoadingNotice) => void,
  ) =>
    whileLoading(async (notice) => {
      notice.show(app);
      await during(notice);
    });

  it("says that a page is loading until its first content", async () => {
    using time = new FakeTime();
    using page = emptyPage();
    await opening(page.app, () => {
      time.tick(499);
      expect(page.status()).toEqual(["status: "]);
      time.tick(1);
      expect(page.status()).toEqual(["status: Loading…"]);
      page.draw();
      expect(page.status()).toEqual([]);
    });
  });

  it("says nothing on a page that shows its content at once", async () => {
    using time = new FakeTime();
    using page = emptyPage();
    await opening(page.app, () => {
      page.draw();
      time.tick(1000);
      expect(page.status()).toEqual([]);
    });
  });

  it("stays while the mounted pattern has drawn nothing", async () => {
    using time = new FakeTime();
    using page = emptyPage();
    await opening(page.app, (notice) => {
      page.addTheme();
      notice.keepUntil(new Promise(() => {}));
    });
    time.tick(500);
    expect(page.status()).toEqual(["status: Loading…"]);
    page.draw();
    expect(page.status()).toEqual([]);
  });

  it("goes away when a pattern settles without content or closes", async () => {
    using _time = new FakeTime();
    using page = emptyPage();
    for (const fails of [false, true]) {
      const settled = Promise.withResolvers<void>();
      await opening(page.app, (notice) => notice.keepUntil(settled.promise));
      expect(page.status()).toHaveLength(1);
      if (fails) settled.reject(new Error());
      else settled.resolve();
      await settled.promise.catch(() => {});
      await Promise.resolve();
      expect(page.status()).toEqual([]);
    }
  });

  it("goes away when opening the page ends without content or fails", async () => {
    using time = new FakeTime();
    using page = emptyPage();
    await opening(page.app, () => {
      time.tick(500);
      expect(page.status()).toHaveLength(1);
    });
    expect(page.status()).toEqual([]);
    const failed = opening(page.app, () => {
      throw new Error("No connection");
    });
    await expect(failed).rejects.toThrow("No connection");
    time.tick(1000);
    expect(page.status()).toEqual([]);
  });
});

describe("whenRunnable()", () => {
  const stopped = new RowUnavailable("Request refused", "unavailable");

  /** Returns the next result for each call. */
  function server(answers: (Error | Described)[]) {
    const describe = () => {
      const answer = answers.shift()!;
      return answer instanceof Error
        ? Promise.reject(answer)
        : Promise.resolve(answer);
    };
    return { answers, describe };
  }

  it("reopens the page once the server runs the plan", async () => {
    using time = new FakeTime();
    const closed = new RowDisconnected("closed");
    const asked = server([stopped, closed, {} as Described]);
    let reopened = 0;
    const done = whenRunnable(
      asked,
      "page",
      { isConnected: true },
      () => reopened++,
    );
    await time.tickAsync(2_000);
    await time.tickAsync(4_000);
    expect([asked.answers.length, reopened]).toEqual([1, 0]);
    await time.tickAsync(8_000);
    await done;
    expect(reopened).toBe(1);
  });

  it("resolves the address again when the instance is gone", async () => {
    using time = new FakeTime();
    const asked = server([new RowUnavailable("Request refused")]);
    let reopened = false;
    const done = whenRunnable(asked, "page", { isConnected: true }, () => {
      reopened = true;
    });
    await time.tickAsync(2_000);
    await done;
    expect(reopened).toBe(true);
  });

  it("stops when the message has left the page", async () => {
    using time = new FakeTime();
    const asked = server([stopped]);
    const message = { isConnected: true };
    const done = whenRunnable(asked, "page", message, () => {
      throw new Error("reopened");
    });
    await time.tickAsync(2_000);
    message.isConnected = false;
    await time.tickAsync(4_000);
    await done;
    expect(asked.answers).toEqual([]);
  });
});

describe("registrationStatus()", () => {
  it("reports a background rejection before the panel is ready and skips Home", async () => {
    const recording = Promise.withResolvers<boolean>();
    const status = registrationStatus(recording.promise);
    recording.reject(new Error("Enrollment refused"));
    expect(await status).toEqual({
      ready: false,
      notice: "Device registration failed. Reload to try again.",
    });
  });

  it("does not ask for a reload when the connection ended, and skips Home", async () => {
    const connection = (readyState: number) => ({
      socket: { readyState } as WebSocket,
    });
    // The page can have its next connection before the registration fails.
    for (const next of [WebSocket.CLOSED, WebSocket.OPEN]) {
      const recording = Promise.withResolvers<boolean>();
      let current = connection(WebSocket.OPEN);
      const status = registrationStatus(recording.promise, () => current);
      Object.assign(current.socket, { readyState: WebSocket.CLOSED });
      current = connection(next);
      recording.reject(new Error("Connection closed"));
      expect(await status).toEqual({ ready: false });
    }
  });

  it("asks for a reload when the registration fails on an open connection", async () => {
    const socket = { readyState: WebSocket.OPEN } as WebSocket;
    const recording = Promise.reject(new Error("Enrollment refused"));
    expect(await registrationStatus(recording, () => ({ socket }))).toEqual({
      ready: false,
      notice: "Device registration failed. Reload to try again.",
    });
  });

  it("allows Home with a queued retry and reports the pending delegation", async () => {
    expect(await registrationStatus(Promise.resolve(true))).toEqual({
      ready: true,
      notice: "Device linked. Recording the delegation is pending.",
    });
    expect(await registrationStatus(Promise.resolve(false))).toEqual({
      ready: true,
    });
  });
});

describe("startSession()", () => {
  for (const failure of ["registration", "subscription", undefined]) {
    const title = failure === "registration"
      ? "releases enrollment on failed invitation startup before pagehide"
      : failure
      ? "preserves the connected runtime for recovery during subscription"
      : "releases a connected runtime on pagehide";
    it(title, async () => {
      const { device } = await linked();
      using page = browser(link);
      let stops = 0;
      const stage = (name: string) =>
        name === failure ? Promise.reject(new Error(name)) : Promise.resolve();
      const boot = startSession({
        device,
        deployment: { base: page.location, identity: space },
        listen: () => () => {
          stops++;
        },
        peer: {
          connect: () => stage("registration"),
          subscribeFresh: () => stage("subscription"),
          discard() {},
          replace() {},
          send: () => false,
        },
        display() {},
      });
      if (failure) await expect(boot).rejects.toThrow(failure);
      else await boot;
      expect(stops).toBe(failure === "registration" ? 1 : 0);
      globalThis.dispatchEvent(new Event("pagehide"));
      expect(stops).toBe(1);
    });
  }

  it("keeps a page whose runtime recovers from the failed start", async () => {
    const { device } = await linked();
    using page = browser(link);
    let stops = 0;
    const errors: unknown[] = [];
    const lost = new Error("Connection lost");
    const session = await startSession({
      device,
      deployment: { base: page.location, identity: space },
      listen: () => () => {
        stops++;
      },
      recovers(error) {
        errors.push(error);
        return true;
      },
      peer: {
        connect: () => Promise.reject(lost),
        subscribeFresh: () => Promise.resolve(),
        discard() {},
        replace() {},
        send: () => false,
      },
      display() {},
    });
    expect(errors).toEqual([lost]);
    expect([stops, session.paused]).toEqual([0, false]);
    globalThis.dispatchEvent(new Event("pagehide"));
    expect([stops, session.paused]).toEqual([1, true]);
  });

  it("keeps the session of a page that rests, and closes any other", async () => {
    const { device } = await linked();
    using page = browser(link);
    for (const rests of [true, false]) {
      let stops = 0;
      const session = await startSession({
        device,
        deployment: { base: page.location, identity: space },
        listen: () => () => {
          stops++;
        },
        rest: () => rests,
        peer: {
          connect: () => Promise.resolve(),
          subscribeFresh: () => Promise.resolve(),
          discard() {},
          replace() {},
          send: () => false,
        },
        display() {},
      });
      globalThis.dispatchEvent(pageEvent("pagehide"));
      expect([stops, session.paused]).toEqual(rests ? [0, false] : [1, true]);
      // A person who comes back can leave for good.
      globalThis.dispatchEvent(pageEvent("pagehide", false));
      expect([stops, session.paused]).toEqual([1, true]);
    }
  });

  it("writes the tab's ID and the short address once the page is drawn", async () => {
    const { device } = await linked();
    const address = `cf://server.invalid/${space}/~space`;
    using page = browser(
      "https://server.invalid/" + encodeURIComponent(address),
    );
    let written: number | undefined;
    await startSession({
      device,
      deployment: { base: page.location, identity: space },
      listen: () => () => {},
      peer: {
        connect: () => Promise.resolve(),
        subscribeFresh() {
          written = page.writes.length;
          return Promise.resolve();
        },
        discard() {},
        replace() {},
        send: () => false,
      },
      display() {},
    }, { address, embed: false });
    expect(written).toBe(0);
    expect(page.writes).toEqual([
      { cfTab: expect.any(String) },
      `https://server.invalid/${space}/~space`,
    ]);
    globalThis.dispatchEvent(new Event("pagehide"));
  });

  it("keeps an address that the page moved to when the page ends", async () => {
    const { device } = await linked();
    const address = `cf://server.invalid/${space}/~space`;
    using page = browser(
      "https://server.invalid/" + encodeURIComponent(address),
    );
    await startSession({
      device,
      deployment: { base: page.location, identity: space },
      listen: () => () => {},
      peer: {
        connect: () => Promise.resolve(),
        subscribeFresh: () => Promise.resolve(),
        discard() {},
        replace() {},
        send: () => false,
      },
      display() {},
    }, { address, embed: false });
    const next = `https://server.invalid/${space}/~root`;
    page.location.href = next;
    globalThis.dispatchEvent(new Event("pagehide"));
    expect(page.location.href).toBe(next);
  });
});

describe("openingSpace()", () => {
  it("returns the space of a pattern's page and of a panel", () => {
    const restore = installGlobals({
      location: new URL("https://shell.invalid/"),
    });
    try {
      const base = new URL("https://shell.invalid/");
      const { did } = new SigningKey();
      const address = `cf://shell.invalid/${did}/~root`;
      for (const panel of [undefined, "members"] as const) {
        const url = rowLocation(base, { address, embed: false, panel });
        expect(openingSpace(url)).toBe(did);
      }
    } finally {
      restore();
    }
  });

  it("returns nothing for the personal page and an invalid address", () => {
    for (const path of ["", "index.html", "not-a-space?panel=other"]) {
      expect(openingSpace(new URL("https://shell.invalid/" + path)))
        .toBeUndefined();
    }
  });
});

describe("reservedInstance()", () => {
  const did = new SigningKey().did;

  /** Asks for the space where the server gives `answer`. */
  async function ask(
    answer: Awaited<ReturnType<RowDriver["resolve"]>>,
  ) {
    using _browser = browser("https://shell.invalid/");
    const [asked, forgotten]: string[][] = [[], []];
    const connection = {
      driver: {
        resolve(address: string) {
          asked.push(address);
          return Promise.resolve(answer);
        },
      },
      forgetPlans: (space: string) => void forgotten.push(space),
    };
    const instance = await reservedInstance(connection, did);
    expect(asked).toEqual([`cf://shell.invalid/${did}/~space`]);
    return { instance, forgotten };
  }

  it("forgets a missing page even when the space is readable", async () => {
    const entity = "ab".repeat(32);
    const found = {
      kind: "found",
      space: spaceDigest(did),
      entity,
      target: { kind: "instance", plan: "cd".repeat(32) },
    } as Awaited<ReturnType<RowDriver["resolve"]>>;
    expect(await ask(found)).toEqual({
      instance: entity,
      forgotten: [spaceDigest(did)],
    });
  });

  it("removes the kept plans of a space that the server does not find", async () => {
    expect(await ask({ kind: "notFound" })).toEqual({
      instance: undefined,
      forgotten: [spaceDigest(did)],
    });
  });
});

describe("spaceActFor()", () => {
  const page = { subId: 1, space: "11".repeat(32), instance: "22".repeat(32) };
  const part = { subId: 2, space: "33".repeat(32), instance: "44".repeat(32) };
  const address = "cf://shell.invalid/" +
    didFromDigest(Uint8Array.fromHex(page.space)) + "/~root/value";

  it("preserves the page export and addresses a part by its own space and instance", async () => {
    const sent: unknown[] = [];
    const errors: unknown[] = [];
    const propose = spaceActFor(address, page, (...args) => {
      sent.push(args);
      return Promise.resolve();
    }, (error) => errors.push(error));
    const input = { verb: "invite" };
    // The connection assigned this page a different subscription at mount.
    await propose!(input, "page plan", { ...page, subId: 7 }, 7);
    await propose!(input, "part plan", part, 7);
    const space = didFromDigest(Uint8Array.fromHex(part.space));
    expect(sent).toEqual([
      [address, page.instance, "page plan", input],
      [
        "cf://shell.invalid/" + space + "/cfrow1:" + part.instance,
        part.instance,
        "part plan",
        input,
      ],
    ]);
    expect(errors).toEqual([]);
  });

  it("skips views without an instance and views on a branch", async () => {
    const send = () => {
      throw new Error("Unexpected proposal");
    };
    const fail = (error: unknown) => {
      throw error;
    };
    expect(spaceActFor(address, { ...page, branch: 1n }, send, fail))
      .toBeUndefined();
    expect(spaceActFor(address, {}, send, fail)).toBeUndefined();
    const propose = spaceActFor(address, page, send, fail);
    await propose!({}, "plan", { ...part, branch: 0n }, 7);
    await propose!({}, "plan", { ...part, instance: undefined }, 7);
  });

  it("reports a failed proposal and an invalid part address", async () => {
    const errors: unknown[] = [];
    const lost = new Error("Connection closed");
    const propose = spaceActFor(
      address,
      page,
      () => Promise.reject(lost),
      (error) => errors.push(error),
    );
    await propose!({}, "plan", part, 7);
    await propose!({}, "plan", { ...part, instance: "ff" }, 7);
    expect(errors[0]).toBe(lost);
    expect(errors[1]).toBeInstanceOf(Error);
    expect(errors).toHaveLength(2);
  });
});

describe("openingAddress()", () => {
  it("opens the root of a space and preserves an explicit export", () => {
    const restore = installGlobals({
      location: new URL("https://shell.invalid/"),
    });
    try {
      const principal = new SigningKey().did;
      const space = {
        address: `cf://shell.invalid/${new SigningKey().did}`,
        embed: false,
      };
      const root = space.address + "/~root";
      expect(openingAddress(space, principal)).toBe(root);
      const address = root + "/value";
      expect(openingAddress({ address, embed: true }, principal)).toBe(address);
      expect(() =>
        openingAddress({
          ...space,
          address: address.replace("shell.invalid", "remote.invalid"),
        }, principal)
      ).toThrow("own deployment");
    } finally {
      restore();
    }
  });

  it("leaves Home, invitation recovery and panel requests to the directory", () => {
    const principal = new SigningKey().did;
    const restore = installGlobals({
      location: new URL("https://shell.invalid/"),
    });
    try {
      const address = `cf://shell.invalid/${principal}/~root`;
      expect(openingAddress(undefined, principal)).toBeUndefined();
      expect(openingAddress("personal", principal)).toBeUndefined();
      expect(openingAddress({ address, embed: false }, principal))
        .toBeUndefined();
      for (const panel of ["history", "members", "inspector"] as const) {
        expect(
          openingAddress(
            { address, embed: false, panel },
            new SigningKey().did,
          ),
        ).toBeUndefined();
      }
    } finally {
      restore();
    }
  });
});

describe("identityConnections()", () => {
  it("shares a pending open across spaces and ignores an obsolete socket close", async () => {
    const identity = await linked();
    let opens = 0;
    const pool = identityConnections(() => {
      opens++;
      return Promise.resolve(directory(identity));
    }, () => false);
    const home = identity.device.principal;
    const other = new SigningKey().did;
    const [first, same, target] = await Promise.all([
      pool.connect(home),
      pool.connect(home),
      pool.connect(other),
    ]);
    expect(first).toBe(same);
    expect(target.socket).toBe(first.socket);
    expect(target.driver).not.toBe(first.driver);
    expect(await pool.connect(other)).toBe(target);
    expect(opens).toBe(1);
    pool.retire();
    const current = await pool.connect(home);
    first.socket.dispatchEvent(new CloseEvent("close"));
    expect(await pool.connect(home)).toBe(current);
    current.socket.dispatchEvent(new CloseEvent("close"));
    expect((await pool.connect(other)).socket).not.toBe(current.socket);
    expect(opens).toBe(3);
  });

  it("opens again inside a wait for an unavailable server (CONN-11)", async () => {
    const identity = await linked();
    const lease = directory(identity);
    let opens = 0;
    const pool = identityConnections(
      () =>
        ++opens < 3
          ? Promise.reject(new ServerUnavailable(1))
          : Promise.resolve(lease),
      () => false,
    );
    const conn = await whenAvailable(
      () => pool.connect(identity.device.principal),
      undefined,
      () => Promise.resolve(),
    );
    expect(conn.socket).toBe(lease.socket);
    expect(opens).toBe(3);
  });

  it("retries failed opens and closes a late welcome after sign-out", async () => {
    const identity = await linked();
    const lease = directory(identity);
    const home = identity.device.principal;
    let closed = false;
    let fail = true;
    let retired = false;
    lease.socket.close = () => {
      retired = true;
    };
    const pool = identityConnections(
      () =>
        fail ? Promise.reject(new Error("Offline")) : Promise.resolve(lease),
      () => closed,
    );
    await expect(pool.connect(home)).rejects.toThrow("Offline");
    fail = false;
    const pending = pool.connect(home);
    closed = true;
    await expect(pending).rejects.toThrow("Session closed");
    expect(retired).toBe(true);
    await expect(pool.connect(home)).rejects.toThrow("Session closed");
  });
});

describe("Row shell browser", () => {
  it("waits longer before each attempt to open a page that has shown nothing, until the server refuses it", async () => {
    using run = await endedPage([
      "cut",
      { kind: "refused", reason: "unavailable", features: [] },
      {
        kind: "refused",
        reason: "unavailable",
        features: [],
        retryAfterMs: 3000,
      },
      "cut",
      { kind: "refused", reason: "authentication", features: [] },
    ]);
    const shown = new Set<string>();
    while (run.ended < 5) {
      shown.add(run.text().join(" "));
      await run.step();
    }
    shown.delete("");
    expect([...shown]).toEqual([
      "Connection interrupted. Reconnecting…",
      "Connection interrupted. The server is busy or cannot open your Home. Trying again…",
    ]);
    expect(run.text().slice(0, 2)).toEqual([
      "Session ended (authentication).",
      "Reconnect",
    ]);
    const waits = run.opened.slice(1).map((time, i) => time - run.opened[i]);
    expect(waits).toHaveLength(4);
    // Each wait is up to twice as long at random.
    for (const [i, least] of [250, 500, 3000, 2000].entries()) {
      expect(waits[i]).toBeGreaterThanOrEqual(least);
      expect(waits[i]).toBeLessThanOrEqual(least * 2);
    }
    expect(run.discoveries).toBe(5);
    expect(await run.step()).toBe(false);
  });

  it("stops opening a page that goes away between two attempts", async () => {
    using run = await endedPage([
      "cut",
      {
        kind: "refused",
        reason: "unavailable",
        features: [],
        retryAfterMs: 60_000,
      },
    ]);
    while (run.ended < 2) await run.step();
    await run.opening;
    // The socket closes before the page handles the refusal.
    await run.runMicrotasks();
    expect(run.text()).toEqual([
      "Connection interrupted. The server is busy or cannot open your Home. Trying again…",
    ]);
    globalThis.dispatchEvent(new Event("pagehide"));
    expect(await run.step()).toBe(false);
    expect([run.opened.length, run.discoveries]).toEqual([2, 2]);
  });

  it("does not offer to give up an action that an earlier connection carried", async () => {
    // The page has its session once its first connection has failed.
    using run = await endedPage(["cut", "open", "open"]);
    let session: RowSession | undefined;
    run.opening.then((opened) => session = opened);
    // It cannot draw here, so its action goes to the connection without a view.
    while (!run.text().includes(undrawable)) await run.step();
    if (!session) throw new Error("Missing session");
    session.submit({
      kind: "event",
      clientEventId: "01".repeat(16),
      space: "aa".repeat(32),
      instance: "bb".repeat(32),
      handler: 7,
      createdAtMs: Date.now(),
      planHash: "10".repeat(32),
      arguments: Uint8Array.of(3),
      sessionValues: new Uint8Array(),
      dependencies: [],
    }, "Edit");
    expect(session.unread).toHaveLength(1);
    run.sockets[1].close();
    while (!run.sockets[2]?.opened) await run.step();
    run.sockets[2].deliver({ kind: "closing", reason: "protocol" });
    while (!run.text()[0]?.startsWith("Session ended")) await run.step();
    expect(run.text()).toContain("Reconnect");
    expect(run.text()).not.toContain("Reconnect without these changes");
    expect(session.pending).toHaveLength(1);
  });

  it("scrubs a device link while the initial description is in flight", async () => {
    const url = "https://shell.invalid/app?panel=unknown";
    using page = browser(url);
    const key = new SigningKey();
    const description = {
      identity: key.did,
      requires: ["base"],
      socket: "/socket",
      validFor: 60_000,
    };
    const signature = key.sign(
      joseToBeSigned(descriptionStatement("shell.invalid", description)),
    );
    const restore = installGlobals({
      document: { ...document, querySelector: () => ({ content: key.did }) },
    });
    try {
      const pending = Promise.withResolvers<SignedDescription>();
      const opening = startRowShell(url, undefined, undefined, pending.promise);
      page.location.hash = "#k=" + "A".repeat(43);
      globalThis.dispatchEvent(new Event("hashchange"));
      expect(page.location.href).toBe(url);
      pending.resolve({
        origin: page.location.origin,
        received: performance.now(),
        date: Date.now(),
        body: JSON.stringify({
          ...description,
          ...jws(signature, key.publicKey),
        }),
      });
      await opening;
      expect(page.requests).toEqual([]);
      expect(page.body.children.map((node) => node.textContent))
        .toEqual(["Unknown panel"]);
    } finally {
      globalThis.dispatchEvent(new Event("pagehide"));
      restore();
    }
  });

  it("checks the page pin on both sides of a build update before using a device link", async () => {
    const key = new SigningKey();
    const pin = new SigningKey().did;
    const description = {
      identity: key.did,
      requires: ["base"],
      socket: "/socket",
    };
    const signature = key.sign(
      joseToBeSigned(descriptionStatement("shell.invalid", description)),
    );
    const body = JSON.stringify({
      ...description,
      ...jws(signature, key.publicKey),
    });
    for (const update of [true, false]) {
      using page = browser();
      let requests = 0;
      const restore = installGlobals({
        document: {
          ...document,
          querySelector: () => ({ content: pin }),
        },
        history: { state: { cfUpdate: update } },
        fetch: () => {
          requests++;
          return Promise.resolve(new Response(body));
        },
      });
      try {
        const entropy = new Uint8Array(16).fill(7);
        await startRowShell(
          page.location.href,
          undefined,
          {
            kind: "entropy",
            entropy,
          },
          update ? undefined : {
            body,
            origin: page.location.origin,
            date: Date.now(),
            received: performance.now(),
          },
        );
        expect(page.body.children.map((node) => node.textContent))
          .toEqual(["Invalid server description signature"]);
        expect(entropy).toEqual(new Uint8Array(16));
        expect(requests).toBe(update ? 1 : 0);
        expect(page.requests).toEqual([]);
      } finally {
        globalThis.dispatchEvent(new Event("pagehide"));
        restore();
      }
    }
  });

  it("hands mail and telephone links to the device and opens web links in isolated tabs", () => {
    const tabs: string[][] = [];
    const device: string[] = [];
    const browser = {
      open: (...args: string[]) => tabs.push(args),
      location: { assign: (url: string | URL) => device.push(String(url)) },
    };
    for (
      const url of [
        "mailto:team@example.org",
        "TEL:+15550123",
        "http://example.org/",
        "https://example.org/",
        "file:///bad",
      ]
    ) openExternalUrl(url, browser);
    expect(device).toEqual(["mailto:team@example.org", "TEL:+15550123"]);
    expect(tabs).toEqual([
      ["http://example.org/", "_blank", "noopener,noreferrer"],
      ["https://example.org/", "_blank", "noopener,noreferrer"],
    ]);
  });

  it("accepts navigation and returns only a confirmed, scoped delegation to a proven host key (T-IDENT-9)", async () => {
    let now = BigInt(Date.now());
    const identity = await linked(() => now);
    using page = browser();
    const visits: string[] = [];
    const bindings = {
      ...identity,
      lifetimeMs: 10_000n,
      navigate: (value: string) => visits.push(value),
    };
    const host = hostChannel(origin, bindings);
    const navigate = { kind: "navigate", address };
    expect(await host.receive(navigate)).toEqual({ kind: "accepted" });
    const external = new SigningKey();
    const request = {
      kind: "delegate",
      space,
      key: external.publicKey,
      signature: external.sign(
        hostProofBytes(host.challenge, origin, space),
      ),
    };
    for (
      const message of [
        null,
        { kind: "read", field: "deviceSeed" },
        { ...navigate, address: address + "#secret" },
        { ...navigate, evidence: "fake" },
        { ...request, confirmed: true },
        { ...request, privateKey: "x" },
        ...[
          "review",
          "nonce",
          "confirm",
          "key",
          "token",
          "session",
          "root",
          "sign",
          "event",
          "credential",
        ].map((kind) => ({ kind })),
      ]
    ) expect(await host.receive(message)).toEqual({ kind: "refused" });
    expect(visits).toEqual([address]);
    expect(await hostChannel(origin, bindings).receive(request)).toEqual({
      kind: "refused",
    });
    now += 15_000n;
    const pending = host.receive(request);
    const modal = await page.shown;
    expect(modal.children[1].textContent).toContain(origin);
    expect(modal.children[1].textContent).toContain(space.slice(-10));
    expect(modal.children[1].textContent).toContain("10 seconds");
    expect(modal.children[1].textContent).not.toContain("did:peer:");
    const confirm = modal.children[3];
    confirm.onclick!({ isTrusted: false });
    page.activation.isActive = false;
    confirm.onclick!({ isTrusted: true });
    expect(modal.open).toBe(true);
    expect(identity.prompts).toBe(1);
    expect(identity.records).toHaveLength(1);
    page.activation.isActive = true;
    now += 15_000n;
    confirm.onclick!({ isTrusted: true });
    const reply = await pending;
    if (reply.kind !== "delegation") throw new Error("Expected a delegation");
    expect(reply).toEqual({
      kind: "delegation",
      statement: identity.records[1],
    });
    expect(reply.statement.toHex().includes("43".repeat(32))).toBe(false);
    const link = decodeDelegation(reply.statement);
    expect(link.issuer).toBe(identity.device.principal);
    expect(link.notBefore).toBe(now);
    expect(link.expires).toBe(now + 10_000n);
    const checked = verifyChain(
      [link],
      external.did,
      undefined,
      now,
      () => false,
    );
    expect(checked.actsFor).toBe(true);
    expect(checked.scope).toEqual({
      spaces: [space],
      role: "reader",
      verbs: [],
      reads: undefined,
      further: false,
    });
    expect(identity.prompts).toBe(2);
    expect(await host.receive(request)).toEqual({ kind: "refused" });
  });

  it("binds a trusted shell gesture to the original space arguments and gesture time (SPACE-25)", async () => {
    let now = 1000n;
    const identity = await linked(() => now);
    const lease = directory(identity);
    using page = browser();
    const args = Uint8Array.of(3, 4, 5);
    const action = {
      space: lease.space,
      verbId: 2 as const,
      arguments: args,
    };
    const review = identity.device.reviewSpace(
      action,
      (_verb, bytes) => "Revoke " + bytes.toHex(),
    );
    args.fill(0);
    const modal = await page.shown;
    expect(modal.children[1].textContent).toContain("Revoke 030405");
    modal.children[3].onclick!({ isTrusted: false });
    expect(modal.open).toBe(true);
    now = 1234n;
    modal.children[3].onclick!({ isTrusted: true });
    now = 2345n;
    const result = await review;
    expect(result.arguments.toHex()).toBe("030405");
    expect(result.space).toBe(action.space);
    expect(result.handler).toBe(action.verbId);
    expect(result.createdAtMs).toBe(1234);
    await lease.driver.invokeReviewed(result);
    expect(() => result.arguments).toThrow("disposed");
    await expect(lease.driver.invokeReviewed(result)).rejects.toThrow(
      "disposed",
    );
    const signed = await lease.signed();
    expect(signed.createdAtMs).toBe(1234n);
    expect(signed.arguments.toHex()).toBe("030405");
    expect(signed.authority).toEqual({
      kind: "space",
      surface: 1,
      untilMs: 86_401_234n,
      act: {
        space: Uint8Array.fromHex(lease.space),
        verb: 2,
        terms: Uint8Array.of(3, 4, 5),
      },
    });
    expect(identity.prompts).toBe(1);
  });

  it("requires the enrolled identity and confirmation for a reviewed grant", async () => {
    const identity = await linked();
    const lease = directory(identity);
    const target = {
      instance: lease.instance,
      planHash: lease.planHash,
      handler: 1 as const,
    };
    const args = Uint8Array.of(3, 4, 5);
    const owner = new SigningKey();
    const unbound = Object.assign(new EventTarget(), {
      readyState: WebSocket.OPEN,
    }) as WebSocket;
    expect(() => identity.device.driver(unbound, owner.did)).toThrow(
      "Unexpected device principal",
    );
    let confirmations = 0;
    const confirm = () => Promise.resolve(++confirmations === 2);
    expect(await lease.driver.reviewSpace(target, args, confirm))
      .toBeUndefined();
    await lease.driver.reviewSpace(target, args, confirm);
    expect(confirmations).toBe(2);
    const signed = await lease.signed();
    expect(signed.authority).toEqual({
      kind: "space",
      surface: 1,
      untilMs: signed.createdAtMs + 86_400_000n,
      act: { space: Uint8Array.fromHex(lease.space), verb: 1, terms: args },
    });
  });

  it("sends a journaled action through the mounted page", async () => {
    const lease = directory(await linked());
    const event = lease.driver.event(7, Uint8Array.of(3), undefined, lease);
    const bytes = encodeMessage(event);
    const sent: Uint8Array[] = [];
    const page = {
      send(frame: Uint8Array) {
        sent.push(frame);
        return true;
      },
    };
    const { driver } = lease;
    const socket = { readyState: WebSocket.OPEN };
    expect(sendRowAction(bytes, page, { driver, socket }, false)).toBe(true);
    expect(sent).toEqual([bytes]);
    expect(sendRowAction(bytes, page, { driver, socket }, true)).toBe(false);
    expect(sent).toHaveLength(1);
  });

  for (const reason of ["authority", "protocol"] as const) {
    it(`keeps the action that a view hands over after \`${reason}\`, and sends it on the next connection`, async () => {
      const identity = await linked();
      const lease = directory(identity);
      const { driver } = lease;
      const socket = { readyState: WebSocket.OPEN as number };
      let ended = false;
      const reported: unknown[] = [];
      const session = new RowSession(
        { base: new URL(origin), identity: space },
        identity.device.principal,
        "tab",
        {
          connect: () => Promise.resolve(),
          subscribeFresh: () => Promise.resolve(),
          discard() {},
          replace() {},
          warn() {},
          report: (error) => reported.push(error),
          send: (bytes) =>
            sendRowAction(bytes, undefined, { driver, socket }, ended),
        },
        { read: () => undefined, write() {}, update() {} },
      );
      await session.boot();
      // One is for a space that this connection has no key for.
      const own = driver.event(7, Uint8Array.of(3), undefined, lease);
      const other = {
        ...own,
        clientEventId: "ab".repeat(16),
        space: "cd".repeat(32),
      };
      // Another session of the page ends, and then the one of this connection.
      for (const event of [own, other]) {
        ended = event === own;
        socket.readyState = ended ? WebSocket.OPEN : WebSocket.CLOSING;
        session.submit(event, "Edit");
        await session.end({ kind: "closing", reason });
      }
      expect(session.pending.map((action) => action.clientEventId))
        .toEqual([own.clientEventId, other.clientEventId]);
      expect(session.unread).toEqual([]);
      expect(reported).toEqual([]);

      await session.forget(new Set([other.clientEventId]));
      socket.readyState = WebSocket.OPEN;
      session.flush();
      expect((await lease.signed()).target.handler).toBe(7);
      session.close();
    });
  }

  it("submits and settles a signed projected action without a mounted pattern", async () => {
    const identity = await linked();
    const lease = directory(identity);
    const session = new RowSession(
      { base: new URL(origin), identity: space },
      identity.device.principal,
      "tab",
      {
        connect: () => Promise.resolve(),
        subscribeFresh: () => Promise.resolve(),
        discard() {},
        replace() {},
        warn() {},
        send: (bytes) =>
          sendRowAction(bytes, undefined, {
            driver: lease.driver,
            socket: { readyState: WebSocket.OPEN },
          }, false),
      },
      { read: () => undefined, write() {}, update() {} },
    );
    await session.boot();
    const event = lease.driver.event(7, Uint8Array.of(3), undefined, lease);
    const receipt = await session.invoke(event, "Edit");
    expect(receipt).toMatchObject({
      kind: "undisclosed",
      clientEventId: event.clientEventId,
    });
    expect(() => requireCommit(receipt)).toThrow("did not disclose");
    expect(session.pending).toEqual([]);
    expect((await lease.signed()).target.handler).toBe(7);
    session.close();
  });

  it("binds the signed Home approval to the decimal D52 action node", async () => {
    const identity = await linked(() => 1234n);
    const lease = directory(identity);
    const text = { kind: "scalar" as const, name: "string" };
    const field = { label: "", optional: false, type: text };
    const verb = {
      id: 12,
      name: "approve",
      event: {
        kind: "record" as const,
        fields: ["proposalId", "settlement"]
          .map((name, id) => ({ ...field, id, name })),
      },
    };
    const settlement = "11".repeat(32);
    const proposal = {
      proposalId: "p",
      status: "pending",
      summary: "Send",
      args: "{}",
      delegate: "agent",
      target: "item",
      verb: "send",
    };
    using page = browser();
    const review = proposalEvent(
      identity.device,
      lease.driver,
      verb,
      lease,
      proposal,
      settlement,
      { seq: 1n, subId: 2, positions: { space: 3n } },
      4,
    );
    const modal = await page.shown;
    expect(modal.children[0].textContent).toBe("approve proposal");
    modal.children[3].onclick!({ isTrusted: true });
    const event = await review;
    await lease.driver.invoke(event);
    const signed = await lease.signed();
    if (signed.authority.kind !== "review") throw new Error("Missing review");
    const { actionNode, path } = signed.authority;
    expect(actionNode).toBe(signed.target.handler);
    expect(actionNode).toBe(verb.id);
    const payload = new TextDecoder().decode(path.slice(8));
    expect(JSON.parse(payload)).toMatchObject({
      plan_hash: signed.planHash.toHex(),
      action_node: String(actionNode),
      gesture_time: Number(signed.createdAtMs),
      user_inputs: { proposalId: proposal.proposalId, settlement },
    });
  });

  it("signs template evidence only after the shell confirmation (CLIENT-65)", async () => {
    const { device, records } = await linked();
    using page = browser();
    const pending = device.reviewPattern(() =>
      Promise.resolve({
        plan_hash: "plan",
        template_hash: "template",
        action_node: "Publish",
        instance: "item",
        owning_row: "row",
        positions: { space: 1 },
        disclosed_bindings: { title: "Report" },
        inputs: [],
        nonce: "single-use",
      })
    );
    const modal = await page.shown;
    const approve = modal.children[2];
    approve.onclick!({ isTrusted: false });
    expect(modal.open).toBe(true);
    approve.onclick!({ isTrusted: true });
    const { payload, key: signer, signature } = await pending;
    expect(JSON.parse(payload).nonce).toBe("single-use");
    expect(
      verifySignature(
        signer,
        coseToBeSigned(new TextEncoder().encode("cf-gesture\n" + payload)),
        signature,
      ),
    ).toBe(decodeDelegation(records[0]).delegate);
  });

  it("scrubs the fragment before startup and sends nothing until a trusted click (T-SHARE-5)", async () => {
    using page = browser(link + "#" + fragment);
    const { client, wire, buffers } = invitations();
    const boot = bootRowShell(client, () => {
      throw new Error("Unexpected runtime startup");
    });
    expect(page.location.hash).toBe("");
    expect(page.entries).toEqual(["https://shell.invalid/join"]);
    expect(page.location.href).toBe(page.entries[0]);
    await boot;
    const join = joinButton(page.body, "Join");
    await join.onclick!({ isTrusted: false });
    expect(wire).toEqual([]);
    expect(page.requests).toEqual([]);
    await join.onclick!({ isTrusted: true });
    expect(wire).toEqual([{
      address,
      arguments: { invitationId, secret },
    }]);
    expect(buffers[0]).toEqual(new Uint8Array(secret.length));
    expect(page.logs).toEqual([]);
    expect(page.writes).toEqual([null, page.location.href]);
    expect(page.requests).toEqual([]);
  });

  it("previews explicitly and clears the secret after a join (T-SHARE-5)", async () => {
    using page = browser(link + "#" + fragment);
    const { client, wire, buffers, terms } = invitations();
    const join = consumeRowJoin(client)!;
    expect(page.location.hash).toBe("");
    expect(await join.preview()).toEqual(terms);
    expect(wire).toEqual([{
      view: "invitation",
      address,
      arguments: { invitationId, secret },
    }]);
    await join.join();
    expect(buffers[0]).toEqual(new Uint8Array(secret.length));
    await expect(join.join()).rejects.toThrow("Invitation unavailable");
    expect(page.logs).toEqual([]);
  });

  it("explains a signed-out join without losing the invitation", async () => {
    using page = browser(link + "#" + fragment);
    const { client } = invitations();
    await bootRowShell({
      ...client,
      join: () =>
        Promise.reject(new ActionRefused({ class: "session", case: "ended" })),
    }, () => {
      throw new Error("Unexpected runtime startup");
    });
    await joinButton(page.body, "Join")!.onclick!({ isTrusted: true });
    expect(page.body.children.map((item) => item.textContent)).toContain(
      "You were signed out. Sign in to continue.",
    );
    expect(hasPendingInvitation()).toBe(true);
    await joinButton(page.body, "Cancel")!.onclick!({ isTrusted: true });
  });

  it("keeps the invitation when a preview or a join fails (SHARE-27)", async () => {
    using page = browser(link + "#" + fragment);
    const { client, wire } = invitations();
    let connected = false;
    const lost = () => Promise.reject(new Error(fragment));
    await bootRowShell({
      preview: (request) => connected ? client.preview(request) : lost(),
      join: (request) => connected ? client.join(request) : lost(),
    }, () => {
      throw new Error("Unexpected runtime startup");
    });
    const [preview, join, cancel] = ["Preview invitation", "Join", "Cancel"]
      .map((label) => joinButton(page.body, label)!);
    const problem = () =>
      page.body.children.some(({ textContent }) =>
        textContent.startsWith("Invitation unavailable. ")
      );

    for (const button of [preview!, join!]) {
      await button.onclick!({ isTrusted: true });
      expect(problem()).toBe(true);
      expect([preview, join, cancel].map((b) => b!.disabled)).toEqual([
        false,
        false,
        false,
      ]);
      expect(hasPendingInvitation()).toBe(true);
    }
    connected = true;
    await join!.onclick!({ isTrusted: true });

    expect(wire).toEqual([{
      address,
      arguments: { invitationId, secret },
    }]);
    expect(problem()).toBe(false);
    expect(page.session.size).toBe(0);
    expect(hasPendingInvitation()).toBe(false);
    expect(page.logs).toEqual([]);
  });

  it("ends the invitation when a join fails after its expiry (SHARE-27)", async () => {
    using page = browser(link + "#" + fragment);
    const { terms } = invitations();
    await bootRowShell({
      preview: () => Promise.resolve({ ...terms, expires: 500n }),
      join: () => Promise.reject(new Error("Refused")),
    }, () => {
      throw new Error("Unexpected runtime startup");
    });
    const join = joinButton(page.body, "Join")!;
    await joinButton(page.body, "Preview invitation")!
      .onclick!({ isTrusted: true });
    expect(page.session.size).toBe(1);
    await join.onclick!({ isTrusted: true });
    expect(page.session.size).toBe(0);
    expect(joinButton(page.body, "Join")).toBeUndefined();
    expect(page.body.children.map((node) => node.textContent)).toContain(
      "Invitation ended. Ask for a new one.",
    );
  });

  it("opens the invitation again when the browser brings the join page back", async () => {
    using page = browser(link + "#" + fragment);
    let reloads = 0;
    Object.assign(page.location, { reload: () => reloads++ });
    await bootRowShell(invitations().client, () => {
      throw new Error("Unexpected runtime startup");
    });
    globalThis.dispatchEvent(pageEvent("pageshow", false));
    expect(reloads).toBe(0);
    globalThis.dispatchEvent(pageEvent("pagehide"));
    globalThis.dispatchEvent(pageEvent("pageshow"));
    expect(reloads).toBeGreaterThan(0);
    expect(page.session.size).toBe(1);
  });

  it("refuses path, query, duplicate and short secrets without starting a session", () => {
    for (
      const url of [
        link + "&secret=" + fragment,
        link + "&secret=" + fragment + "#" + fragment,
        link + "#AAAA",
        link.replace("/join?", "/join/" + fragment + "?"),
      ]
    ) {
      using page = browser(url);
      const { wire, client } = invitations();
      expect(() => consumeRowJoin(client)).toThrow();
      expect(page.location.href).toBe("https://shell.invalid/join");
      expect(wire).toEqual([]);
      expect(page.location.hash).toBe("");
    }
  });

  it("opens the same invitation after a reload of the bare join page (SHARE-27)", async () => {
    const session = new Map<string, string>();
    {
      using page = browser(link + "#" + fragment, session);
      const { client } = invitations();
      const first = consumeRowJoin(client, globalThis, page.location.href, 0)!;
      first.release();
      expect(page.location.href).toBe("https://shell.invalid/join");
    }
    using page = browser("https://shell.invalid/join", session);
    const { client, wire } = invitations();
    const reloaded = consumeRowJoin(
      client,
      globalThis,
      page.location.href,
      1000,
    )!;
    await reloaded.join();
    expect(wire).toEqual([{
      address,
      arguments: { invitationId, secret },
    }]);
    expect(session.size).toBe(0);
    expect(page.location.hash).toBe("");
  });

  it("removes the tab's copy on dismissal, at the window's end and on another start", () => {
    const session = new Map<string, string>();
    const reload = (now: number) => () => {
      using _page = browser("https://shell.invalid/join", session);
      return consumeRowJoin(invitations().client, globalThis, undefined, now);
    };
    const open = (url: string) => {
      using _page = browser(url, session);
      return consumeRowJoin(invitations().client, globalThis, undefined, 0);
    };

    open(link + "#" + fragment)!.cancel();
    expect(session.size).toBe(0);
    expect(reload(1)).toThrow("Invalid invitation");

    open(link + "#" + fragment);
    expect(reload(60 * 60 * 1000)).toThrow("Invalid invitation");
    expect(session.size).toBe(0);

    open(link + "#" + fragment);
    expect(open("https://shell.invalid/")).toBeUndefined();
    expect(session.size).toBe(0);
  });

  it("narrows the tab's copy to the expiry a preview shows", async () => {
    const session = new Map<string, string>();
    {
      using _page = browser(link + "#" + fragment, session);
      const { client, terms } = invitations();
      const join = consumeRowJoin(
        {
          ...client,
          preview: () => Promise.resolve({ ...terms, expires: 500n }),
        },
        globalThis,
        undefined,
        0,
      )!;
      await join.preview();
      join.release();
    }
    using _page = browser("https://shell.invalid/join", session);
    expect(() =>
      consumeRowJoin(invitations().client, globalThis, undefined, 500)
    )
      .toThrow("Invalid invitation");
    expect(session.size).toBe(0);
  });

  it("leaves no copy when a dismissal lands during a preview", async () => {
    using page = browser(link + "#" + fragment);
    const { client, terms } = invitations();
    const answer = Promise.withResolvers<typeof terms>();
    const join = consumeRowJoin(
      { ...client, preview: () => answer.promise },
      globalThis,
      undefined,
      0,
    )!;
    const preview = join.preview();
    join.cancel();
    answer.resolve({ ...terms, expires: 500n });
    await preview;
    expect(page.session.size).toBe(0);
  });

  it("clears the address bar before it reads storage that the browser blocks", () => {
    using page = browser(link + "#" + fragment);
    const blocked = {
      location: globalThis.location,
      history: globalThis.history,
      top: globalThis.top,
      self: globalThis.self,
      get sessionStorage(): Storage {
        throw new Error("Storage blocked");
      },
    };
    expect(() => consumeRowJoin(invitations().client, blocked)).toThrow(
      "Storage blocked",
    );
    expect(page.location.href).toBe("https://shell.invalid/join");
  });

  it("removes a saved copy that does not parse", () => {
    const session = new Map([["cf-row-join", "{"]]);
    using _page = browser("https://shell.invalid/join", session);
    expect(() => consumeRowJoin(invitations().client, globalThis, undefined, 0))
      .toThrow("Invalid invitation");
    expect(session.size).toBe(0);
  });

  it("refuses a link whose address is not a space instance", () => {
    using page = browser(
      link.replace(encodeURIComponent("~space"), encodeURIComponent("~root")) +
        "#" + fragment,
    );
    expect(() => consumeRowJoin(invitations().client)).toThrow(
      "Invalid invitation target",
    );
    expect(page.session.size).toBe(0);
  });

  it("removes a saved copy that fails its checks on the first reload", () => {
    const session = new Map([[
      "cf-row-join",
      JSON.stringify({ link: "/join?invite=" + invitationId, until: 10 }),
    ]]);
    using _page = browser("https://shell.invalid/join", session);
    const { client } = invitations();
    expect(() => consumeRowJoin(client, globalThis, undefined, 0)).toThrow(
      "Invalid invitation",
    );
    expect(session.size).toBe(0);
  });

  it("reads a space link whose address escapes a character the writer leaves bare (SHARE-29)", () => {
    const root = address.replace(/~space$/, "~root");
    const written = rowLocation(new URL("https://shell.invalid/"), {
      address: root,
      embed: false,
    });
    expect(written.pathname).toContain("~root");
    const escaped = new URL(written.href.replace("~root", "%7Eroot"));
    expect(readLocation(escaped)).toEqual({ address: root, embed: false });
  });

  it("round-trips one canonical address beside panel and embedding state (ADDR-21)", () => {
    const state = {
      address: address + "/a%2Fb",
      panel: "history" as const,
      embed: true,
    };
    const url = rowLocation(new URL(link + "#" + fragment), state);
    expect(url.pathname).toBe(
      "/.embed/" + encodeURIComponent(state.address),
    );
    const direct = rowLocation(url, { ...state, embed: false });
    expect(direct.pathname).toBe("/" + encodeURIComponent(state.address));
    expect(readLocation(direct)).toEqual({ ...state, embed: false });
    expect(url.search).toBe("?panel=history");
    expect(url.hash).toBe("");
    expect(readLocation(url)).toEqual(state);
    for (const more of ["&secret=x", "&panel=history", "#k=x", "#Secret=x"]) {
      expect(() => readLocation(new URL(url.href + more)), more).toThrow();
    }
    expect(() => rowLocation(url, { ...state, address: address + "#secret" }))
      .toThrow();
    expect(() =>
      rowLocation(url, {
        ...state,
        address: address.replace("server", "SERVER"),
      })
    ).toThrow();
  });

  it("leaves out the deployment that serves the page and reads links that name it (ADDR-21)", () => {
    const base = new URL("https://server.invalid/");
    const path = space + "/~space/a%2Fb";
    for (const embed of [true, false]) {
      const state = {
        address: "cf://server.invalid/" + path,
        panel: "history" as const,
        embed,
        parameters: new Map([["topic", "1"]]),
      };
      const prefix = embed ? "/.embed/" : "/";
      const url = rowLocation(base, state);
      expect(url.href).toBe(
        base.origin + prefix + path + "?panel=history#topic=1",
      );
      expect(readLocation(url)).toEqual(state);
      const full = new URL(url);
      full.pathname = prefix + encodeURIComponent(state.address);
      expect(readLocation(full)).toEqual(state);
      url.pathname += "/";
      expect(() => readLocation(url)).toThrow();
    }
  });

  it("replaces a full link in the address bar with the short one", () => {
    const more = "?panel=history#topic=1";
    for (const prefix of ["/", "/.embed/"]) {
      const short = "https://server.invalid" + prefix + space + "/~space" +
        more;
      for (const path of [address, address.replace("~", "%7E")]) {
        using page = browser(
          "https://server.invalid" + prefix + encodeURIComponent(path)
            .replace("%257E", "%7E") +
            more,
        );
        const state = readLocation(new URL(page.location.href));
        showLocation("tab", state);
        expect(page.location.href).toBe(short);
        expect(page.writes).toHaveLength(2);
        showLocation("tab", state);
        expect(page.writes).toHaveLength(2);
      }
    }
  });

  it("leaves a link to another deployment in the address bar", () => {
    const href = "https://shell.invalid/" + encodeURIComponent(address);
    using page = browser(href);
    showLocation("tab", readLocation(new URL(href)));
    expect(page.location.href).toBe(href);
  });

  it("names the viewer's own space in the address bar", () => {
    using page = browser("https://server.invalid/?from=mail#top");
    const root = `cf://server.invalid/${space}/~root`;
    showLocation("tab", { address: root, embed: false });
    expect(page.location.href).toBe(`https://server.invalid/${space}/~root`);
  });

  it("keeps the pattern's parameters after the `#`, where no server receives them (SHARE-29)", () => {
    const base = rowLocation(new URL(origin), { address, embed: false }).href;
    const parameters = new Map([["topic", "4819"], ["q", "a b+c&d"]]);
    const state = {
      address,
      embed: false,
      panel: "history" as const,
      parameters,
    };
    const url = rowLocation(new URL(origin), state);
    expect(url.search).toBe("?panel=history");
    expect(readLocation(url)).toEqual(state);
    expect(
      readLocation(
        new URL(base + "?panel=history#q=a%20b%2Bc%26d&topic=4819"),
      ),
    ).toEqual(state);
    for (
      const more of [
        "?topic=1",
        "#topic=1&topic=2",
        "#topic=" + "1".repeat(2048),
        "/1#topic=1",
      ]
    ) expect(() => readLocation(new URL(base + more)), more).toThrow();
  });

  it("changes a claimed parameter and drops the ones no pattern claims", () => {
    const base = rowLocation(new URL(origin), { address, embed: false }).href;
    using page = browser(base + "#other=x&topic=1&q=tea");
    const state = readLocation(new URL(page.location.href));
    const parameters = pageParameters(
      state,
      (url) => history.replaceState(null, "", url),
    );
    expect(parameters.read("topic")).toBe("1");
    parameters.write("topic", "2");
    expect(page.location.hash).toBe("#topic=2");
    // A second control still receives what the link gave it.
    expect(parameters.read("q")).toBe("tea");
    parameters.write("q", "tea");
    expect(page.location.hash).toBe("#topic=2&q=tea");
    state.panel = "history";
    parameters.write("topic", undefined);
    expect(page.location.search).toBe("?panel=history");
    expect(page.location.hash).toBe("#q=tea");
    expect(parameters.read("topic")).toBeUndefined();
    parameters.write("q", "x".repeat(4096));
    expect(page.location.hash).toBe("");
    expect(readLocation(new URL(page.location.href)).panel).toBe("history");
  });

  it("shows the newest value once the browser accepts changes again", () => {
    using time = new FakeTime();
    const base = rowLocation(new URL(origin), { address, embed: false }).href;
    using page = browser(base);
    let refuse = true;
    let attempts = 0;
    const parameters = pageParameters(readLocation(new URL(base)), (url) => {
      attempts++;
      if (refuse) throw new DOMException("Too many calls", "SecurityError");
      history.replaceState(null, "", url);
    });
    parameters.write("topic", "1");
    parameters.write("topic", "2");
    expect(attempts).toBe(1);
    time.tick(1000);
    expect(attempts).toBe(2);
    expect(page.location.hash).toBe("");
    refuse = false;
    time.tick(1000);
    expect(page.location.hash).toBe("#topic=2");
    time.tick(5000);
    expect(attempts).toBe(3);
  });

  it("opens the page again for a new fragment only once a pattern reads one", () => {
    const base = rowLocation(new URL(origin), { address, embed: false }).href;
    using _page = browser(base + "#topic=1");
    const state = readLocation(new URL(base + "#topic=1"));
    const parameters = pageParameters(state, () => {});
    expect(parameters.moved(new URL(base + "#Section"))).toBe(false);
    expect(state.parameters?.size).toBe(0);
    expect(parameters.moved(new URL(base + "#topic=2"))).toBe(false);
    expect(parameters.read("topic")).toBe("2");
    expect(parameters.moved(new URL(base + "#topic=3"))).toBe(true);
  });

  it("lists each unsaved action before a trusted reload choice (T-CONN-10)", () => {
    using page = browser();
    let reloads = 0;
    const actions = ["e1", "e2", "e3"].map((clientEventId) => ({
      clientEventId,
      label: "Save",
      space: "aa",
      instance: "bb",
    }));
    showUnconfirmed(actions, () => reloads++);
    const dialog = page.body.children[0];
    expect(dialog.children[1].children.map((item) => item.textContent)).toEqual(
      actions.map(({ label }) => label),
    );
    dialog.children[2].onclick!({ isTrusted: false });
    expect(reloads).toBe(0);
    dialog.children[2].onclick!({ isTrusted: true });
    expect(reloads).toBe(1);
  });

  it("lists the waiting actions, and gives them up only for the person's own click", async () => {
    using page = browser();
    const actions = ["e1", "e2"].map((clientEventId) => ({
      clientEventId,
      label: "Save",
      space: "aa",
      instance: "bb",
    }));
    const lines = actions.map(({ label }) => label);
    const open = () => {
      const chosen = choosesToForget(actions);
      const dialog = page.body.children[0];
      expect(dialog.children[0].textContent).toBe(
        "2 changes are not confirmed.",
      );
      expect(dialog.children[1].children.map((item) => item.textContent))
        .toEqual(lines);
      return { chosen, dialog };
    };
    const kept = open();
    kept.dialog.children[4].onclick!({ isTrusted: false });
    expect(kept.dialog.open).toBe(true);
    kept.dialog.children[3].onclick!({ isTrusted: true });
    expect(await kept.chosen).toBe(false);
    expect(page.body.children).toEqual([]);

    const given = open();
    given.dialog.children[4].onclick!({ isTrusted: true });
    expect(await given.chosen).toBe(true);
    expect(page.body.children).toEqual([]);
  });

  it("waits and says so when either session of a new person is unavailable (CONN-11)", async () => {
    const body = new Control();
    const restore = installGlobals({
      document: { body, createElement: () => new Control() },
    });
    try {
      const shown: string[] = [];
      const waits: (number | undefined)[] = [];
      const server: Deployment = {
        base: new URL("https://server.invalid/"),
        identity: new SigningKey().did,
        channels: {
          inUse: false,
          open: () => Promise.reject(new Error("Unexpected socket")),
          refresh(ms) {
            shown.push(body.children.map((c) => c.textContent).join());
            waits.push(ms);
            return Promise.resolve();
          },
          disconnect() {},
          close() {},
        },
      };
      const root = new SigningKey();
      const conn = {
        socket: { close() {} },
        welcome: { offers: [] },
        driver: { resolve: () => Promise.resolve({ kind: "notFound" }) },
      } as unknown as DeviceConnection;
      const log: string[] = [];
      const refusing = <T>(name: string, value: T) => {
        let refused = false;
        return () => {
          log.push(name);
          refused = !refused;
          return refused
            ? Promise.reject(new ServerUnavailable(1000))
            : Promise.resolve(value);
        };
      };
      const candidate = { principal: root.did } as unknown as DeviceIdentity;
      const opened = await openEnrolledConnection(
        server,
        root,
        candidate,
        false,
        {
          connect: refusing("connect", conn),
          establish: refusing("establish", undefined),
        },
      );
      expect(opened).toBe(conn);
      expect(log).toEqual([
        "connect",
        "connect",
        "establish",
        "establish",
        "connect",
        "connect",
      ]);
      expect(waits.every((ms) => ms! >= 1000 && ms! <= 2000)).toBe(true);
      expect(shown).toEqual(
        Array(3).fill(
          "The server is busy or cannot open your Home. Trying again…",
        ),
      );
      expect(body.children).toEqual([]);
    } finally {
      restore();
    }
  });

  for (const end of ["opens", "refuses", "is no longer wanted"]) {
    it(`takes the notice away when a wait ${end}, and keeps it on a page that is drawn again (CONN-11)`, async () => {
      const body = new Control();
      const restore = installGlobals({
        document: { body, createElement: () => new Control() },
      });
      try {
        const shown: string[] = [];
        let attempts = 0;
        const waiting = openWithNotice(
          {
            base: new URL("https://server.invalid/"),
            identity: new SigningKey().did,
            channels: {
              inUse: false,
              open: () => Promise.reject(new Error("Unexpected socket")),
              refresh() {
                shown.push(body.children.map((c) => c.textContent).join());
                // The page is drawn again before the next attempt.
                body.replaceChildren();
                return Promise.resolve();
              },
              disconnect() {},
              close() {},
            },
          },
          () => {
            if (++attempts < 3) return Promise.reject(new ServerUnavailable(1));
            return end === "opens" ? Promise.resolve("opened") : Promise.reject(
              end === "refuses"
                ? new Error("authentication")
                : new ServerUnavailable(1),
            );
          },
          () => end !== "is no longer wanted" || attempts < 3,
        );
        if (end === "opens") expect(await waiting).toBe("opened");
        else {
          await expect(waiting).rejects.toThrow(
            end === "refuses" ? "authentication" : "Server unavailable",
          );
        }
        expect(attempts).toBe(3);
        expect(shown).toEqual(
          Array(2).fill(
            "The server is busy or cannot open your Home. Trying again…",
          ),
        );
        expect(body.children).toEqual([]);
      } finally {
        restore();
      }
    });
  }

  it("reads the server's address again only while the page has no session", async () => {
    const body = new Control();
    const restore = installGlobals({
      document: { body, createElement: () => new Control() },
    });
    try {
      for (const inUse of [true, false]) {
        let refreshes = 0;
        let attempts = 0;
        const opened = await openWithNotice(
          {
            base: new URL("https://server.invalid/"),
            identity: new SigningKey().did,
            channels: {
              inUse,
              open: () => Promise.reject(new Error("Unexpected socket")),
              refresh() {
                refreshes++;
                return Promise.resolve();
              },
              disconnect() {},
              close() {},
            },
          },
          () =>
            attempts++
              ? Promise.resolve("opened")
              : Promise.reject(new ServerUnavailable(1)),
        );
        expect(opened).toBe("opened");
        expect(attempts).toBe(2);
        expect(refreshes).toBe(inUse ? 0 : 1);
      }
    } finally {
      restore();
    }
  });

  it("handles monolithic and distributed enrollment fallback in openEnrolledConnection", async () => {
    const root = new SigningKey();
    const server: Deployment = {
      base: new URL("https://watershed.example/"),
      identity: new SigningKey().did,
    };
    const candidate = { principal: root.did } as unknown as DeviceIdentity;

    const makeConn = (
      offers: string[],
      resolveImpl: (addr: string) => Promise<unknown>,
    ) => {
      let closed = false;
      const conn = {
        socket: {
          close() {
            closed = true;
          },
        },
        welcome: { offers },
        driver: { resolve: resolveImpl },
      } as unknown as DeviceConnection;
      return { conn, isClosed: () => closed };
    };

    // 1. Monolithic server ("release-session" offered): no probe, no registerHome.
    {
      let probes = 0;
      let established = 0;
      const first = makeConn(["base", "release-session"], () => {
        probes++;
        return Promise.resolve({ kind: "notFound" });
      });
      const result = await openEnrolledConnection(
        server,
        root,
        candidate,
        false,
        {
          connect: () => Promise.resolve(first.conn),
          establish: () => {
            established++;
            return Promise.resolve();
          },
        },
      );
      expect(result).toBe(first.conn);
      expect(probes).toBe(0);
      expect(established).toBe(0);
      expect(first.isClosed()).toBe(false);
    }

    // 2. Renewing skips probe even without "release-session".
    {
      let probes = 0;
      let established = 0;
      const first = makeConn(["base"], () => {
        probes++;
        return Promise.resolve({ kind: "notFound" });
      });
      const result = await openEnrolledConnection(
        server,
        root,
        candidate,
        true,
        {
          connect: () => Promise.resolve(first.conn),
          establish: () => {
            established++;
            return Promise.resolve();
          },
        },
      );
      expect(result).toBe(first.conn);
      expect(probes).toBe(0);
      expect(established).toBe(0);
    }

    // 3. Distributed router where personal space already exists ("found"): probes once, no registerHome.
    {
      const probed: string[] = [];
      let established = 0;
      const first = makeConn(["base", "d52-compact"], (addr) => {
        probed.push(addr);
        return Promise.resolve({ kind: "found" });
      });
      const result = await openEnrolledConnection(
        server,
        root,
        candidate,
        false,
        {
          connect: () => Promise.resolve(first.conn),
          establish: () => {
            established++;
            return Promise.resolve();
          },
        },
      );
      expect(result).toBe(first.conn);
      expect(probed).toEqual([`cf://watershed.example/${root.did}/~space`]);
      expect(established).toBe(0);
      expect(first.isClosed()).toBe(false);
    }

    // 4. Distributed router where probe returns notFound or throws
    //    RowUnavailable/RowDisconnected: closes first socket, runs registerHome, reconnects.
    for (
      const probeResult of [
        () => Promise.resolve({ kind: "notFound" }),
        () => Promise.reject(new RowUnavailable("refused")),
        () => Promise.reject(new RowDisconnected("closed")),
      ]
    ) {
      let connects = 0;
      let established = 0;
      const first = makeConn(["base", "d52-compact"], probeResult);
      const second = makeConn(["base", "d52-compact"], () => {
        throw new Error("should not probe after reconnect");
      });
      const result = await openEnrolledConnection(
        server,
        root,
        candidate,
        false,
        {
          connect: () =>
            Promise.resolve(++connects === 1 ? first.conn : second.conn),
          establish: () => {
            established++;
            return Promise.resolve();
          },
        },
      );
      expect(result).toBe(second.conn);
      expect(first.isClosed()).toBe(true);
      expect(established).toBe(1);
      expect(connects).toBe(2);
    }

    // 5. Unexpected resolve error propagates without calling registerHome.
    {
      let established = 0;
      const first = makeConn(
        ["base"],
        () => Promise.reject(new Error("unexpected")),
      );
      await expect(
        openEnrolledConnection(server, root, candidate, false, {
          connect: () => Promise.resolve(first.conn),
          establish: () => {
            established++;
            return Promise.resolve();
          },
        }),
      ).rejects.toThrow("unexpected");
      expect(established).toBe(0);
    }

    // 6. Connect rejecting with "Session ended (authentication)" on fresh sign-in
    //    falls back to registerHome and reconnects; non-auth errors or renewals rethrow.
    {
      let connects = 0;
      let established = 0;
      const second = makeConn(
        ["base"],
        () => Promise.resolve({ kind: "found" }),
      );
      const result = await openEnrolledConnection(
        server,
        root,
        candidate,
        false,
        {
          connect: () =>
            ++connects === 1
              ? Promise.reject(new Error("Session ended (authentication)"))
              : Promise.resolve(second.conn),
          establish: () => {
            established++;
            return Promise.resolve();
          },
        },
      );
      expect(result).toBe(second.conn);
      expect(established).toBe(1);
      expect(connects).toBe(2);
    }
    {
      let established = 0;
      await expect(
        openEnrolledConnection(server, root, candidate, false, {
          connect: () =>
            Promise.reject(new Error("Session ended (update-required)")),
          establish: () => {
            established++;
            return Promise.resolve();
          },
        }),
      ).rejects.toThrow("update-required");
      expect(established).toBe(0);
    }
    {
      let established = 0;
      await expect(
        openEnrolledConnection(server, root, candidate, true, {
          connect: () =>
            Promise.reject(new Error("Session ended (authentication)")),
          establish: () => {
            established++;
            return Promise.resolve();
          },
        }),
      ).rejects.toThrow("authentication");
      expect(established).toBe(0);
    }
  });

  for (const answer of ["Cancel", "Sign in"]) {
    it(`asks about a waiting link after a failed sign-in, and overwrites its key on "${answer}"`, async () => {
      const controls: SignInControl[] = [];
      let shown = Promise.withResolvers<void>();
      class SignInControl extends Control {
        type = "";
        files: File[] = [];
        onchange?: () => void;
        constructor(readonly tag = "") {
          super();
          controls.push(this);
        }
        override get isConnected() {
          return true;
        }
        override setAttribute() {}
        prepend() {}
        focus() {}
        closest() {
          return this;
        }
        override showModal() {
          super.showModal();
          shown.resolve();
        }
      }
      const decoded: Uint8Array[] = [];
      const from = Uint8Array.from;
      const location = new URL("https://shell.invalid/");
      const restore = installGlobals({
        location,
        top: globalThis,
        navigator: { userActivation: { isActive: true } },
        history: {
          replaceState: (_state: unknown, _title: string, url: string) =>
            location.href = url,
        },
        localStorage: { getItem: () => null, setItem() {}, removeItem() {} },
        indexedDB: recordStore(new Map()),
        MutationObserver: class {
          observe() {}
          disconnect() {}
        },
        document: {
          body: new SignInControl(),
          hasFocus: () => true,
          createElement: (tag: string) => new SignInControl(tag),
        },
      });
      const dialogs = () => controls.filter((c) => c.open);
      const press = (label: string) =>
        controls.findLast((c) => c.tag === "button" && c.textContent === label)!
          .onclick!({ isTrusted: true });
      const reports: unknown[] = [];
      const login = deviceLogin(
        { kind: "absent" },
        (error) => reports.push(error),
      );
      try {
        const opening = Promise.withResolvers<void>();
        const socket = Promise.withResolvers<never>();
        let opened = 0;
        const server: Deployment = {
          base: new URL("https://server.invalid/"),
          identity: new SigningKey().did,
          channels: {
            inUse: false,
            open() {
              opened++;
              opening.resolve();
              return socket.promise;
            },
            refresh: () => Promise.resolve(),
            disconnect() {},
            close() {},
          },
        };
        const signed = login.authenticate(
          server,
          () => Promise.resolve(),
          () => Promise.resolve(),
        );
        await shown.promise;
        const file = controls.find((c) => c.type === "file")!;
        file.files = [new File([new Uint8Array(32).fill(1)], "identity.key")];
        file.onchange!();
        await opening.promise;
        expect(dialogs()).toEqual([]);

        shown = Promise.withResolvers();
        const linked = new Uint8Array(32).fill(2);
        location.hash = "k=" +
          linked.toBase64({ alphabet: "base64url", omitPadding: true });
        // Keeps the bytes that the page decodes from the link.
        Uint8Array.from = function (...args: unknown[]) {
          const bytes = Reflect.apply(from, Uint8Array, args);
          if (typeof args[0] === "string") decoded.push(bytes);
          return bytes;
        } as typeof Uint8Array.from;
        globalThis.dispatchEvent(new Event("hashchange"));
        Uint8Array.from = from;
        expect(decoded).toEqual([linked]);
        expect(location.href).toBe("https://shell.invalid/");
        expect(dialogs()).toEqual([]);

        const lost = new Error("The server refused");
        socket.reject(lost);
        await shown.promise;
        expect(reports).toEqual([lost]);
        const [dialog] = dialogs();
        const text = () => dialog.children.map((c) => c.textContent);
        expect(text()).toContain("Sign in with linked key?");
        expect(text()).toContain(
          "Another sign-in link arrived while you were signing in.",
        );
        expect(text()).toContain(new SigningKey(linked).did);
        expect(decoded).toEqual([linked]);
        press(answer);
        if (answer === "Cancel") {
          expect(decoded).toEqual([new Uint8Array(32)]);
          expect(text()).toContain("Sign in on this device");
          press("Cancel");
          await expect(signed).rejects.toThrow("Sign-in canceled");
          expect(opened).toBe(1);
        } else {
          await expect(signed).rejects.toBe(lost);
          expect(decoded).toEqual([new Uint8Array(32)]);
          expect(opened).toBe(2);
        }
        expect(dialogs()).toEqual([]);
        expect(reports).toEqual([lost]);
      } finally {
        Uint8Array.from = from;
        login.dispose();
        restore();
      }
    });
  }

  it("cancels a request for the person's key when the page is drawn again", async () => {
    const body = new DialogControl();
    let changed = () => {};
    const restore = installGlobals({
      MutationObserver: class {
        constructor(callback: () => void) {
          changed = callback;
        }
        observe() {}
        disconnect() {}
      },
      document: { body, createElement: () => new DialogControl() },
    });
    try {
      let answered = false;
      const answer = expect(promptRoot()).rejects
        .toThrow("Authorization canceled").finally(() => answered = true);
      const [dialog] = body.children;
      expect(dialog.open).toBe(true);
      // Another change of the page leaves the request as it is.
      body.append(new DialogControl());
      changed();
      await new Promise((resolve) => setTimeout(resolve));
      expect([dialog.open, answered]).toEqual([true, false]);

      body.replaceChildren();
      changed();
      await answer;
      expect(dialog.open).toBe(false);
    } finally {
      restore();
    }
  });

  it("asks again after a wrong key file or recovery phrase, and accepts the right phrase", async () => {
    const body = new DialogControl();
    const input = new DialogControl();
    const restore = installGlobals({
      MutationObserver: class {
        observe() {}
        disconnect() {}
      },
      document: {
        body,
        createElement: (tag: string) =>
          tag === "textarea" ? input : new DialogControl(),
      },
    });
    try {
      let answered = false;
      const answer = promptRoot().finally(() => answered = true);
      const [dialog] = body.children;
      const text = () => dialog.children.map((c) => c.textContent);
      const press = (label: string) =>
        dialog.children.find((c) => c.onclick && c.textContent === label)!
          .onclick!({ isTrusted: true });
      expect(text()).toContain("Verify your identity");
      expect(text()).not.toContain("Create New Identity");

      const label = dialog.children.find((c) =>
        c.textContent === "Import Key File"
      )!;
      const file = label.children[0] as DialogControl;
      file.files = [new File([new Uint8Array(31)], "identity.key")];
      await file.onchange!();
      expect(text()).toContain("Choose a 32-byte identity key file.");

      press("Use Passphrase");
      expect(text()).not.toContain("Choose a 32-byte identity key file.");
      const { phrase, did } = generateRecoveryPhrase();
      const refusal = "Enter all 24 recovery words.";
      expect(text()).not.toContain(refusal);
      input.value = phrase.split(" ").slice(1).join(" ");
      press("Sign in with passphrase");
      await new Promise((resolve) => setTimeout(resolve));
      expect(text()).toContain(refusal);
      expect([dialog.open, answered]).toEqual([true, false]);

      press("Back");
      expect(text()).toContain("Verify your identity");
      expect(input.value).toBe("");

      press("Use Passphrase");
      input.value = phrase;
      press("Sign in with passphrase");
      expect((await answer).did).toBe(did);
      expect([dialog.open, input.value]).toEqual([false, ""]);
    } finally {
      restore();
    }
  });

  it("overwrites the key of a link that arrives in a frame", () => {
    const seed = new Uint8Array(32).fill(3);
    const from = Uint8Array.from;
    for (const framed of [true, false]) {
      const decoded: Uint8Array[] = [];
      const location = new URL("https://shell.invalid/space");
      location.hash = "k=" +
        seed.toBase64({ alphabet: "base64url", omitPadding: true });
      const restore = installGlobals({
        location,
        top: framed ? {} : globalThis,
        history: {
          replaceState: (_state: unknown, _title: string, url: string) =>
            location.href = url,
        },
      });
      Uint8Array.from = function (...args: unknown[]) {
        const bytes = Reflect.apply(from, Uint8Array, args);
        decoded.push(bytes);
        return bytes;
      } as typeof Uint8Array.from;
      try {
        const link = consumeDeviceLinkFragment();
        expect(link.kind).toBe(framed ? "absent" : "entropy");
        expect(decoded).toEqual([framed ? new Uint8Array(32) : seed]);
        expect(location.href).toBe("https://shell.invalid/space");
      } finally {
        Uint8Array.from = from;
        restore();
      }
    }
  });

  describe("openEnrolledConnection() with a parked personal space", () => {
    /** Signs in while the probe of the space gives `answers`, then the last. */
    function enroll(...answers: ({ kind: string } | Error)[]) {
      const root = new SigningKey();
      let probes = 0;
      let established = 0;
      const connection = {
        socket: { close() {} },
        welcome: { offers: ["base"] },
        driver: {
          resolve() {
            const answer = answers[Math.min(probes++, answers.length - 1)];
            return answer instanceof Error
              ? Promise.reject(answer)
              : Promise.resolve(answer);
          },
        },
      } as unknown as DeviceConnection;
      const result = openEnrolledConnection(
        {
          base: new URL("https://watershed.example/"),
          identity: new SigningKey().did,
        },
        root,
        { principal: root.did } as unknown as DeviceIdentity,
        false,
        {
          connect: () => Promise.resolve(connection),
          establish: () => {
            established++;
            return Promise.resolve();
          },
        },
      );
      return {
        connection,
        result,
        probes: () => probes,
        established: () => established,
      };
    }

    /** Advances the clock from one wait to the next until `result` is there. */
    async function elapse<T>(time: FakeTime, result: Promise<T>) {
      let waiting = true;
      const done = result.finally(() => waiting = false);
      while (waiting) await time.nextAsync();
      return done;
    }

    const waking = { kind: "unavailable", retryAfterMs: 250 };

    it("returns the first connection once the space is awake", async () => {
      using time = new FakeTime();
      const { connection, result, probes, established } = enroll(
        new DirectoryBusy(),
        waking,
        new DirectoryBusy(),
        { kind: "found" },
      );
      expect(await elapse(time, result)).toBe(connection);
      expect(probes()).toBe(4);
      expect(established()).toBe(0);
    });

    for (const answer of [new DirectoryBusy(), waking]) {
      const name = answer instanceof Error ? "busy" : answer.kind;
      it(`throws \`DirectoryBusy\` if the space stays \`${name}\``, async () => {
        using time = new FakeTime();
        const { result, probes, established } = enroll(answer);
        const failed = await elapse(time, result.catch((error) => error));
        expect(failed).toBeInstanceOf(DirectoryBusy);
        expect(probes()).toBeGreaterThan(2);
        expect(established()).toBe(0);
      });
    }
  });

  it("reuses a valid stored device and clears pending link entropy in deviceLogin", async () => {
    const restore = installGlobals({
      location: new URL("https://shell.invalid/"),
      localStorage: {
        getItem: () => null,
        setItem() {},
        removeItem() {},
      },
    });
    try {
      const entropy = new Uint8Array([1, 2, 3, 4]);
      const login = deviceLogin({ kind: "entropy", entropy }, () => {});
      login.discardPending();
      expect([...entropy]).toEqual([0, 0, 0, 0]);

      const root = new SigningKey();
      const identity = new SigningKey().did;
      const device = await DeviceIdentity.link(
        localStorage,
        () => Promise.resolve(root),
        identity,
        { lifetimeMs: 7n * 24n * 60n * 60n * 1000n },
        () => Promise.resolve(),
      );
      const server = {
        authority: "server.invalid",
        endpoint: "wss://server.invalid/api/storage/memory",
        identity,
        now: () => BigInt(Date.now()),
      } as unknown as Deployment;

      const signed = await login.authenticate(
        server,
        () => Promise.resolve(),
        () => Promise.resolve(),
      );
      expect(signed.device.principal).toBe(device.principal);
      expect(signed.connection).toBeUndefined();
      login.dispose();
    } finally {
      restore();
    }
  });
});
