/**
 * Connects a harness principal to one installed row plan. Only checked results
 * cross the observation boundary. The driver and its transcript stay private.
 */

import { sha256 } from "@commonfabric/content-hash";
import { decodeExecutablePlan } from "@commonfabric/pattern-compiler";
import {
  type Bytes,
  type EventOutcome,
  type FirstMessage,
  FrameReader,
} from "@commonfabric/row-client/protocol";
import type { CfcConfClause, IFCLabel } from "@commonfabric/runner/cfc";

import { RowDriver } from "../../../row-client/src/driver/mod.ts";
import type { SigningKey } from "../../../row-client/src/identity/mod.ts";
import { isCfcLabelShape } from "../cfc-label-shape.ts";
import {
  cfcObservationFitsBound,
  type CfcObservationPolicy,
} from "../cfc-observation-policy.ts";

/** A trusted run's observation contract, independent of server admission. */
export interface RowObservation extends CfcObservationPolicy {
  /** Effective run ceiling after applying any parent restrictions. */
  readonly ceiling: readonly CfcConfClause[];

  /** Covers the whole disclosure, including inline view labels and membership. */
  label(
    observation:
      | { kind: "interface"; planHash: string }
      | { kind: "view"; name: string; delivery: FirstMessage }
      | { kind: "verb"; name: string; outcome: EventOutcome },
  ): IFCLabel | undefined;

  /** Resolves a portable kernel class from authenticated evidence, if known. */
  resolveClass?(evidence: Uint8Array): IFCLabel | undefined;
}

/** Rejects an unknown class before returning any part of an observation. */
function check(bound: RowObservation, label: IFCLabel | undefined) {
  if (
    !Array.isArray(bound.ceiling) || !isCfcLabelShape(label) ||
    !cfcObservationFitsBound(label.confidentiality ?? [], bound.ceiling, bound)
  ) {
    throw new Error("Opaque row observation");
  }
  return label;
}

/** Checks the complete dictionary because even row presence is observable. */
function checkClasses(bound: RowObservation, bytes: Bytes) {
  const reader = new FrameReader(bytes, "payload");
  const count = reader.u32();
  for (let i = 0; i < count; i++) {
    reader.u32();
    check(bound, bound.resolveClass?.(reader.blob()));
  }
  reader.end();
}

/** Verifies the signed connection's principal, instance and selected executable. */
function session(
  first: FirstMessage,
  driver: RowDriver,
  principal: string,
  view: number,
) {
  const ids = new FrameReader(first.identifiers, "payload");
  const id = ids.identifier();
  const did = ids.text();
  const space = ids.identifier();
  if (
    did !== principal ||
    ids.identifier() !== driver.root.instanceId ||
    ids.bytes(32).toHex() !== driver.root.planHash || ids.u32() !== view
  ) {
    throw new Error("Unexpected row session");
  }
  return { id, space };
}

/** Reads the installed declarations from a hash-checked executable. */
function discover(first: FirstMessage, hash: string, fallback?: Uint8Array) {
  const plans = new FrameReader(first.plans, "payload");
  const count = plans.u32();
  for (let i = 0; i < count; i++) {
    const key = plans.bytes(32).toHex();
    const bytes = plans.blob();
    if (key === hash && sha256(bytes).toHex() === hash) {
      return decodeExecutablePlan(bytes);
    }
  }
  // CONN-1 / READ-12: authenticated row clients receive no plan bytes on First.
  if (fallback && sha256(fallback).toHex() === hash) {
    return decodeExecutablePlan(fallback);
  }
  throw new Error("Missing row executable");
}

