/** Reads the personal directory's projected lists and invokes its public verbs. */

import { parseDid } from "@commonfabric/identity/peer";
import { isPersonAddress, type PeopleProvider } from "@commonfabric/client";
import {
  Backoff,
  DirectoryBusy,
  RowDisconnected,
  spaceDigest,
} from "@commonfabric/lib-shell/row";
import {
  type Bytes,
  type Described,
  type EventOutcome,
  FrameWriter,
  type ReadableExport,
  type ResultValue,
} from "@commonfabric/client/protocol";

import { ActionRefused } from "../../../client/src/driver/mod.ts";
import type { Membership } from "./leave.ts";

/** Owner-visible run projection. Only the initial event allocates a row. */
type Run = {
  id: string;
  did: string;
  kind: "join" | "leave";
  instance: string;
  membershipId: string;
  invitationId: string;
  needsSecret: boolean;
};

/** Protocol operations of the authenticated person's root. */
export type PersonalDirectory = ReturnType<typeof personalDirectory>;

/** Transport bound to one described instance and executable. */
export interface DirectoryPort {
  /** Authenticated principal. */
  principal: string;

  /** Root exports of this installation. */
  description: Described;

  /** Reads every item of a projected list. */
  list(view: ReadableExport): Promise<readonly (ResultValue | undefined)[]>;

  /** Follows the same window that list() reads. */
  follow(view: ReadableExport, signal: AbortSignal): AsyncIterable<unknown>;

  /** Invokes a named verb on the same executable. */
  invoke(name: string, args: Bytes, eventId?: string): Promise<EventOutcome>;
}

// Permanent row relation IDs declared by Home's compiled plan (`describe`
// exposes each reference field's TypeId, not its RelationId). Structural event
// and projected record fields follow the compiler's lexical order.
const runs = 2201290825;
const offers = 2105535614;

/** Encodes the browser ABI's text, boolean, principal and typed row reference arguments. */
function payload(
  ...values: (
    | string
    | boolean
    | { principal: string }
    | { relation: number; id: string }
  )[]
) {
  const writer = new FrameWriter("payload");
  writer.u32(values.length);
  values.forEach((v, i) => {
    writer.u32(i);
    if (typeof v === "string") {
      writer.u8(4);
      writer.text(v);
    } else if (typeof v === "boolean") {
      writer.u8(1);
      writer.bool(v);
    } else if ("principal" in v) {
      writer.u8(23);
      writer.text(v.principal);
    } else {
      writer.u8(10);
      writer.u32(v.relation);
      writer.bytes(Uint8Array.fromHex(v.id));
    }
  });
  return writer.finish();
}

/** Rejects a partial or changed schema before treating a missing row as absence. */
function field<T extends "text" | "ref" | "bool">(
  row: ReadonlyMap<number, ResultValue>,
  id: number,
  kind: T,
): T extends "bool" ? boolean : string {
  const column = row.get(id);
  if (column?.kind !== kind) throw new Error("Incomplete directory row");
  return column.value as T extends "bool" ? boolean : string;
}

/** Checks the sender DID whether the projection carries text or its stored bytes. */
function senderDid(value: ResultValue | undefined): string {
  const did = value?.kind === "opaque"
    ? new TextDecoder("utf-8", { fatal: true }).decode(value.value)
    : value?.kind === "text"
    ? value.value
    : "";
  spaceDigest(did);
  return did;
}

