/** Exposes checked, plan-free row tools for one authenticated harness run. */

import { equal } from "@std/assert/equal";

import {
  type Bytes,
  decodeRows,
  type EventMessage,
  type EventOutcome,
  type FirstMessage,
  FrameReader,
  type SubscribeMessage,
} from "@commonfabric/row-client/protocol";
import type { CfcConfClause, IFCLabel } from "@commonfabric/runner/cfc";

import type { SigningKey } from "../../../row-client/src/identity/mod.ts";
import { isCfcLabelShape } from "../cfc-label-shape.ts";
import {
  cfcObservationFitsBound,
  type CfcObservationPolicy,
} from "../cfc-observation-policy.ts";
import { type AgentSession, verifyAgentSession } from "./delegation.ts";
import { encodeToolArguments, TurnHandleTable } from "./handles.ts";
import {
  deriveToolCallEventId,
  formatToolOutcomeForModel,
  modelValue,
} from "./outcomes.ts";
import { openSession } from "./session.ts";
import { buildToolsFromDescribed, type RowTool } from "./tools.ts";

export type { AgentSession };
export {
  buildToolsFromDescribed,
  deriveToolCallEventId,
  encodeToolArguments,
  formatToolOutcomeForModel,
  type RowTool,
  TurnHandleTable,
};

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

  /** Resolves an authenticated effect declaration when a task needs a named sink. */
  resolveEffect?(planHash: string, id: number):
    | { sink: string; repeatable: boolean }
    | undefined;
}

/** The event and its outstanding or terminal private receipt for this run. */
interface Call {
  /** Immutable target, creation time, arguments and retry identity. */
  event: EventMessage;

  /** A reviewed action stays local until a trusted surface takes it up. */
  proposal: boolean;

  /** Coalesces concurrent deliveries and prevents repeats after hidden results. */
  pending?: Promise<EventOutcome>;
}

