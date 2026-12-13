/**
 * Plain evaluation of dialog handlers. The supplied array is the instance's
 * relation. Each rule firing returns one request for the handler's outbox.
 */

import { isPlainObject } from "@commonfabric/js-values/types";
import { utf8SortedKeysOf } from "@commonfabric/text/utf8";

/** Limits charged across a dialog and within each person's turn. */
export interface DialogBudget {
  /** Number of person messages that can start turns. */
  turns: number;

  /** Maximum model requests per person message. */
  stepsPerTurn: number;

  /** Maximum tool events per turn, including sibling calls. */
  hops: number;

  /** Fixed reservation for one model request. */
  chargePerRequest: number;

  /** Total charge including requests still pending. */
  chargeLimit: number;
}

/** A selected export with the compiler's input and result descriptors. */
export interface DialogTool {
  /** A view is read as the dialog principal. */
  readonly kind: "verb" | "view";

  /** A target parameter requires a handle from the current request. */
  readonly input: "string" | "string + handle";

  /** The display value appended by the tool handler. */
  readonly result: "string";

  /** Whether the handler must wait for the approval verb. */
  readonly confirmation?: boolean;
}

/** A call admitted from one response, before execution of the verb or view. */
export interface DialogCall {
  /** Stable identity within the space, independent of delivery attempts. */
  readonly response: string;

  /** Zero-based position in that response. */
  readonly ordinal: number;

  /** Export name selected from the turn's tools. */
  readonly name: string;

  /** Target selected from the handler's table. */
  readonly target?: string;

  /** Whether policy requires an explicit gesture. */
  readonly proposal: boolean;
}

/** One relation row, including the private inputs needed to resume it. */
export interface DialogMessage {
  /** Source of the message. */
  role: "person" | "model" | "toolCall" | "toolResult";

  /** Only a settled person message or tool result can trigger a rule. */
  state: "pending" | "settled" | "error" | "stopped";

  /** Message content or inert tool argument. */
  text: string;

  /** Class supplied by the event or response handler. */
  label: number;

  /** Model request key retained for duplicate suppression. */
  request?: string;

  /** Event already consumed for this request, including failed replies. */
  response?: string;

  /** Row identities in prompt order, private to the response handler. */
  handles?: readonly string[];

  /** Amount reserved when the request was issued. */
  charge?: number;

  /** Dispatch data for a tool call or proposal. */
  call?: DialogCall;
}

/** Trusted bindings for plain evaluation. Label classes belong to one space. */
export interface DialogOptions {
  /** Installed model destination. */
  sink: string;

  /** Text included in each request. */
  system: string;

  /** Names and types from the instance interface. */
  tools?: Readonly<Record<string, DialogTool>>;

  /** Overrides for the default finite limits. */
  budget?: Partial<DialogBudget>;

  /** Stored state supplied when reapplying the pattern. */
  rows?: DialogMessage[];

  /** Joins all prompt labels and checks sink fit. Undefined refuses the send. */
  authorize?: (sink: string, labels: readonly number[]) => number | undefined;

  /** Checks the supplied integrity and all control labels at the export's commit gate. */
  execute?: (
    call: DialogCall,
    input: string,
    label: number,
    control: readonly number[],
  ) => { text: string; label: number } | undefined;

  /** Verifies a person gesture for the exact proposal and returns its class. */
  verifyGesture?: (
    proposal: Readonly<DialogMessage>,
    evidence: string,
  ) => number | undefined;
}

/**
 * Selects named verbs and views from a decoded plan. The dialog protocol
 * carries one text argument and at most one row handle. A unit verb returns
 * its commit status as text. Other signatures need a typed wrapper export.
 */
export function toolsFromExports(
  plan: {
    types: readonly {
      variant: string;
      kind?: unknown;
      fields?: ReadonlyMap<number, { ty: number; optional: boolean }>;
    }[];
    interface: {
      verbs: ReadonlyMap<
        number,
        { name: { current: string }; argumentRowType: number; result: number }
      >;
      outputs: ReadonlyMap<
        number,
        { name: { current: string }; rowType: number }
      >;
    };
    views: ReadonlyMap<number, unknown>;
  },
  names: readonly string[],
  confirmations: readonly string[] = [],
): Readonly<Record<string, DialogTool>> {
  const tools = new Map<string, DialogTool>();
  const selected = new Set(names);
  const text = (i: number) =>
    ["String", "Bytes"].includes(plan.types[i]?.variant);
  for (const verb of plan.interface.verbs.values()) {
    const name = verb.name.current;
    if (!selected.has(name)) continue;
    const row = plan.types[verb.argumentRowType];
    if (
      row?.variant !== "Row" || !row.fields ||
      !(text(verb.result) || plan.types[verb.result]?.variant === "Unit")
    ) continue;
    const fields = [...row.fields.values()];
    const target = fields.filter((field) => {
      const type = plan.types[field.ty];
      return type?.variant === "Reference" && isPlainObject(type.kind) &&
        type.kind.variant === "RowRef";
    });
    if (
      target.length > 1 || fields.length !== 1 + target.length ||
      fields.some((field) => field.optional) || !fields.some((field) =>
        text(field.ty)
      )
    ) continue;
    tools.set(name, {
      kind: "verb",
      input: target.length ? "string + handle" : "string",
      result: "string",
      confirmation: confirmations.includes(name),
    });
  }
  for (const [id, view] of plan.interface.outputs) {
    const name = view.name.current;
    if (!selected.has(name) || !plan.views.has(id)) continue;
    const row = plan.types[view.rowType];
    if (
      row?.variant !== "Row" || !row.fields || row.fields.size !== 1 ||
      ![...row.fields.values()].every((field) => text(field.ty))
    ) continue;
    if (tools.has(name)) throw new Error("Ambiguous dialog tool");
    tools.set(name, {
      kind: "view",
      input: "string",
      result: "string",
      confirmation: confirmations.includes(name),
    });
  }
  if (tools.size !== selected.size) {
    throw new Error("Unknown or unsupported dialog tool");
  }
  return Object.fromEntries(tools);
}

