/**
 * What a person confirms or sends in the shell: roles, a restored space, a
 * decision about a proposal, and files. `cf` asks a person at a terminal for
 * the first ones, so the check uses the client that the browser tests use.
 */

import { parseDid, SigningKey } from "@commonfabric/identity/principal";

import {
  DirectoryBusy,
  RowDriver,
} from "../../runtime/client/src/driver/mod.ts";
import {
  authenticateSocket,
  sessionSocket,
} from "../../runtime/client/src/host/transport.ts";
import {
  decodeRows,
  decodeServerMessage,
  encodeMessage,
  type EventOutcome,
  type FirstMessage,
  type ResultValue,
  spaceArguments,
  spaceVerbs,
} from "../../runtime/client/src/protocol/mod.ts";
import { fileSession } from "../../runtime/client/src/render/files.ts";
import { templateEvidence } from "../../runtime/client/src/trusted/interaction.ts";
import { gesturePayload } from "../../runtime/client/src/trusted/review.ts";
import { Busy, patiently } from "./cf.ts";

/** The roles that a grant can give, by the number that the server stores. */
export const ROLES = { sender: 0, reader: 1, writer: 2, owner: 3 } as const;

/** A running deployment and the owner who acts on it. */
export interface Owner {
  /** The HTTP origin of the server. */
  readonly origin: string;
  /** The identifier of the server, from its `server.json`. */
  readonly deployment: string;
  /** The seed of the owner's key. */
  readonly seed: Uint8Array<ArrayBuffer>;
}

/** The identifier, in hex, of the space that `address` names. */
export function spaceOf(address: string): string {
  const space = parseDid(address.split("/")[3]);
  if (!space) throw new Error(`Not the address of a space: ${address}`);
  return space.toHex();
}

/** The identifier of the instance that `address` names. */
function instanceOf(address: string): string {
  return address.split(":").at(-1)!;
}

/** Runs `act` with a session of `owner` in the space that `address` names. */
function inSpace<T>(
  { origin, deployment, seed }: Owner,
  address: string,
  act: (driver: RowDriver) => Promise<T>,
): Promise<T> {
  return patiently(async () => {
    const driver = await RowDriver.connectDirectory(
      origin,
      new SigningKey(seed),
      deployment,
      spaceOf(address),
    );
    try {
      return await act(driver);
    } catch (error) {
      if (error instanceof DirectoryBusy) throw new Busy(address);
      throw error;
    } finally {
      driver.close();
    }
  });
}

/** Throws unless the server committed `action`. */
function committed(action: string, outcome?: EventOutcome) {
  if (outcome?.kind === "committed") return;
  if (outcome?.kind === "refused" && outcome.reason.class === "unavailable") {
    throw new Busy(action);
  }
  throw new Error(`${action} was not made: ${Deno.inspect(outcome)}`);
}

/** Gives `subject`, a DID or `everyone`, a role in the space at `address`. */
export async function grant(
  owner: Owner,
  address: string,
  subject: string,
  role: keyof typeof ROLES,
): Promise<void> {
  const value = subject === "everyone" ? new Uint8Array() : parseDid(subject);
  if (!value) throw new Error(`Not a DID: ${subject}`);
  await inSpace(owner, address, async (driver) => {
    const found = await driver.resolve(`${address}/~space`);
    if (found.kind !== "found" || found.target.kind !== "instance") {
      throw new Error(`${address} has no space instance`);
    }
    const outcome = await driver.reviewSpace(
      {
        instance: found.entity,
        planHash: found.target.plan,
        handler: spaceVerbs.grant,
      },
      spaceArguments(
        new Map([
          [1, { kind: "bytes", value }],
          [2, { kind: "enum", value: ROLES[role] }],
        ]),
      ),
      () => Promise.resolve(true),
    );
    committed(`The grant of ${role}`, outcome);
  });
}

/** Restores the space at `address` to what it held at `position`. */
export async function recover(
  owner: Owner,
  address: string,
  position: number,
): Promise<void> {
  await inSpace(
    owner,
    address,
    (driver) => driver.recover(BigInt(position), () => true),
  );
}

/** The decision about one proposal of an agent. */
export interface Decision {
  readonly verb: "approve" | "reject";
  readonly proposalId: string;
  /** The identifier that the decision and its event get. */
  readonly settlement: string;
}

