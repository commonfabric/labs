/** Trusted space proposals and resumable installation of a room from its source. */

import { isPlainObject } from "@commonfabric/js-values/types";
import {
  createRoom,
  describeSettled,
  type DeviceConnection,
  type DeviceIdentity,
  didFromDigest,
  invokeSettled,
  newSpace,
  resolveSettled,
  spaceDigest,
  spaceRun,
  stagedFollowRelease,
} from "@commonfabric/lib-shell/row";
import {
  type Bytes,
  FrameWriter,
  type Genesis,
  readSpaceArguments,
  type ResultValue,
  spaceArguments,
  spaceVerbs,
  type StructuralType,
} from "@commonfabric/client/protocol";

import { RowUnavailable } from "../../../client/src/driver/mod.ts";
import {
  decodeStoredStatement,
  type SignedStatement,
  verifyStatement,
} from "../../../client/src/identity/mod.ts";
import { writeValue } from "../../../client/src/protocol/outcome.ts";
import { action, element } from "./controls.ts";
import type { PersonalDirectory } from "./directory.ts";
import {
  endLeave,
  joinRowSpace,
  leaveRowSpace,
  leaveRuns,
  type MembershipTarget,
  resumeRun,
  stepId,
} from "./leave.ts";
import {
  committed,
  creationError,
  installed as checkInstallation,
  reviewMembership,
  reviewRows,
} from "./members.ts";
import {
  type Connect,
  directoryFor,
  localSpace,
  membershipSubject,
  membershipTarget,
  ownEntry,
  singleton,
} from "./membership.ts";

const roles = ["sender", "reader", "writer", "owner"];
type Grant = { subject: string; role: string };
type Input = { id: number; value: string | number | boolean };
type Origin = {
  address: string;
  instance: string;
  planHash: string;
  verb: string;
};
type Room = {
  act: "create";
  origin: Origin;
  genesis: Genesis;
  source: string;
  planHash: string;
  lineage: string;
  release?: { publisher: string; number: string };
  subjects: Grant[];
  bindings: Input[];
};
type Change = {
  act: "leave" | "delete" | "grant" | "revoke";
  origin: Origin;
  did: string;
  subject: string;
  role: string;
  membership?: string;
};
/** A change whose person was a member when they confirmed it. */
type Leave = Change & { membership: string };
type Proofs = Awaited<ReturnType<DeviceIdentity["reviewBatch"]>>;
const bytes = (hex: string): ResultValue => ({
  kind: "bytes",
  value: Uint8Array.fromHex(hex),
});
const fields = (...pairs: [number, ResultValue][]) =>
  spaceArguments(new Map(pairs));
const rootAddress = (did: string) => `cf://${location.host}/${did}/~root`;

function parseSubject(value: unknown): string {
  if (typeof value !== "string") throw new Error("Invalid membership subject");
  if (value !== "everyone") spaceDigest(value);
  return value;
}

function grant(value: unknown, role: unknown): Grant {
  const subject = parseSubject(value);
  if (typeof role !== "string" || !roles.includes(role)) {
    throw new Error("Invalid membership role");
  }
  if (subject === "everyone" && role === "owner") {
    throw new Error("Only an individual principal can be an owner.");
  }
  return { subject, role };
}

function subjectBytes(subject: string) {
  return bytes(subject === "everyone" ? "" : spaceDigest(subject));
}

function grantArgs({ subject, role }: Grant) {
  return fields([1, subjectBytes(subject)], [2, {
    kind: "enum",
    value: roles.indexOf(role),
  }]);
}

/** Derives the displayed terms from the exact record the device signs. */
function reviewTerms(args: Bytes, revokedRole?: string): Grant {
  const record = readSpaceArguments(args);
  const subject = record.get(1), role = record.get(2);
  if (subject?.kind !== "bytes") throw new Error("Invalid membership subject");
  const name = membershipSubject(subject.value);
  // Revoke carries only the subject. Its role comes from the members view.
  if (role === undefined) return grant(name, revokedRole);
  if (role.kind !== "enum") throw new Error("Invalid membership role");
  return grant(name, roles[role.value]);
}

/** SPACE-18 includes existing data in the audience of a read grant. */
function grantDisclosure({ subject, role }: Grant) {
  const scope = subject === "everyone"
    ? `Everyone (any authenticated user on this deployment) will have ${role} access to this space. `
    : "";
  return scope +
    (role === "sender"
      ? "Sender access allows sending events without granting read access."
      : "Readers, writers and owners can read everything available to space members, including existing data.");
}

async function admin(
  connection: DeviceConnection,
  handler: number,
  args: Bytes,
  event: string,
) {
  const { driver } = connection;
  const instance = await driver.spaceInstance();
  committed(
    await driver.invoke(
      driver.event(handler, args, event, { instance }),
    ),
  );
}

async function resolve(connect: Connect, address: string) {
  const did = localSpace(address);
  const { driver } = await connect(did);
  const target = await resolveSettled(driver, address);
  if (
    target.kind !== "found" || target.space !== spaceDigest(did) ||
    target.target.kind !== "instance"
  ) {
    const Problem = target.kind === "unavailable" ? Error : NoResultVerb;
    throw new Problem("Instance unavailable");
  }
  return {
    driver,
    instance: target.entity,
    api: await describeSettled(driver, target.entity).catch((error) => {
      if (error instanceof RowUnavailable) {
        throw new NoResultVerb(error.message);
      }
      throw error;
    }),
  };
}