/** Routes each list read and completion verb to the instance that declares it. */
export function personalDirectory(port: DirectoryPort) {
  async function list(name: string) {
    const view = port.description.exports.find((e): e is ReadableExport =>
      e.kind !== "verb" && e.name === name
    );
    if (!view) throw new Error("Missing directory view " + name);
    return (await port.list(view)).map((item) => {
      if (item?.kind !== "record") throw new Error("Incomplete directory row");
      return item.fields;
    });
  }

  async function write(name: string, args: Bytes, id?: string) {
    const result = await port.invoke(name, args, id);
    if (result.kind !== "committed") {
      if ("reason" in result) throw new ActionRefused(result.reason);
      throw new Error(name + " " + result.kind);
    }
    return result;
  }

  async function begin(name: string, args: Bytes, eventId?: string) {
    const { minted } = await write(name, args, eventId);
    const pending = await list("pendingRuns");
    const run = minted.find((item) =>
      pending.some((row) => field(row, 6, "ref") === item.id)
    );
    if (!run) throw new Error("Missing run identifier");
    return run.id;
  }

  return {
    principal: port.principal,
    async spaces() {
      return (await list("spaces")).map((row) => ({
        did: field(row, 0, "text"),
        membershipId: field(row, 1, "text"),
        name: field(row, 2, "text"),
        role: field(row, 3, "text"),
      }));
    },
    async pendingSpaceActs() {
      if (
        !port.description.exports.some((v) => v.name === "pendingSpaceActs")
      ) return [];
      return (await list("pendingSpaceActs")).map((row) => ({
        proposal: field(row, 0, "text"),
        runId: field(row, 1, "text"),
      }));
    },
    async receipts(runId: string) {
      return new Set(
        (await list("spaceActReceipts")).filter((row) =>
          field(row, 0, "text") === runId
        ).map((row) => field(row, 1, "text")),
      );
    },
    startSpaceAct: (runId: string, proposal: string) =>
      write("startSpaceAct", payload(proposal, runId), runId),
    acknowledge: (runId: string, step: string, id: string) =>
      write("acknowledgeSpaceAct", payload(runId, step), id),
    async pending(): Promise<Run[]> {
      return (await list("pendingRuns")).map((row) => {
        const kind = field(row, 3, "text");
        if (kind !== "join" && kind !== "leave") throw new Error("Invalid run");
        return {
          did: field(row, 0, "text"),
          instance: field(row, 1, "text"),
          invitationId: field(row, 2, "text"),
          kind,
          membershipId: field(row, 4, "text"),
          needsSecret: field(row, 5, "bool"),
          id: field(row, 6, "ref"),
        };
      });
    },
    async offers() {
      return (await list("activeOffers")).map((row) => ({
        delivery: field(row, 0, "ref"),
        did: field(row, 1, "text"),
        fromName: field(row, 2, "text"),
        fromPrincipal: senderDid(row.get(3)),
        id: field(row, 4, "text"),
        instance: field(row, 5, "text"),
        invitationId: field(row, 6, "text"),
        note: field(row, 7, "text"),
        title: field(row, 8, "text"),
      }));
    },
    join: (
      did: string,
      instance: string,
      invitationId: string,
      needsSecret: boolean,
      eventId?: string,
    ) =>
      begin("join", payload(did, instance, invitationId, needsSecret), eventId),
    leave: (
      did: string,
      instance: string,
      membershipId: string,
      eventId?: string,
    ) => begin("leave", payload(did, instance, membershipId), eventId),
    accept: (id: string) =>
      begin("acceptOffer", payload({ relation: offers, id })),
    dismiss: (id: string) =>
      write("dismissOffer", payload({ relation: offers, id })),

    /** Sends this home an offer of `did`, which replaces an earlier one. */
    offer: (
      did: string,
      instance: string,
      invitationId: string,
      note: string,
      id?: string,
    ) =>
      write(
        "offer",
        payload(did, "", did, instance, invitationId, note, ""),
        id,
      ),

    record: (run: Run, entry: Membership, id: string) =>
      write(
        "recordSpace",
        payload(entry.membershipId, entry.role, {
          relation: runs,
          id: run.id,
        }),
        id,
      ),
    rename: (did: string, name: string) =>
      write("renameSpace", payload(did, name)),
    remove: (run: Run, id: string) =>
      write(
        "removeMembership",
        payload(run.membershipId, { relation: runs, id: run.id }),
        id,
      ),
    /** A baseline closes the gap between the first lookup and subscribing. */
    async watchNames(signal: AbortSignal, changed: () => void) {
      const views = port.description.exports.filter((e): e is ReadableExport =>
        e.kind !== "verb" &&
        ["personas", "profileNames", "spaces"].includes(e.name)
      );
      let remaining = views.length;
      await Promise.all(views.map(async (view) => {
        let first = true;
        for await (const _ of port.follow(view, signal)) {
          if (signal.aborted) return;
          if (first) {
            first = false;
            // One refresh after all baselines covers the initial lookup.
            if (--remaining) continue;
          }
          changed();
        }
      }));
    },
    /** Profile names that the viewer's directory checked against their publishers. */
    async profileNames() {
      if (!port.description.exports.some((v) => v.name === "profileNames")) {
        return [];
      }
      return (await list("profileNames")).map((row) => ({
        isDefault: field(row, 0, "bool"),
        name: field(row, 1, "text"),
        principal: senderDid(row.get(2)),
      }));
    },
    async personas() {
      if (!port.description.exports.some((v) => v.name === "personas")) {
        return [];
      }
      return (await list("personas")).map((row) => ({
        control: field(row, 0, "text"),
        label: field(row, 1, "text"),
        principal: senderDid(row.get(2)),
        profileAddress: field(row, 3, "text"),
        readsFor: field(row, 4, "text"),
      }));
    },
    recordPersona: (
      persona: {
        principal: string;
        control: string;
        readsFor: string;
        profileAddress: string;
        label: string;
      },
    ) =>
      write(
        "recordPersona",
        payload(
          persona.control,
          persona.label,
          { principal: persona.principal },
          persona.profileAddress,
          persona.readsFor,
        ),
      ),
    updatePersonaReadsFor: (principal: string, readsFor: string) =>
      write("updatePersonaReadsFor", payload({ principal }, readsFor)),
    removePersona: (principal: string) =>
      write("removePersona", payload({ principal })),
  };
}