/** Decides about a proposal in the inbox at `address`, as the shell does. */
export async function decide(
  owner: Owner,
  address: string,
  { verb, proposalId, settlement }: Decision,
): Promise<void> {
  const instance = instanceOf(address);
  await inSpace(owner, address, async (driver) => {
    const { planHash, exports } = await driver.describe(instance);
    const called = exports.find((e) => e.kind === "verb" && e.name === verb);
    const shown = exports.find((e) =>
      e.kind !== "verb" && e.name === "proposals"
    );
    if (called?.kind !== "verb" || called.event.kind !== "record" || !shown) {
      throw new Error(`The inbox has no verb ${verb}`);
    }
    const first = await driver.subscribe(1, undefined, {
      instance,
      view: shown.id,
      once: true,
    });
    if (first.kind !== "first") throw new Error("The inbox shows no proposals");
    const values: Record<string, string> = { proposalId, settlement };
    const args = new Map<number, ResultValue>(
      called.event.fields.map(({ id, name }) => [
        id,
        { kind: "text", value: values[name] },
      ]),
    );
    const { space, user } = first.positions;
    const createdAtMs = Date.now();
    const payload = gesturePayload(
      {
        plan_hash: planHash,
        template_hash: planHash,
        action_node: String(called.id),
        instance,
        owning_row: instance,
        positions: {
          space: Number(space),
          ...(user !== undefined && { user: Number(user) }),
        },
        disclosed_bindings: {},
        inputs: Object.keys(values),
        nonce: crypto.getRandomValues(new Uint8Array(32)).toHex(),
      },
      values,
      createdAtMs,
    );
    const evidence = templateEvidence(
      { seq: first.seq, bindings: [] },
      { subId: 1, view: shown.id },
      first.positions,
      payload,
    );
    const event = driver.event(called.id, spaceArguments(args), settlement, {
      instance,
      planHash,
      evidence,
    });
    // The server compares the time in the payload with the time of the event.
    const outcome = await driver.invoke({ ...event, createdAtMs });
    committed("The decision", outcome);
  });
}

/** Runs `act` with the socket and the access token of a signed session. */
async function withToken<T>(
  { origin, deployment, seed }: Owner,
  act: (token: string, socket: WebSocket) => Promise<T>,
): Promise<T> {
  const socket = await sessionSocket(origin, deployment);
  try {
    const { token } = await authenticateSocket(socket, {
      identity: deployment,
      key: new SigningKey(seed),
    });
    return await act(token.toHex(), socket);
  } finally {
    socket.close();
  }
}

/** Sends a text file and returns what a call passes on as the file. */
export function upload(
  owner: Owner,
  address: string,
  text: string,
): Promise<Record<string, unknown>> {
  return send(owner, address, "/api/upload", "text/plain", text);
}

/**
 * Has the server download the picture at `picture` and returns what a call
 * passes on as the file.
 */
export function uploadFrom(
  owner: Owner,
  address: string,
  picture: string,
): Promise<Record<string, unknown>> {
  const body = JSON.stringify({ address: picture });
  return send(owner, address, "/api/upload/address", "application/json", body);
}

/** Asks the server at `path` to store a file in the space of `address`. */
function send(
  owner: Owner,
  address: string,
  path: string,
  type: string,
  body: string,
): Promise<Record<string, unknown>> {
  return withToken(owner, async (token) => {
    const response = await fetch(new URL(path, owner.origin), {
      method: "POST",
      headers: {
        "Authorization": `Bearer ${token}`,
        "Content-Type": type,
        "X-CF-Space": spaceOf(address),
      },
      body,
      signal: AbortSignal.timeout(40_000),
    });
    if (!response.ok) {
      const text = await response.text();
      throw new Error(`The upload was refused: ${response.status} ${text}`);
    }
    return response.json();
  });
}

/** How many rows `download()` can read. The check stores fewer files. */
const FILES = 50;

/** Fetches every file that the list `name` of an instance shows, as text. */
export async function download(
  owner: Owner,
  address: string,
  name: string,
): Promise<string[]> {
  const instance = instanceOf(address);
  const description = await inSpace(
    owner,
    address,
    (driver) => driver.describe(instance),
  );
  const view = description.exports.find((e) =>
    e.kind !== "verb" && e.name === name
  );
  if (!view) throw new Error(`The instance has no list ${name}`);
  return withToken(owner, async (token, socket) => {
    const space = spaceOf(address);
    const files = fileSession(
      new URL(owner.origin),
      () => token,
      space,
      instance,
      // The server finishes this list, so it knows each file by its place.
      () => false,
    );
    const first = Promise.withResolvers<FirstMessage>();
    socket.addEventListener("message", ({ data }) => {
      const message = decodeServerMessage(new Uint8Array(data));
      if (message.kind === "first") first.resolve(message);
      else first.reject(new Error(`Expected rows, got ${message.kind}`));
    });
    socket.addEventListener("close", () => first.reject(new Error("Closed")));
    socket.send(encodeMessage({
      kind: "subscribe",
      subId: 1,
      requestId: 1,
      space,
      instance,
      view: view.id,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: FILES },
      heldPlanHashes: [],
      includeChanges: false,
    }));
    const { edits } = decodeRows(await first.promise, 1, description);
    if (edits.length >= FILES) throw new Error("The list is too long to read");
    return Promise.all(edits.flatMap((edit) => {
      if (edit.kind !== "update") return [];
      return [...edit.fields].map(async ([column]) => {
        const location = { view: view.id, row: edit.id, column };
        const blob = await files.read(location, AbortSignal.timeout(20_000));
        return blob.text();
      });
    }));
  });
}