async function callback(connect: Connect, proposal: Room | Change) {
  const { origin } = proposal;
  const { driver, api, instance } = await resolve(connect, origin.address);
  const verb = api.exports.find((e) =>
    !e.origin && e.name === origin.verb && e.kind === "verb"
  );
  if (
    instance !== origin.instance || api.planHash !== origin.planHash ||
    verb?.kind !== "verb" || verb.needsPerson || verb.callable === "doesNotMeet"
  ) {
    throw new NoResultVerb("Space result verb unavailable");
  }
  const subjects = proposal.act === "create" ? proposal.subjects : undefined;
  const change = proposal.act === "grant" || proposal.act === "revoke"
    ? proposal
    : undefined;
  // Field 1 holds the subject in a member and the member list in a room.
  const list = subjects && verb.event.kind === "record"
    ? verb.event.fields.find((f) => f.id === 1)?.type
    : undefined;
  const memberType = subjects
    ? (list?.kind === "array" ? list.element : undefined)
    : verb.event;
  const subjectType = memberType?.kind === "record"
    ? memberType.fields.find((f) => f.id === 1)?.type
    : undefined;
  const asText = subjectType?.kind === "scalar" &&
    subjectType.name === "string";
  if (
    !asText && (change?.subject === "everyone" ||
      subjects?.some((g) => g.subject === "everyone"))
  ) {
    throw new Error("A result verb for everyone must accept a string subject.");
  }
  const optional = (name: string) =>
    verb.event.kind === "record"
      ? verb.event.fields.find((f) => f.name === name && f.optional)
      : undefined;
  const isScalar = (type: StructuralType | undefined, name: string) =>
    type?.kind === "scalar" && type.name === name;
  // A run can finish long after the view that proposed it has changed, so the
  // verb can ask for the text that this run gave the new root.
  const inputs = proposal.act === "create" ? optional("texts") : undefined;
  const entry = inputs?.type.kind === "array" &&
      inputs.type.element.kind === "record"
    ? inputs.type.element.fields
    : undefined;
  const inputId = entry?.find((f) =>
    f.name === "id" && isScalar(f.type, "number")
  );
  const inputValue = entry?.find((f) =>
    f.name === "value" && isScalar(f.type, "string")
  );
  return async (event: string, root?: string) => {
    const w = new FrameWriter("payload");
    const text = (s: string, principal = false) => {
      w.u8(principal ? 23 : 4);
      w.text(s);
    };
    const fieldsInOrder = (fields: [number, () => void][]) => {
      for (const [id, write] of fields.toSorted(([a], [b]) => a - b)) {
        w.u32(id);
        write();
      }
    };
    const member = (g: Grant) => {
      w.u32(2);
      w.u32(0);
      text(g.role);
      w.u32(1);
      text(g.subject, !asText);
    };
    if (root && subjects) {
      // Resolve on the callback session so the server knows the destination
      // was delivered to this person before admitting the reference.
      const reference = optional("target");
      const target = reference?.type.kind === "instance"
        ? reference
        : undefined;
      const room = target && await resolveSettled(driver, root);
      if (
        room &&
        (room.kind !== "found" || room.target.kind !== "instance" ||
          room.space !== spaceDigest(localSpace(root)))
      ) {
        throw new Error("Room unavailable");
      }
      const extras: [number, () => void][] = [];
      if (target && room?.kind === "found") {
        const { space, entity } = room;
        extras.push([target.id, () => {
          w.u8(29);
          w.bytes(Uint8Array.fromHex(space));
          w.bytes(Uint8Array.fromHex(entity));
        }]);
      }
      if (
        proposal.act === "create" && inputs && inputId && inputValue &&
        entry?.length === 2
      ) {
        const texts = proposal.bindings.flatMap(({ id, value }) =>
          typeof value === "string" ? [{ id, value }] : []
        );
        extras.push([inputs.id, () => {
          w.u8(8);
          w.u32(texts.length);
          for (const { id, value } of texts) {
            const fields: [number, () => void][] = [
              [inputId.id, () => {
                w.u8(3);
                w.f64(id);
              }],
              [inputValue.id, () => text(value)],
            ];
            w.u8(9);
            w.u32(fields.length);
            fieldsInOrder(fields);
          }
        }]);
      }
      w.u32(2 + extras.length);
      w.u32(0);
      text(root);
      w.u32(1);
      w.u8(8);
      w.u32(subjects.length);
      for (const g of subjects) {
        w.u8(9);
        member(g);
      }
      fieldsInOrder(extras);
    } else if (change) member(change);
    else w.u32(0);
    const outcome = await invokeSettled(
      driver,
      driver.event(verb.id, w.finish(), event, {
        instance,
        planHash: api.planHash,
      }),
    );
    // `invokeSettled` returns a rejection for this reason only when it gives up.
    const later = outcome.kind === "rejected" &&
      outcome.reason.class === "unavailable";
    if (
      !later && (outcome.kind === "refused" || outcome.kind === "rejected")
    ) {
      throw new NoResultVerb("Space result verb " + outcome.kind);
    }
    committed(outcome);
  };
}

async function* catalog(connection: DeviceConnection, view: number) {
  const { driver } = connection;
  const instance = await driver.spaceInstance();
  const api = await driver.describe(instance);
  if (!api.exports.some((e) => e.kind !== "verb" && e.id === view)) return;
  for await (const row of reviewRows(driver, api, instance, view)) {
    yield (index: number) => {
      const value = row.fields.get(index)?.value;
      return value?.kind === "bytes"
        ? value.value.toHex()
        : value?.kind === "bool"
        ? value.value
        : undefined;
    };
  }
}