/** Extracts only the declarations a model needs, in plan name order. */
export function toolSchemas(tools: Readonly<Record<string, DialogTool>>) {
  return utf8SortedKeysOf(tools).map((name) => {
    const { input, result } = tools[name];
    return { name, input, result };
  });
}

/** Gives each request a distinct namespace without disclosing any row ID. */
function handle(request: string, index: number) {
  return "h" + request.slice(0, 24) + "-" + index;
}

/** Builds the same inert message payload used by the model connector. */
export function dialogPrompt(
  system: string,
  rows: readonly DialogMessage[],
  request: string,
  handles: readonly string[],
  tools: Readonly<Record<string, DialogTool>>,
) {
  const context = JSON.stringify({
    handles: handles.map((_, i) => handle(request, i)),
    tools: toolSchemas(tools),
  });
  return {
    system: system + "\n" + context +
      "\nReturn JSON {text:string,calls?:{name:string,input:string,handle?:string}[]}",
    prompt: JSON.stringify(rows.map(({ role, text, call }) => ({
      role: role === "person"
        ? "user"
        : role === "toolResult"
        ? "tool"
        : "assistant",
      content: call ? JSON.stringify({ name: call.name, input: text }) : text,
    }))),
  };
}

/** Validates the entire reply before exposing any calls to handlers. */
function decode(
  data: unknown,
  pending: DialogMessage,
  response: string,
  label: number,
  tools: Readonly<Record<string, DialogTool>>,
) {
  if (
    !isPlainObject(data) || typeof data.text !== "string" ||
    !Object.hasOwn(data, "text") ||
    Object.keys(data).some((k) => k !== "text" && k !== "calls")
  ) return;
  const items = Object.hasOwn(data, "calls") ? data.calls : [];
  if (!Array.isArray(items)) return;
  const calls: DialogMessage[] = [];
  const table = new Map(
    pending.handles?.map((id, i) => [handle(pending.request!, i), id]),
  );
  for (const item of items as unknown[]) {
    if (
      !isPlainObject(item) || typeof item.name !== "string" ||
      typeof item.input !== "string" ||
      !Object.hasOwn(item, "name") || !Object.hasOwn(item, "input") ||
      Object.keys(item).some((k) => !["name", "input", "handle"].includes(k)) ||
      !Object.hasOwn(tools, item.name)
    ) return;
    const tool = tools[item.name];
    const target = typeof item.handle === "string"
      ? table.get(item.handle)
      : undefined;
    if (
      (Object.hasOwn(item, "handle") || tool.input === "string + handle") &&
      target === undefined
    ) return;
    calls.push({
      role: "toolCall",
      state: "pending",
      text: item.input,
      label,
      call: {
        response,
        ordinal: calls.length,
        name: item.name,
        target,
        proposal: tool.confirmation === true,
      },
    });
  }
  return { text: data.text, calls };
}