/** Answers faces and the finder from the viewer's own directory. */
export function directoryPeople(
  principal: string,
  directory: () => Promise<
    Pick<PersonalDirectory, "personas" | "profileNames" | "watchNames">
  >,
  space: PeopleProvider["space"],
  forgetSpaces?: () => void,
): PeopleProvider {
  /** The viewer's names take precedence over what a profile calls itself. */
  async function peopleNames(signal?: AbortSignal) {
    signal?.throwIfAborted();
    const home = await directory();
    signal?.throwIfAborted();
    const [personas, profiles] = await Promise.all([
      home.personas(),
      home.profileNames(),
    ]);
    signal?.throwIfAborted();
    const yours = new Map(personas.map((p) => [p.principal, p.label]));
    yours.set(principal, "You");
    const proved = new Map<string, string>();
    for (const p of profiles) {
      if (p.name.trim() && (p.isDefault || !proved.has(p.principal))) {
        proved.set(p.principal, p.name);
      }
    }
    return { yours, proved };
  }

  return {
    space,
    subscribe(_, onChange) {
      const backoff = new Backoff();
      let timer: ReturnType<typeof setTimeout> | undefined;
      let current = new AbortController();
      const changed = () => {
        forgetSpaces?.();
        onChange();
      };
      async function listen() {
        const listener = current;
        try {
          const home = await directory();
          if (!listener.signal.aborted) {
            await home.watchNames(listener.signal, changed);
          }
        } catch (error) {
          if (listener.signal.aborted) return;
          listener.abort();
          if (error instanceof DirectoryBusy) {
            backoff.postpone(error.retryAfterMs);
          } else if (!(error instanceof RowDisconnected)) return;
          current = new AbortController();
          timer = setTimeout(listen, backoff.next());
          changed();
        }
      }
      void listen();
      return () => {
        clearTimeout(timer);
        current.abort();
      };
    },
    async resolve(references) {
      const { yours, proved } = await peopleNames();
      return references.map((reference) => {
        if (!("principal" in reference)) {
          return { state: "unknown", address: reference.address };
        }
        const id = reference.principal;
        const yourName = yours.get(id);
        const name = proved.get(id);
        if (name) {
          return {
            state: "proved",
            principal: id,
            name,
            yourName,
            inPeople: yours.has(id),
          };
        }
        return yourName
          ? { state: "yours", name: yourName }
          : { state: "unknown" };
      });
    },
    async search(text, options) {
      const address = text.trim();
      // A full identity can be picked without resolving a name. The badge
      // still asks the host for the name and marks an unknown identity.
      if (parseDid(address)) {
        options.signal?.throwIfAborted();
        const excluded = options.exclude?.some((ref) =>
          ("principal" in ref ? ref.principal : ref.address) === address
        );
        if (excluded || (!options.includeSelf && address === principal)) {
          return [];
        }
        return [{ reference: { principal: address }, adds: address }];
      }
      const { yours, proved } = await peopleNames(options.signal);
      const names = new Map(proved);
      for (const [id, name] of yours) {
        if (name.trim()) names.set(id, name);
      }
      if (!options.includeSelf) names.delete(principal);
      for (const ref of options.exclude ?? []) {
        names.delete("principal" in ref ? ref.principal : ref.address);
      }
      const query = text.trim().toLowerCase();
      if (!query) return;
      const found = [...names].filter(([id, name]) =>
        id === text.trim() || name.toLowerCase().includes(query)
      ).map(([principal, adds]) => ({
        reference: { principal },
        adds,
      }));
      if (
        !found.length && options.allowAddress && isPersonAddress(address) &&
        !options.exclude?.some((ref) =>
          "address" in ref && ref.address === address
        )
      ) {
        return [{ reference: { address }, adds: address }];
      }
      return found;
    },
  };
}