function roomArguments(
  principal: string,
  subjects: unknown = [],
  bindings: unknown = [],
) {
  if (!Array.isArray(subjects) || !Array.isArray(bindings)) {
    throw new Error("Invalid room proposal");
  }
  const grants = subjects.map((row: unknown) => {
    if (!isPlainObject(row)) throw new Error("Invalid subject");
    let subject = row.subject ?? row[1];
    // The compiled list uses the case order of `Ty::space_subject()`.
    if (isPlainObject(subject)) {
      const { tag, payload } = subject;
      if (tag !== (payload === "everyone" ? 1 : 0)) {
        throw new Error("Invalid membership subject");
      }
      subject = payload;
    }
    return grant(subject, row.role ?? row[0]);
  });
  if (
    new Set(grants.map((g) => g.subject)).size !== grants.length ||
    grants.some((g) => g.subject === principal)
  ) throw new Error("Duplicate member or creator");
  const inputs = bindings.map((row: unknown) => {
    if (!isPlainObject(row)) throw new Error("Invalid binding");
    const id = row.id ?? row[0], value = row.value ?? row[1];
    if (
      typeof id !== "number" || !Number.isInteger(id) || id < 0 ||
      id > 0xffff_ffff ||
      (typeof value !== "string" && typeof value !== "boolean" &&
        (typeof value !== "number" || !Number.isFinite(value)))
    ) throw new Error("Invalid input");
    return { id, value };
  });
  if (new Set(inputs.map((i) => i.id)).size !== inputs.length) {
    throw new Error("Duplicate binding");
  }
  return { grants, inputs };
}

/** A reader can see releases for this lineage without the owner's catalog. */
async function publishedRoot(
  driver: DeviceConnection["driver"],
  source: string,
  lineage: string,
  plan: string,
): Promise<Room["release"]> {
  const instance = await driver.spaceInstance();
  const api = await driver.describe(instance);
  const args = new FrameWriter("payload");
  args.u32(1);
  writeValue(args, bytes(lineage));
  let previous: SignedStatement | undefined;
  let release: Room["release"];
  let number = 0n;
  try {
    for await (
      const row of reviewRows(driver, api, instance, 16, args.finish())
    ) {
      const value = row.fields.get(1)?.value;
      const recorded = row.fields.get(2)?.value;
      if (value?.kind !== "bytes" || recorded?.kind !== "int") {
        throw new Error("Invalid publication");
      }
      const signed = decodeStoredStatement(value.value);
      const s = signed.statement;
      if (
        !("action" in s) || s.sourceSpace !== source ||
        s.lineage.toHex() !== lineage
      ) {
        throw new Error("Unexpected publication");
      }
      verifyStatement(signed, previous, s.publisher, recorded.value);
      previous = signed;
      if (s.action.kind === "release" && s.action.plan.toHex() === plan) {
        number = s.number;
        const position = new FrameWriter("payload");
        position.u64(number);
        release = {
          publisher: spaceDigest(s.publisher),
          number: position.finish().toHex(),
        };
      } else if (
        s.action.kind === "deprecate" ||
        (s.action.kind === "retract" && s.action.target === number)
      ) {
        release = undefined;
      } else if (s.action.kind === "hand-over" && release) {
        release.publisher = spaceDigest(s.action.successor);
      }
    }
  } catch (error) {
    if (!(error instanceof RowUnavailable) || previous) throw error;
  }
  return release;
}

/** Waits for a follow row in view 17 to stage a release number. */
async function stagedReleaseNumber(
  driver: DeviceConnection["driver"],
  lineage: string,
  source: string,
  publisher: string,
): Promise<string> {
  const instance = await driver.spaceInstance();
  const number = await stagedFollowRelease(
    driver,
    instance,
    { kind: "match", lineage, source, publisher },
  );
  return number.value.toHex();
}

async function roomProposal(
  connect: Connect,
  principal: string,
  origin: Origin,
  input: Readonly<Record<string, unknown>>,
  deploymentIdentity?: string,
): Promise<Room> {
  if (typeof input.root !== "string") throw new Error("Choose a root pattern");
  const { grants, inputs } = roomArguments(
    principal,
    input.subjects,
    input.bindings,
  );
  if (/^[0-9a-f]{64}$/.test(input.root)) {
    if (!deploymentIdentity) {
      throw new Error("Deployment identity required for system lineage root.");
    }
    return {
      act: "create",
      origin,
      source: `cf://${location.host}/${deploymentIdentity}/~space`,
      planHash: "",
      lineage: input.root,
      release: {
        publisher: spaceDigest(deploymentIdentity),
        number: "",
      },
      subjects: grants,
      bindings: inputs,
      genesis: newSpace(principal, input.root),
    };
  }
  const source = input.root;
  const { driver, api: { lineage, planHash } } = await resolve(connect, source);
  const release = await publishedRoot(
    driver,
    localSpace(source),
    lineage,
    planHash,
  );
  if (!release && (await driver.source(planHash)).result.kind !== "found") {
    throw new Error(
      "This room requires a published release or permission to read the root pattern's source.",
    );
  }
  return {
    act: "create",
    origin,
    source,
    planHash,
    lineage,
    release,
    subjects: grants,
    bindings: inputs,
    genesis: newSpace(principal, lineage),
  };
}

/**
 * Whether the plan at the end of `succession` is what the space's server made
 * from the source of `plan` (LIFE-99). View 8 lists the replacements, each as
 * the old plan, the new one and a byte, which is two if the server compiled the
 * new plan from the source of the old one.
 */
export function isRecompiled(succession: string, plan: string): boolean {
  let same = false;
  for (let at = 0; at < succession.length; at += 130) {
    const old = succession.slice(at, at + 64);
    same = (same || old === plan) &&
      succession.slice(at + 128, at + 130) === "02";
  }
  return same;
}