/** Applies the messages relation and its verbs to a plain evaluation context. */
export function llmDialog(options: DialogOptions) {
  const rows = options.rows ?? [];
  const tools = options.tools ?? {};
  const budget = {
    turns: 32,
    stepsPerTurn: 8,
    hops: 16,
    chargePerRequest: 1,
    chargeLimit: 256,
    ...options.budget,
  };
  if (Object.values(budget).some((n) => !Number.isSafeInteger(n) || n < 0)) {
    throw new RangeError("Invalid dialog budget");
  }
  const pending = () => rows.find((m) => m.state === "pending");
  const turn = () => rows.slice(rows.findLastIndex((r) => r.role === "person"));
  const hops = () => turn().filter((r) => r.role === "toolCall").length;
  const triggered = () => {
    const last = rows.at(-1);
    return !pending() && last?.state === "settled" &&
      (last.role === "person" || last.role === "toolResult");
  };

  /** Runs a single call, using only the class of the response or verified gesture. */
  function dispatch(response: string, ordinal: number, evidence?: string) {
    const row = pending();
    const call = row?.call;
    if (
      !row || !call || call.response !== response || call.ordinal !== ordinal ||
      !Object.hasOwn(tools, call.name)
    ) return false;
    const proposal = call.proposal || tools[call.name].confirmation === true;
    if (proposal !== (evidence !== undefined)) return false;
    const label = evidence === undefined
      ? row.label
      : options.verifyGesture?.(row, evidence);
    if (label === undefined) return false;
    const control = rows.slice(rows.findLastIndex((r) => r.role === "model"))
      .map((r) => r.label);
    const result = options.execute?.(call, row.text, label, control);
    row.state = result ? "settled" : "error";
    if (!result) {
      for (const other of rows) {
        if (other.state === "pending") other.state = "stopped";
      }
    }
    rows.push({
      role: "toolResult",
      state: row.state,
      text: result?.text ?? "Tool refused",
      label: result?.label ?? label,
    });
    return result !== undefined;
  }

  return {
    /** Ordered messages for the current instance. */
    get messages() {
      return rows.map(({ role, state, text, label, call }) => ({
        role,
        state,
        text,
        label,
        proposal: call?.proposal && state === "pending"
          ? { name: call.name, response: call.response, ordinal: call.ordinal }
          : undefined,
      }));
    },

    /** Opens a new person turn when the preceding turn is complete. */
    addMessage(text: string, label = 0) {
      if (pending() || triggered()) return false;
      rows.push({ role: "person", state: "settled", text, label });
      return true;
    },

    /** Evaluates the trigger in a handler with a fresh outbox key. */
    rule(request: string, handles: readonly string[] = [], triggerLabel = 0) {
      if (!triggered()) return;
      if (
        !/^[0-9a-f]{64}$/.test(request) ||
        rows.some((m) => m.request?.slice(0, 24) === request.slice(0, 24))
      ) throw new Error("Invalid dialog request key");
      const turns = rows.filter((r) => r.role === "person").length;
      const steps = turn().filter((r) => r.role === "model").length;
      const cost = rows.reduce(
        (sum, r) => sum + (r.charge ?? 0),
        budget.chargePerRequest,
      );
      if (
        turns > budget.turns || steps >= budget.stepsPerTurn ||
        hops() >= budget.hops || cost > budget.chargeLimit
      ) {
        rows.push({
          role: "model",
          state: "stopped",
          text: "Budget exhausted",
          label: rows.at(-1)!.label,
        });
        return;
      }
      const labels = [triggerLabel, ...rows.map((r) => r.label)];
      const label = options.authorize
        ? options.authorize(options.sink, labels)
        : labels.every((n) => n === 0)
        ? 0
        : undefined;
      if (label === undefined) {
        rows.push({
          role: "model",
          state: "error",
          text: "Model request refused",
          label: rows.at(-1)!.label,
        });
        return;
      }
      const payload = dialogPrompt(
        options.system,
        rows,
        request,
        handles,
        tools,
      );
      rows.push({
        role: "model",
        state: "pending",
        text: "",
        label,
        request,
        handles: [...handles],
        charge: budget.chargePerRequest,
      });
      return { sink: options.sink, request, label, payload };
    },

    /** Consumes a labeled response once, retaining calls as separate events. */
    receive(request: string, response: string, data: unknown, label: number) {
      const row = pending();
      if (
        row?.role !== "model" || row.request !== request || !response ||
        rows.some((m) => m.response === response)
      ) return false;
      const reply = decode(data, row, response, label, tools);
      row.response = response;
      row.label = label;
      delete row.handles;
      if (reply && reply.calls.length > budget.hops - hops()) {
        row.state = "stopped";
        row.text = "Budget exhausted";
        return false;
      }
      row.state = reply ? "settled" : "error";
      row.text = reply?.text ?? "Model response refused";
      if (reply) {
        for (const call of reply.calls) rows.push(call);
      }
      return reply !== undefined;
    },

    /** Runs the next unconfirmed tool as a model event. */
    dispatchTool(response: string, ordinal: number) {
      return dispatch(response, ordinal);
    },

    /** Commits only a proposal covered by the person's evidence. */
    approveProposal(response: string, ordinal: number, evidence: string) {
      return dispatch(response, ordinal, evidence);
    },

    /** Ends pending work and returns the key to cancel, if any. */
    stop() {
      const next = pending();
      if (triggered()) {
        rows.push({
          role: "model",
          state: "stopped",
          text: "Stopped",
          label: rows.at(-1)!.label,
        });
      }
      for (const row of rows) {
        if (row.state === "pending") {
          row.state = "stopped";
          delete row.handles;
        }
      }
      return next?.request;
    },
  };
}

/** Applies the same bounded rule to a dialog with exported tools. */
export function agentDialog(
  options: DialogOptions & { tools: Readonly<Record<string, DialogTool>> },
) {
  return llmDialog(options);
}