/** Opens a dedicated challenge-signed ML-DSA-65 session for one harness run. */
export async function connectRowAdapter(
  url: string,
  key: SigningKey,
  server: string,
  bound: RowObservation,
  planHash?: string,
  planBytes?: Uint8Array,
) {
  const principal = key.did;
  const driver = await RowDriver.connect(url, key, server, planHash);
  try {
    let sub = 1;
    const root = driver.root;
    const first = await driver.subscribe(sub);
    if (first.kind !== "first") throw new Error("Row subscription refused");
    driver.unsubscribe(sub);
    const { id, space } = session(first, driver, principal, root.rootViewId);
    check(bound, bound.label({ kind: "interface", planHash: root.planHash }));
    const plan = discover(first, root.planHash, planBytes);
    const verbs = new Map(
      [...plan.interface.verbs.values()].map((v) => [v.name.current, v]),
    );
    const views = new Map(
      [...plan.interface.outputs].filter(([view]) => plan.views.has(view))
        .map(([view, output]) => [output.name.current, view]),
    );
    if (![...views.values()].includes(root.rootViewId)) {
      views.set("[UI]", root.rootViewId);
    }

    /** Keeps agent-supplied bytes separate from routing and principal identity. */
    const invoke = async (name: string, args: Bytes) => {
      const verb = verbs.get(name);
      if (!verb) throw new Error("Unknown row verb");
      const event = driver.event(verb.handler, args);
      if (event.space !== space) throw new Error("Unexpected row space");
      const outcome = await driver.invoke(event);
      const label = check(bound, bound.label({ kind: "verb", name, outcome }));
      return { value: outcome, label };
    };

    return {
      /** Principal confirmed in the first authenticated delivery. */
      principal,

      /** Server-assigned session identity. */
      sessionId: id,

      /** Only exported names and their declared type IDs are discoverable. */
      discover() {
        const label = check(
          bound,
          bound.label({ kind: "interface", planHash: root.planHash }),
        );
        return {
          label,
          verbs: [...verbs].map(([name, v]) => ({
            name,
            input: v.argumentRowType,
            result: v.result,
          })),
          views: [...views.keys()],
        };
      },

      /** Invokes an exported handler under this session's integrity. */
      call: invoke,

      /** Invokes a handler that declares a non-repeatable harness effect. */
      startTask(name: string, sink: string, args: Bytes) {
        const verb = verbs.get(name);
        if (
          !verb || ![...verb.effects.effects].some((id) => {
            const effect = plan.effects.get(id);
            return effect?.sink === sink && !effect.repeatable;
          })
        ) throw new Error("Missing non-repeatable harness effect");
        return invoke(name, args);
      },

      /** Returns only confirmed view bytes, excluding support rows and other subscriptions. */
      async read(name: string, parameters = new Uint8Array()) {
        const view = views.get(name);
        if (view === undefined) throw new Error("Unknown row view");
        const current = ++sub;
        try {
          const result = await driver.subscribe(current, undefined, {
            view,
            parameters,
          });
          if (result.kind !== "first") {
            throw new Error("Row subscription refused");
          }
          const received = session(result, driver, principal, view);
          if (received.id !== id || received.space !== space) {
            throw new Error("Unexpected row session");
          }
          const label = check(
            bound,
            bound.label({ kind: "view", name, delivery: result }),
          );
          checkClasses(bound, result.labels);
          return { value: result.rows.slice(), label };
        } finally {
          driver.unsubscribe(current);
        }
      },

      /** Releases this run's connection. */
      close: () => driver.close(),
    };
  } catch (error) {
    await driver.close();
    throw error;
  }
}

/** The handler's durable effect site. Admission owns the retry identity. */
export interface HarnessTaskSite {
  /** The destination declared by the installed effect. */
  readonly sink: string;

  /** Only a handler can create the task. */
  readonly origin: "handler";

  /** The request may never be issued by demand. */
  readonly repeatable: false;

  /** Stages the labeled request in the current event's outbox overlay. */
  enqueue(
    request: {
      sink: string;
      payload: Uint8Array;
      label: number;
      repeatable: false;
    },
  ): void;
}

/** Stages a harness task without starting a process or making a network call. */
export function enqueueHarnessTask(
  site: HarnessTaskSite,
  payload: Uint8Array,
  label: number,
) {
  if (
    site.origin !== "handler" || site.repeatable !== false || !site.sink ||
    !Number.isSafeInteger(label) || label < 0 || label > 0xffffffff
  ) throw new Error("Invalid harness task site");
  site.enqueue({
    sink: site.sink,
    payload: payload.slice(),
    label,
    repeatable: false,
  });
}