/**
 * Whether the space runs `plan`, or what its server made from the same source.
 * Returns nothing if `lineage` is not installed.
 */
export async function runs(
  connection: DeviceConnection,
  lineage: string,
  plan: string,
): Promise<boolean | undefined> {
  let result: boolean | undefined;
  for await (const field of catalog(connection, 8)) {
    if (field(1) !== lineage) continue;
    const succession = field(6);
    result = field(2) === plan ||
      typeof succession === "string" && isRecompiled(succession, plan);
  }
  return result;
}

async function install(
  connect: Connect,
  room: Room,
  did: string,
  id: (name: string) => string,
) {
  const connection = await connect(did);
  const { driver } = connection;
  const { lineage, release, planHash } = room;
  const source = localSpace(room.source);
  const running = await runs(connection, lineage, planHash);
  if (planHash && running === false) throw new Error("Room plan changed");
  const installed = running !== undefined;
  if (!installed && release) {
    let follows = false;
    for await (const field of catalog(connection, 17)) {
      if (
        field(3) === true && field(4) === lineage &&
        field(5) === spaceDigest(source) && field(6) === release.publisher
      ) follows = true;
    }
    if (!follows) {
      await admin(
        connection,
        25,
        fields(
          [1, bytes(lineage)],
          [2, bytes(spaceDigest(source))],
          [3, bytes(release.publisher)],
          [4, { kind: "enum", value: 1 }],
          [5, bytes("00".repeat(8))],
          [6, { kind: "bool", value: false }],
        ),
        id("follow"),
      );
    }
    const number = release.number || await stagedReleaseNumber(
      driver,
      lineage,
      spaceDigest(source),
      release.publisher,
    );
    await admin(
      connection,
      27,
      fields([1, bytes(lineage)], [2, bytes(number)]),
      id("apply"),
    );
  } else if (!installed) {
    const original = await resolve(connect, room.source);
    const bundle = (await original.driver.source(planHash)).result;
    if (bundle.kind !== "found" || bundle.planHash !== planHash) {
      throw new Error("Source unavailable");
    }
    const { result } = await driver.save(bundle, "check", planHash, {
      condition: { kind: "first" },
      clientEventId: id("save"),
    });
    checkInstallation(result);
  }
  const address = rootAddress(did);
  const current = await driver.resolve(address);
  if (current.kind === "notFound") {
    await admin(
      connection,
      spaceVerbs.instantiate,
      fields(
        [1, bytes(lineage)],
        [2, {
          kind: "record",
          fields: new Map(
            room.bindings.map((
              { id, value },
            ): [number, ResultValue] => [
              id,
              typeof value === "string"
                ? { kind: "text", value }
                : typeof value === "boolean"
                ? { kind: "bool", value }
                : { kind: "number", value },
            ]),
          ),
        }],
        [3, { kind: "bool", value: true }],
      ),
      id("instantiate"),
    );
  }
  const root = await resolve(connect, address);
  if (
    root.api.lineage !== lineage ||
    (planHash && root.api.planHash !== planHash &&
      !await runs(connection, lineage, planHash))
  ) {
    throw new Error("Room root changed");
  }
  return address;
}

async function members(connection: DeviceConnection) {
  const { driver } = connection;
  const instance = await driver.spaceInstance();
  const api = await driver.describe(instance);
  const result = new Map<string, string>();
  for await (const row of reviewRows(driver, api, instance, 3)) {
    const subject = row.fields.get(1)?.value, role = row.fields.get(2)?.value;
    if (subject?.kind !== "bytes" || role?.kind !== "enum") {
      throw new Error("Invalid membership");
    }
    const name = membershipSubject(subject.value);
    if (name !== undefined) result.set(name, roles[role.value]);
  }
  return result;
}

async function confirmRoom(
  device: DeviceIdentity,
  room: Room,
  grants: Grant[],
  fresh: boolean,
) {
  const actions = grants.map((g) => ({
    space: room.genesis.space,
    verbId: spaceVerbs.grant,
    arguments: grantArgs(g),
  }));
  const terms = actions.map((action) => reviewTerms(action.arguments));
  const details = JSON.stringify(
    {
      space: didFromDigest(Uint8Array.fromHex(room.genesis.space)),
      root: room.source,
      lineage: room.lineage,
      plan: room.planHash,
      release: room.release,
      bindings: room.bindings,
      grants: terms,
      result: room.origin,
    },
    null,
    2,
  );
  return await device.reviewBatch(
    actions,
    fresh ? "Create space" : "Confirm remaining grants",
    [...new Set(terms.map(grantDisclosure)), details].join("\n"),
  );
}