/** Opens a dedicated agent session. Legacy plan bytes are never inspected. */
export async function connectRowAdapter(
  url: string,
  key: SigningKey | AgentSession,
  server: string,
  bound: RowObservation,
  planHash?: string,
  _planBytes?: Uint8Array,
) {
  const legacy = !("key" in key);
  const agent = verifyAgentSession(legacy ? { key } : key, bound.ceiling);
  const session = await openSession(url, server, agent, planHash);
  const { description, spaceDid, target } = session;
  const handles = new TurnHandleTable(spaceDid, new URL(url).host);
  const calls = new Map<string, Call>();
  let turn = 0;
  let stale = false;

  /** Requires a new connection and description after a stale invocation. */
  function currentInterface() {
    session.live();
    if (stale) {
      throw new Error("Plan changed. Reconnect to describe the instance.");
    }
  }

  /** Applies both bounds before releasing any component of a delivery. */
  function check(label: IFCLabel | undefined) {
    session.live();
    if (
      !Array.isArray(bound.ceiling) || !isCfcLabelShape(label) ||
      !cfcObservationFitsBound(
        label.confidentiality ?? [],
        bound.ceiling,
        bound,
      ) ||
      (agent.reads &&
        !cfcObservationFitsBound(label.confidentiality ?? [], agent.reads))
    ) {
      throw new Error("Opaque row observation");
    }
    return label;
  }

  const interfaceLabel = () => {
    currentInterface();
    return check(
      bound.label({ kind: "interface", planHash: description.planHash }),
    );
  };
  try {
    interfaceLabel();
    const tools = buildToolsFromDescribed(description, {
      scope: agent.scope,
      space: spaceDid,
    });
    const verbs = new Map<string, RowTool>();
    const views = new Map<string, RowTool>();
    for (const tool of tools) {
      const index = tool.kind === "verb" ? verbs : views;
      if (index.has(tool.name)) throw new Error("Ambiguous row tool");
      index.set(tool.name, tool);
    }

    /** Pins every event to the selected export and carries no gesture evidence. */
    const event = function (
      tool: RowTool,
      args: Bytes,
      clientEventId: string,
      createdAtMs: number,
    ): EventMessage {
      return {
        kind: "event",
        ...target,
        clientEventId,
        createdAtMs,
        planHash: description.planHash,
        handler: tool.id,
        arguments: args,
        dependencies: [],
        sessionValues: new Uint8Array(),
      };
    };

    /** Keeps the original byte API for trusted, nondelegated callers. */
    const invoke = async function (name: string, args: Bytes) {
      currentInterface();
      const tool = verbs.get(name);
      if (!tool) throw new Error("Unknown row verb");
      if (!legacy || tool.toolClass === "proposal-required") {
        throw new Error("Use callTool for agent actions");
      }
      const outcome = await session.invoke(
        event(
          tool,
          args,
          crypto.getRandomValues(new Uint8Array(16)).toHex(),
          Date.now(),
        ),
      );
      if (outcome.kind === "plan-changed") stale = true;
      const label = check(bound.label({ kind: "verb", name, outcome }));
      return { value: outcome, label };
    };

    /** Checks selection, row and field labels before minting any handles. */
    const read = async function (
      name: string,
      parameters: Bytes,
      options:
        & Pick<SubscribeMessage, "projection">
        & Partial<Pick<SubscribeMessage, "window">> = {},
    ) {
      currentInterface();
      const tool = views.get(name);
      if (!tool || tool.kind === "verb") throw new Error("Unknown row view");
      const declared = tool.rows.kind === "record" ? tool.rows.fields : [];
      if (
        options.projection?.some((id) => !declared.some((f) => f.id === id))
      ) {
        throw new Error("Unknown row projection");
      }
      const current = turn;
      const delivery = await session.subscribe(tool.id, parameters, {
        once: true,
        projection: options.projection,
        window: options.window ?? { cursor: new Uint8Array(), count: 50 },
      });
      const label = check(bound.label({ kind: "view", name, delivery }));
      if (delivery.labels.length) {
        const reader = new FrameReader(delivery.labels, "payload");
        reader.list(() => {
          reader.u32();
          check(bound.resolveClass?.(reader.blob()));
        });
        reader.end();
      }
      const rows = decodeRows(delivery, delivery.subId, description);
      if (
        rows.instance !== target.instance || rows.view !== tool.id ||
        current !== turn
      ) {
        throw new Error("Unexpected row delivery");
      }
      // The run's aggregate label covers the complete projection. When the
      // policy resolves individual classes, require each of those to fit too.
      if (bound.resolveClass) {
        for (const edit of rows.edits) {
          if ("label" in edit && edit.label) {
            check(bound.resolveClass(edit.label));
          }
          if (edit.kind === "update") {
            for (const field of edit.fields.values()) {
              for (const bytes of field?.labels ?? []) {
                check(bound.resolveClass(bytes));
              }
            }
          }
        }
      }
      return {
        value: delivery.rows.slice(),
        label,
        rows,
        positions: delivery.positions,
      };
    };

    return {
      /** Acting principal confirmed by the deployment signature. */
      principal: agent.key.did,

      /** Server retention interval for retrying unsettled calls. */
      retryWindowMs: session.retryWindowMs,

      /** Public client nonce bound by the signed welcome. */
      sessionId: session.sessionId,

      /** Source of delegated access, separate from the author of writes. */
      issuer: agent.issuer,

      /** Identifiers of the signed links presented at open. */
      delegationIds: agent.delegationIds,

      /** Returns independent schemas so callers cannot change routing. */
      discover() {
        const label = interfaceLabel();
        return {
          label,
          lineage: description.lineage,
          planHash: description.planHash,
          tools: structuredClone(tools),
          verbs: structuredClone([...verbs.values()]),
          views: [...views.keys()],
        };
      },

      /** Retires all model handles before issuing the next turn's prompt. */
      beginTurn() {
        session.live();
        turn++;
        handles.clear();
      },

      /** Reads the durable view once and replaces row IDs with turn handles. */
      async readTool(
        name: string,
        args: unknown = {},
        options?: Parameters<typeof read>[2],
      ) {
        const tool = views.get(name);
        if (!tool) throw new Error("Unknown row view");
        const current = turn;
        const { rows, positions, label } = await read(
          name,
          encodeToolArguments(tool, args, handles),
          options,
        );
        if (current !== turn) throw new Error("Turn ended");
        const mint = (id: string) => handles.mint(id);
        const edits = rows.edits.filter((edit) => edit.kind !== "existence")
          .map((edit) => {
            const handle = mint(edit.id);
            if (edit.kind !== "update") {
              return {
                kind: edit.kind,
                handle,
                ...(edit.kind === "place" ? { at: edit.at } : {}),
              };
            }
            const fields = Object.fromEntries(
              [...edit.fields.values()].flatMap((column) =>
                column
                  ? [[
                    column.field.name,
                    column.value && modelValue(column.value, mint),
                  ]]
                  : []
              ),
            );
            return { kind: edit.kind, handle, fields };
          });
        return { value: { edits, hasMore: rows.hasMore }, label, positions };
      },

      /** Delivers a model action or retains a proposal under its stable ID. */
      async callTool(
        name: string,
        args: unknown,
        responseId: string,
        callOrdinal: number,
        createdAtMs = Date.now(),
      ) {
        currentInterface();
        const tool = verbs.get(name);
        if (!tool) throw new Error("Unknown row verb");
        const current = turn;
        const id = deriveToolCallEventId(responseId, callOrdinal).toHex();
        const bytes = encodeToolArguments(tool, args, handles);
        if (!Number.isSafeInteger(createdAtMs) || createdAtMs < 0) {
          throw new TypeError("Invalid call creation time");
        }
        let call = calls.get(id);
        if (!call) {
          call = {
            event: event(tool, bytes, id, createdAtMs),
            proposal: tool.toolClass === "proposal-required",
          };
          calls.set(id, call);
        } else if (
          call.event.handler !== tool.id || !equal(call.event.arguments, bytes)
        ) {
          throw new Error("Conflicting tool call identity");
        }
        if (call.proposal) {
          return { status: "ProposalRequired", proposalId: id } as const;
        }
        call.pending ??= session.invoke(call.event);
        const outcome = await call.pending;
        if (
          outcome.kind !== "undisclosed" &&
          !(outcome.kind === "committed" && outcome.result.kind === "withheld")
        ) {
          call.pending = undefined;
        }
        if (outcome.kind === "plan-changed") stale = true;
        const label = check(bound.label({ kind: "verb", name, outcome }));
        if (current !== turn) throw new Error("Turn ended");
        return { ...formatToolOutcomeForModel(outcome, handles), label };
      },

      /** Returns private copies to the trusted review surface. */
      proposals() {
        interfaceLabel();
        return [...calls.values()].filter((c) => c.proposal).map((c) =>
          structuredClone(c.event)
        );
      },

      /** Invokes a trusted caller's encoded arguments. */
      call: invoke,

      /** Requires an explicit non-repeatable sink declaration before enqueue. */
      startTask(name: string, sink: string, args: Bytes) {
        const verb = verbs.get(name);
        if (
          !sink || !verb?.effects.some((effect) => {
            const id = /^effect\((\d+)\)$/.exec(effect);
            if (!id) return false;
            const declaration = bound.resolveEffect?.(
              description.planHash,
              Number(id[1]),
            );
            return declaration?.sink === sink &&
              declaration.repeatable === false;
          })
        ) {
          throw new Error("Missing non-repeatable harness effect");
        }
        return invoke(name, args);
      },

      /** Returns checked view bytes to the trusted caller. */
      async read(name: string, parameters = new Uint8Array()) {
        if (!legacy) throw new Error("Use readTool for agent reads");
        const { value, label } = await read(name, parameters);
        return { value, label };
      },

      /** Releases this run's connection. */
      close: session.close,
    };
  } catch (error) {
    await session.close();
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
