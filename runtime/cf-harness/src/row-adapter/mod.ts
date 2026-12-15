/** Exposes checked, plan-free row tools for one authenticated harness run. */

import { equal } from "@std/assert/equal";

import {
  type Bytes,
  decodeRows,
  type EventMessage,
  type EventOutcome,
  type FirstMessage,
  type FrameMessage,
  FrameReader,
  type LockMode,
  outcomeTarget,
  type RowDelivery,
  type SaveCondition,
  type SavePatternResult,
  type SourceBundle,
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
import { proposalStore } from "./proposals.ts";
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
      | { kind: "delta"; name: string; delivery: FrameMessage }
      | { kind: "save"; receipt: SavePatternResult }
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

  /** A reviewed action is handed to a trusted surface for approval. */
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
  directory?: AgentSession["directory"],
) {
  const legacy = !("key" in key);
  const agent = verifyAgentSession(
    legacy ? { key, directory } : key,
    bound.ceiling,
  );
  const home = Deno.env.get("HOME");
  const proposalDirectory = !legacy && key.proposalDirectory ||
    home && home + "/.cf/row-proposals";
  if (!proposalDirectory) throw new Error("Missing review directory");
  const session = await openSession(url, server, agent, planHash);
  const { description, spaceDid, target } = session;
  const handles = new TurnHandleTable(spaceDid, new URL(url).host);
  const store = proposalStore(
    proposalDirectory,
    [
      server,
      agent.issuer,
      agent.key.did,
      ...agent.delegationIds,
      target.space,
      target.instance,
      description.planHash,
    ],
  );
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
      const { rows, label } = checked(
        name,
        tool,
        delivery,
        delivery.subId,
        current,
      );
      return {
        value: delivery.rows.slice(),
        label,
        rows,
        positions: delivery.positions,
      };
    };

    /** Decodes portable kernel label bytes; redacted or unknown atoms fail closed. */
    const decodeKernelClass = (evidence: Uint8Array): IFCLabel | undefined => {
      try {
        const r = new FrameReader(new Uint8Array(evidence), "payload");
        let opaque = false;
        const text = () => {
          const value = r.text();
          if (!value.isWellFormed()) throw new TypeError("Invalid kernel text");
          return value;
        };
        const optional = () => {
          if (r.bool()) text();
        };
        const atom = (): string | undefined => {
          switch (r.u8()) {
            case 0:
              return text();
            case 1:
            case 2:
              text();
              opaque = true;
              return undefined;
            case 3:
            case 4:
              r.u64();
              opaque = true;
              return undefined;
            case 5:
              switch (r.u8()) {
                case 0:
                  text();
                  optional();
                  optional();
                  optional();
                  break;
                case 1:
                  text();
                  text();
                  text();
                  text();
                  break;
                case 2:
                  text();
                  optional();
                  optional();
                  break;
                default:
                  return undefined;
              }
              opaque = true;
              return undefined;
            case 6:
              r.bytes(32);
              opaque = true;
              return undefined;
            default:
              throw new TypeError("Invalid kernel atom");
          }
        };
        const confidentiality: CfcConfClause[] = [];
        r.list(() => {
          const alts: string[] = [];
          r.list(() => {
            const value = atom();
            if (value !== undefined) alts.push(value);
          });
          if (!opaque) {
            if (alts.length === 0) {
              opaque = true;
            } else {
              confidentiality.push(
                alts.length === 1 ? alts[0]! : { anyOf: alts },
              );
            }
          }
        });
        r.list(() => {
          switch (r.u8()) {
            case 0:
              text();
              if (r.bool()) atom();
              return;
            case 1:
              text();
              optional();
              return;
            case 2: {
              const source = r.u8();
              if (source > 3 || (source === 1 && r.u8() !== 0)) {
                throw new TypeError("Invalid external ingest");
              }
              text();
              text();
              text();
              text();
              if (source === 3) text();
              return;
            }
            case 3:
            case 4:
              text();
              return;
            default:
              throw new TypeError("Invalid integrity atom");
          }
        });
        r.end();
        if (opaque) return undefined;
        return confidentiality.length ? { confidentiality } : {};
      } catch {
        return undefined;
      }
    };

    /** Checks every class on a baseline or live delta before minting handles. */
    const checked = function (
      name: string,
      tool: RowTool,
      delivery: FirstMessage | FrameMessage,
      subId: number,
      current: number,
    ) {
      const resolveClass = bound.resolveClass ?? decodeKernelClass;
      const label = check(
        bound.label(
          delivery.kind === "first"
            ? { kind: "view", name, delivery }
            : { kind: "delta", name, delivery },
        ),
      );
      if (delivery.labels.length) {
        const reader = new FrameReader(delivery.labels, "payload");
        reader.list(() => {
          reader.u32();
          check(resolveClass(reader.blob()));
        });
        reader.end();
      }
      const rows = decodeRows(delivery, subId, description);
      if (
        rows.instance !== target.instance || rows.view !== tool.id ||
        current !== turn
      ) {
        throw new Error("Unexpected row delivery");
      }
      for (const edit of rows.edits) {
        if ("label" in edit && edit.label) {
          check(resolveClass(edit.label));
        }
        if (edit.kind === "update") {
          for (const field of edit.fields.values()) {
            for (const bytes of field?.labels ?? []) {
              check(resolveClass(bytes));
            }
          }
        }
      }
      return { rows, label };
    };

    /** Shares the handle boundary across one-shot and following deliveries. */
    const present = function (rows: RowDelivery) {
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
          const removed = [...edit.fields].filter(([, column]) => !column).map((
            [id],
          ) => id);
          return {
            kind: edit.kind,
            handle,
            fields,
            ...(removed.length ? { removed } : {}),
          };
        });

      return { edits, hasMore: rows.hasMore };
    };

    /** Maps one stable tool identity to the session's receipt. */
    const receipt = function (
      name: string,
      outcome: EventOutcome,
      current: number,
    ) {
      if (outcome.kind === "plan-changed") stale = true;
      const label = check(bound.label({ kind: "verb", name, outcome }));
      if (current !== turn) throw new Error("Turn ended");
      return { ...formatToolOutcomeForModel(outcome, handles), label };
    };

    return {
      /** Permanent coordinates selected before description, even for a bound name. */
      target: { ...target },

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
        return { value: present(rows), label, positions };
      },

      /** Follows requests without polling. Canceling releases server demand. */
      followTool(
        name: string,
        args: unknown = {},
        options: Parameters<typeof read>[2] = {},
      ) {
        currentInterface();
        const tool = views.get(name);
        if (!tool || tool.kind === "verb") throw new Error("Unknown row view");
        const parameters = encodeToolArguments(tool, args, handles);
        const stream = session.follow(tool.id, parameters, {
          projection: options.projection,
          window: options.window ?? { cursor: new Uint8Array(), count: 50 },
        });
        return stream.pipeThrough(
          new TransformStream({
            transform({ message, subId }, controller) {
              currentInterface();
              const { rows, label } = checked(name, tool, message, subId, turn);
              const positions = message.kind === "first"
                ? message.positions
                : message.deltas.find((d) => d.subId === subId)!.positions;
              controller.enqueue({
                kind: message.kind,
                value: present(rows),
                label,
                positions,
              });
            },
          }),
        );
      },

      /** Queries the same target after a timeout, including from a fresh session. */
      async outcome(
        name: string,
        responseId: string,
        ordinal: number,
        originalTarget?: string,
      ) {
        const tool = verbs.get(name);
        if (!tool || tool.toolClass === "proposal-required") {
          throw new Error("Unknown row verb");
        }
        const current = turn;
        const id = deriveToolCallEventId(responseId, ordinal).toHex();
        const call = calls.get(id);
        const site = outcomeTarget({ ...target, handler: tool.id });
        if (
          call &&
          (call.event.handler !== tool.id ||
            originalTarget && originalTarget !== site)
        ) throw new Error("Conflicting tool call identity");
        const state = await session.outcome(originalTarget ?? site, id);
        session.live();
        if (state.kind !== "found") {
          interfaceLabel();
          return {
            status: state.kind,
            clientEventId: id,
            ...(state.kind === "not-recorded"
              ? { trimmedBeforeMs: state.trimmedBeforeMs }
              : {}),
          };
        }
        if (call) call.pending = Promise.resolve(state.outcome);
        return receipt(name, state.outcome, current);
      },

      /** Installs a guarded bundle under the space instance's owner authority. */
      async save(
        bundle: SourceBundle,
        condition: SaveCondition,
        responseId: string,
        ordinal: number,
        lockMode: LockMode = "check",
      ) {
        currentInterface();
        const { scope } = agent;
        if (
          agent.directory?.entity !== "~space" || scope.role !== "owner" ||
          !condition ||
          scope.verbs !== "all" &&
            !scope.verbs.some(([lineage, name]) =>
              lineage.toHex() === description.lineage && name === "save"
            )
        ) throw new Error("Row save requires owner scope");
        const clientEventId = deriveToolCallEventId(responseId, ordinal)
          .toHex();
        const result = await session.save({
          bundle,
          condition,
          clientEventId,
          lockMode,
        });
        const label = check(bound.label({ kind: "save", receipt: result }));
        return { value: result, label };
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
          store.put(call.event);
          return { status: "ProposalRequired", proposalId: id } as const;
        }
        call.pending ??= session.invoke(call.event);
        let outcome;
        try {
          outcome = await call.pending;
        } catch (error) {
          if (!(error instanceof Deno.errors.TimedOut)) throw error;
          return {
            status: "unsettled",
            clientEventId: id,
            target: outcomeTarget(call.event),
            retryable: false,
          } as const;
        }
        if (outcome.kind === "busy") call.pending = undefined;
        return receipt(name, outcome, current);
      },

      /** Directory containing unsigned CRAB events for the trusted shell. */
      proposalDirectory: store.directory,

      /** Returns private copies to the trusted review surface. */
      proposals() {
        interfaceLabel();
        return store.list();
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