async function driveRoom(
  device: DeviceIdentity,
  connect: Connect,
  home: PersonalDirectory,
  runId: string,
  room: Room,
  initial?: Proofs,
) {
  const principal = device.principal;
  const did = didFromDigest(Uint8Array.fromHex(room.genesis.space));
  const grants = new Map(room.subjects.map((g) => [g.subject, g]));
  const proofs = new Map<string, Proofs[number]>();
  if (initial) {
    room.subjects.forEach((g, i) => proofs.set(g.subject, initial[i]));
  }
  // Only individual principals have a Home to receive an offer.
  const recipients = [...grants.keys()].filter((s) => s !== "everyone");
  try {
    await createRoom(home, runId, recipients, {
      async create() {
        const connection = await connect(principal);
        const response = await connection.exchange({
          kind: "create",
          requestId: connection.nextRequest(),
          genesis: room.genesis,
        });
        if (response.kind !== "created") {
          throw new Error("Unexpected creation reply");
        }
        if (response.result.kind !== "created") {
          throw creationError(response.result.kind);
        }
        if (response.result.space !== room.genesis.space) {
          throw new Error("Unexpected space");
        }
      },
      install: (id) => install(connect, room, did, id),
      async remaining() {
        const current = await members(await connect(did));
        return [...grants.keys()].filter((s) =>
          current.get(s) !== grants.get(s)!.role
        );
      },
      async review(subjects) {
        if (initial) return;
        const reviewed = await confirmRoom(
          device,
          room,
          subjects.map((s) => grants.get(s)!),
          false,
        );
        subjects.forEach((s, i) => proofs.set(s, reviewed[i]));
      },
      async grant(s, event) {
        const proof = proofs.get(s)!;
        committed(
          await (await connect(did)).driver.invokeReviewed(proof, event),
        );
      },
      async record(event) {
        const { driver } = await connect(did);
        const target = membershipTarget(
          driver,
          principal,
          location.host,
          did,
          await driver.spaceInstance(),
        );
        const entry = await target.me();
        if (!entry) throw new Error("Missing creator membership");
        if (
          !(await home.spaces()).some((s) =>
            s.did === did && s.membershipId === entry.membershipId
          )
        ) await joinRowSpace(target, home, "", undefined, event);
      },
      async offer(subject, root, event) {
        const directory = await directoryFor(connect, principal, subject);
        await directory.offer(
          did,
          await (await connect(did)).driver.spaceInstance(),
          "",
          root,
          event,
        );
      },
      async callback(root, event) {
        await (await callback(connect, room))(event, root);
      },
    });
  } finally {
    for (const proof of proofs.values()) proof.dispose();
  }
}

async function changeProposal(
  device: DeviceIdentity,
  connect: Connect,
  origin: Origin,
  input: Readonly<Record<string, unknown>>,
): Promise<Change | undefined> {
  const { act } = input;
  if (
    act !== "leave" && act !== "grant" && act !== "revoke" && act !== "delete"
  ) throw new Error("Unknown space act");
  const proposed = act === "grant"
    ? grant(input.subject, input.role)
    : undefined;
  const did = input.space === undefined
    ? localSpace(origin.address)
    : localSpace(String(input.space));
  const connection = await connect(did);
  const { driver } = connection;
  const instance = await driver.spaceInstance();
  const me = singleton(await driver.read(1, { instance }));
  const role = me.get(1)?.value;
  const entry = ownEntry(me);
  if (role?.kind !== "enum" || (act === "leave" ? !entry : role.value !== 3)) {
    return;
  }
  const subject = act === "revoke"
    ? parseSubject(input.subject)
    : device.principal;
  const member = proposed ?? grant(
    subject,
    act === "revoke"
      ? (await members(connection)).get(subject)
      : roles[role.value],
  );
  return {
    act,
    origin,
    did,
    ...member,
    membership: entry?.membershipId,
  };
}

async function confirmChange(
  connection: DeviceConnection,
  device: DeviceIdentity,
  change: Change,
) {
  const { did, act } = change;
  const space = spaceDigest(did);
  const { driver } = connection;
  const instance = await driver.spaceInstance();
  const details = [
    did,
    "Result verb " + change.origin.verb + " on " + change.origin.address,
  ];
  const args = act === "grant"
    ? grantArgs(change)
    : act === "revoke"
    ? fields([1, subjectBytes(change.subject)])
    : fields([1, bytes(space)]);
  if (act === "grant" || act === "revoke") {
    const { subject, role } = reviewTerms(
      args,
      act === "revoke" ? change.role : undefined,
    );
    if (act === "grant") {
      details.unshift(grantDisclosure({ subject, role }));
    } else if (subject === "everyone") {
      details.unshift(
        `Revoke ${role} access for everyone (any authenticated user on this deployment). Individual grants remain in effect.`,
      );
    }
    details.push(
      await reviewMembership(
        driver,
        await driver.describe(instance),
        instance,
        subject,
        act === "grant" ? role : undefined,
        act === "revoke" ? role : undefined,
      ),
    );
  }
  if (act === "delete") details.push("Delete this space for all members.");
  return await device.reviewBatch(
    act === "leave" ? [] : [{
      space,
      verbId: spaceVerbs[act],
      arguments: args,
    }],
    "Confirm space action — " + act,
    details.join("\n"),
  );
}

async function driveChange(
  device: DeviceIdentity,
  connect: Connect,
  home: PersonalDirectory,
  runId: string,
  change: Change,
  initial?: Proofs,
) {
  const run = await spaceRun(home, runId);
  const { act, did, origin, subject } = change;
  const connection = await connect(did);
  const before = localSpace(origin.address) === did &&
    (act === "leave" || act === "delete" ||
      act === "revoke" && subject === device.principal);
  const notify = () =>
    run.once("callback", async (event) => {
      const send = await callback(connect, change);
      await send(event);
    });
  let proofs = initial;
  try {
    let applied = run.receipts.has("change");
    if (!initial && !applied) {
      if (act === "grant" || act === "revoke") {
        const role = (await members(connection)).get(subject);
        applied = act === "grant" ? role === change.role : role === undefined;
      }
      if (!applied) {
        const current = await changeProposal(device, connect, origin, {
          ...change,
          space: rootAddress(did),
        });
        if (
          !current || current.membership !== change.membership ||
          current.role !== change.role
        ) {
          throw new Error("Membership changed. Review the action again.");
        }
        proofs = await confirmChange(connection, device, change);
      }
    }
    if (before) await (act === "leave" ? tellLeave(notify) : notify());
    await run.once("change", async (event) => {
      if (applied) return;
      if (!proofs) throw new Error("Action needs review");
      if (act === "leave") {
        const { driver } = connection;
        const target = membershipTarget(
          driver,
          device.principal,
          location.host,
          did,
          await driver.spaceInstance(),
        );
        if ((await target.me())?.membershipId !== change.membership) {
          throw new Error("Membership changed");
        }
        await refuseDismissed(home, [runId]);
        await leave(target, home, change.membership, event);
      } else {
        const [proof] = proofs;
        committed(await connection.driver.invokeReviewed(proof, event));
      }
    });
    if (!before) await notify();
    await run.complete();
  } finally {
    proofs?.forEach((proof) => proof.dispose());
  }
}

/** Gives up a membership, and removes it from Home if Home lists it. */
async function leave(
  target: MembershipTarget,
  home: PersonalDirectory,
  membership: string | undefined,
  event: string,
) {
  if (
    (await home.spaces()).some((s) =>
      s.did === target.did && s.membershipId === membership
    )
  ) await leaveRowSpace(target, home, event);
  else committed(await target.send(spaceVerbs.leave, fields(), event));
}

/** Says that a result verb is gone or has refused, so that asking again is no use. */
class NoResultVerb extends Error {}

/** Tells the result verb of a leave, which does not depend on the answer. */
async function tellLeave(send: () => Promise<unknown>) {
  try {
    await send();
  } catch (error) {
    if (!(error instanceof NoResultVerb)) throw error;
  }
}

/** The step of a leave that the person has dismissed, on any page. */
const dismissal = "dismissed";

/** Stops a leave that the person has dismissed on another page meanwhile. */
async function refuseDismissed(home: PersonalDirectory, runs: string[]) {
  for (const run of runs) {
    if ((await home.receipts(run)).has(dismissal)) {
      throw new Error("This leave was dismissed");
    }
  }
}

/** The membership that a leave gives up. */
type Given = Pick<Leave, "did" | "membership">;

/** Asks a space for the person's entry, which is absent once they have left. */
async function askSpace(
  connect: Connect,
  home: PersonalDirectory,
  did: string,
) {
  const { driver } = await connect(did);
  const space = await driver.resolve(`cf://${location.host}/${did}/~space`);
  if (space.kind !== "found" && space.kind !== "notFound") {
    throw new Error("Space unavailable");
  }
  // A former member can no longer resolve ~space. As in membershipTarget.me,
  // notFound ends the listing, while an unavailable deployment leaves it alone.
  const instance = space.kind === "found" ? space.entity : "";
  const target = membershipTarget(
    driver,
    home.principal,
    location.host,
    did,
    instance,
  );
  return { instance, target, entry: instance ? await target.me() : undefined };
}

/**
 * A pattern can commit a leave without a shell proposal. Confirm that the
 * listed membership ended before removing it from Home. A view can also
 * close for reasons that have nothing to do with membership.
 */
export async function reconcileMembership(
  connect: Connect,
  home: PersonalDirectory,
  did: string,
) {
  if (did === home.principal) return false;
  const saved = (await home.spaces()).find((s) => s.did === did);
  if (!saved) return false;
  const { instance, entry } = await askSpace(connect, home, did);
  if (entry?.membershipId === saved.membershipId) return false;
  await endLeave(
    home,
    { did, instance, membershipId: saved.membershipId },
    entry,
  );
  return true;
}

/** Returns every interrupted action that gives up this same membership. */
async function sameLeaves(home: PersonalDirectory, change: Given) {
  const acts = [];
  for (const { runId, proposal } of await home.pendingSpaceActs()) {
    const leave = storedProposal(proposal);
    if (isLeave(leave) && leaveKey(leave) === leaveKey(change)) {
      acts.push({ leave, runId, run: await spaceRun(home, runId) });
    }
  }
  return acts;
}

const isDismissed = (acts: Awaited<ReturnType<typeof sameLeaves>>) =>
  acts.some(({ run }) => run.receipts.has(dismissal));

/**
 * Ends a leave that the person dismisses. An action of a control records this
 * first, so that no page carries the leave out while this one goes on, and the
 * next page finishes the dismissal if this one goes away.
 *
 * The space may never answer, so the person counts as a member until it does.
 * `asked` settles when Home's list agrees with the answer, or without one.
 *
 * @param found The actions that this ends, if the caller has read them.
 */
async function dismissLeave(
  connect: Connect,
  home: PersonalDirectory,
  given: Given,
  found?: Awaited<ReturnType<typeof sameLeaves>>,
) {
  const { did, membership: membershipId } = given;
  const acts = found ?? await sameLeaves(home, given);
  for (const { run } of acts) {
    await run.once(dismissal, () => Promise.resolve());
  }
  const [begun] = await leaveRuns(home, { did, membershipId });
  const instance = begun?.instance ?? "";
  await endLeave(home, { did, membershipId, instance }, { membershipId });
  for (const { run } of acts) await run.complete();
  const correct = async () => {
    // The space can have carried the leave out before the page heard of it.
    const { instance, entry } = await askSpace(connect, home, did);
    if (entry?.membershipId !== membershipId) {
      await endLeave(home, { did, membershipId, instance }, entry);
    }
  };
  return { asked: correct().catch(() => {}) };
}

/**
 * Ends what is left of an earlier dismissal when the person confirms a leave
 * of the same membership, so that no page takes it for one of the new leave.
 */
export async function endDismissal(home: PersonalDirectory, given: Given) {
  const acts = await sameLeaves(home, given);
  if (!isDismissed(acts)) return;
  for (const { run } of acts) await run.complete();
}

/**
 * Finishes a Leave that the person has confirmed, without asking again. If
 * Home has not begun it and the person did not press now, this only cleans up
 * after a person who has left. Returns nothing while the person is a member,
 * and otherwise when the last step is done.
 */
async function finishLeave(
  connect: Connect,
  home: PersonalDirectory,
  change: Leave,
  pressed: boolean,
): Promise<{ rest: Promise<void> } | undefined> {
  const { did, membership } = change;
  const acts = await sameLeaves(home, change);
  if (!pressed && isDismissed(acts)) {
    const { asked } = await dismissLeave(connect, home, change, acts);
    return { rest: asked };
  }
  const space = await askSpace(connect, home, did);
  const { instance, target } = space;
  const leaving = { did, instance, membershipId: membership };
  const first = acts.find(({ run }) => run.receipts.has("callback")) ?? acts[0];
  const inside = !!first && localSpace(first.leave.origin.address) === did;
  /** Tells the control that began the leave, once for all its attempts. */
  const tell = async () =>
    first && await tellLeave(() =>
      first.run.once(
        "callback",
        async (event) => await (await callback(connect, first.leave))(event),
      )
    );
  let { entry } = space;
  // A later membership is not the one that the person gave up.
  if (entry?.membershipId === membership) {
    const [run] = await leaveRuns(home, leaving);
    if (!run && !pressed) return;
    if (inside) {
      await tell();
      entry = await target.me();
    }
    let event = run ? stepId(run, "leave") : first?.run.id("leave");
    for (let again = pressed; entry?.membershipId === membership;) {
      if (!event) throw new Error("Leave unconfirmed");
      await refuseDismissed(home, acts.map(({ runId }) => runId));
      const outcome = await target.send(spaceVerbs.leave, fields(), event);
      entry = await target.me();
      if (entry?.membershipId !== membership) break;
      // The space keeps a refusal under its event, and may admit another now.
      if (!again || outcome.kind !== "refused") {
        throw new Error("Leave unconfirmed (" + outcome.kind + ")");
      }
      // Home gets no new run, which would outlast a dismissal meanwhile.
      event = crypto.getRandomValues(new Uint8Array(32)).toHex();
      again = false;
    }
  }
  await endLeave(home, leaving, entry);
  const rest = async () => {
    if (!inside && !entry) {
      try {
        await tell();
      } catch {
        // The person has left. The next page tries to reach the verb again.
        return;
      }
    }
    for (const { run } of acts) await run.complete();
  };
  return { rest: rest() };
}

/** Reads a stored proposal, which can come from another release of the shell. */
function readProposal(proposal: string): Room | Change {
  return JSON.parse(
    proposal,
    (key, value) => key === "createdAtMs" ? BigInt(value) : value,
  );
}

/** Returns a stored proposal, or nothing if this release cannot read it. */
function storedProposal(proposal: string): Room | Change | undefined {
  try {
    return readProposal(proposal);
  } catch {
    // The person can still dismiss it.
  }
}

function isLeave(change?: Room | Change): change is Leave {
  return change?.act === "leave" && change.membership !== undefined;
}

/** Names the membership that a Leave or a run of Home gives up. */
const leaveKey = ({ did, membership }: Given) => did + " " + membership;

const interrupted = {
  create: "Creating a space",
  grant: "Giving access",
  revoke: "Removing access",
  delete: "Deleting a space",
  leave: "Leaving a space",
};

/** Adds the notice of an interrupted action with a way to finish or end it. */
function showNotice(
  parent: HTMLElement,
  text: string,
  finish: string,
  onFinish: () => Promise<void>,
  onDismiss: () => Promise<void>,
) {
  const notice = element("p", text + " ");
  action(notice, finish, async () => {
    await onFinish();
    location.reload();
  });
  action(notice, "Dismiss", async () => {
    await onDismiss();
    notice.remove();
  });
  parent.append(notice);
}

/**
 * Finishes an interrupted Leave that Home had begun, and shows a notice for
 * one that needs the person. The notice stands for every attempt at it. Calls
 * `onListed` once Home lists the spaces as this leaves them.
 */
async function showLeave(
  parent: HTMLElement,
  connect: Connect,
  home: PersonalDirectory,
  change: Leave,
  onListed: () => void,
) {
  try {
    const left = await finishLeave(connect, home, change, false);
    onListed();
    if (left) return await left.rest;
  } catch {
    // The person can try again or dismiss it.
  }
  // Another page can have finished or dismissed it in the meantime.
  const open = await sameLeaves(home, change);
  if (!open.length || isDismissed(open)) return;
  showNotice(
    parent,
    `${interrupted.leave} was interrupted · ${change.did}`,
    "Finish leaving",
    async () => {
      await (await finishLeave(connect, home, change, true))?.rest;
    },
    async () => {
      await dismissLeave(connect, home, change);
    },
  );
}

/** Shows any other interrupted action, also one that cannot be read. */
function showSpaceAct(
  parent: HTMLElement,
  device: DeviceIdentity,
  connect: Connect,
  home: PersonalDirectory,
  run: { runId: string; proposal: string },
) {
  const proposal = storedProposal(run.proposal);
  const what = proposal && interrupted[proposal.act] || "An action";
  const did = proposal && "did" in proposal ? ` · ${proposal.did}` : "";
  showNotice(
    parent,
    `${what} was interrupted${did}`,
    "Resume space action",
    () => resumeSpaceAct(device, connect, home, run),
    async () => {
      await (await spaceRun(home, run.runId)).complete();
    },
  );
}

/**
 * Resumes what the person began and did not finish, and shows what needs them.
 * Returns the runs that Home had, and when the last notice is shown, which can
 * take as long as a space needs to answer.
 */
export async function resumeInterrupted(
  parent: HTMLElement,
  device: DeviceIdentity,
  connect: Connect,
  home: PersonalDirectory,
  target: (did: string, instance: string) => Promise<MembershipTarget>,
  showActs: boolean,
) {
  const pending = await home.pending();
  const runKey = (run: typeof pending[number]) =>
    run.kind === "leave"
      ? leaveKey({ did: run.did, membership: run.membershipId })
      : undefined;
  const begun = new Set(pending.map(runKey));
  /** Leaves that already have their notice, or that a space action owns. */
  const known = new Set<string>();
  const shown: Promise<unknown>[] = [];
  for (const act of await home.pendingSpaceActs()) {
    const change = storedProposal(act.proposal);
    if (!isLeave(change)) {
      if (showActs) showSpaceAct(parent, device, connect, home, act);
      continue;
    }
    const key = leaveKey(change);
    if (known.has(key)) continue;
    if (!showActs) {
      // Home's own run goes on below, unless the person has dismissed it.
      if (isDismissed(await sameLeaves(home, change))) known.add(key);
      continue;
    }
    known.add(key);
    const answered = Promise.withResolvers<void>();
    shown.push(
      showLeave(parent, connect, home, change, answered.resolve).catch(
        (error) => parent.append(element("p", String(error))),
      ).finally(answered.resolve),
    );
    // This one can change which spaces Home lists.
    if (begun.has(key)) await answered.promise;
  }
  for (const run of pending) {
    const key = runKey(run);
    if (key && known.has(key)) continue;
    if (!parent.isConnected) break;
    try {
      const status = await resumeRun(
        home,
        await target(run.did, run.instance),
        run.id,
      );
      if (status === "needs-secret") {
        parent.append(
          element(
            "p",
            "Join pending. Reopen the original invitation link for " + run.did,
          ),
        );
      }
    } catch (error) {
      const line = element("p", run.kind + " pending · " + String(error) + " ");
      if (key) {
        known.add(key);
        action(line, "Dismiss", async () => {
          const { did, membershipId: membership } = run;
          await dismissLeave(connect, home, { did, membership });
          line.remove();
        });
      }
      parent.append(line);
    }
  }
  return { pending, shown: Promise.all(shown) };
}

function encode(proposal: Room | Change) {
  return JSON.stringify(
    proposal,
    (_, value) => typeof value === "bigint" ? String(value) : value,
  );
}

/** Starts from one mounted control. Invalid or unauthorized proposals open no surface. */
export async function proposeSpaceAct(
  device: DeviceIdentity,
  connect: Connect,
  address: string,
  instance: string,
  planHash: string,
  input: Readonly<Record<string, unknown>>,
  deploymentIdentity?: string,
) {
  if (self !== top || typeof input.verb !== "string") return;
  const origin = { address, instance, planHash, verb: input.verb };
  const runId = crypto.getRandomValues(new Uint8Array(32)).toHex();
  const principal = device.principal;
  const proposal = input.act === "create"
    ? await roomProposal(connect, principal, origin, input, deploymentIdentity)
    : await changeProposal(device, connect, origin, input);
  if (!proposal) return;
  await callback(connect, proposal);
  const home = await directoryFor(connect, principal);
  if (proposal.act === "create") {
    const proofs = await confirmRoom(
      device,
      proposal,
      proposal.subjects,
      true,
    );
    try {
      await home.startSpaceAct(runId, encode(proposal));
      await driveRoom(device, connect, home, runId, proposal, proofs);
    } finally {
      proofs.forEach((proof) => proof.dispose());
    }
  } else {
    const proofs = await confirmChange(
      await connect(proposal.did),
      device,
      proposal,
    );
    try {
      if (isLeave(proposal)) await endDismissal(home, proposal);
      await home.startSpaceAct(runId, encode(proposal));
      await driveChange(device, connect, home, runId, proposal, proofs);
    } finally {
      proofs.forEach((proof) => proof.dispose());
    }
  }
}

/** Resumes from Home on a different device, without borrowing another gesture. */
export async function resumeSpaceAct(
  device: DeviceIdentity,
  connect: Connect,
  home: PersonalDirectory,
  run: { runId: string; proposal: string },
) {
  if (self !== top || home.principal !== device.principal) return;
  const proposal = readProposal(run.proposal);
  if (
    !/^[0-9a-f]{64}$/.test(run.runId) ||
    typeof proposal.origin?.verb !== "string"
  ) {
    throw new Error("Invalid space action");
  }
  localSpace(proposal.origin.address);
  if (proposal.act === "create") {
    localSpace(proposal.source);
    const { grants, inputs } = roomArguments(
      device.principal,
      proposal.subjects,
      proposal.bindings,
    );
    proposal.subjects = grants;
    proposal.bindings = inputs;
    if (
      proposal.genesis.firstOwner !== spaceDigest(device.principal) ||
      proposal.genesis.root !== proposal.lineage
    ) throw new Error("Invalid creation run");
    await device.reviewBatch(
      [],
      "Resume room creation",
      encode(proposal),
    );
    await driveRoom(device, connect, home, run.runId, proposal);
  } else {
    if (!["grant", "revoke", "delete", "leave"].includes(proposal.act)) {
      throw new Error("Unknown space act");
    }
    spaceDigest(proposal.did);
    grant(proposal.subject, proposal.role);
    await device.reviewBatch(
      [],
      "Resume space action",
      encode(proposal),
    );
    await driveChange(device, connect, home, run.runId, proposal);
  }
}
