/** Lowers handler factories and statically bound verbs to plan entries. */

import ts from "typescript";

import {
  type Body,
  bodyOf,
  resolveValue,
  symbolAt,
} from "../../check/symbols.ts";
import type {
  FieldType,
  FieldUse,
  HandlerDef,
  HandlerId,
  InputDef,
  TypeId,
  VerbId,
} from "../../plan/schema.ts";
import { parameterPath } from "../bindings.ts";
import type { LoweredDeclarations } from "../declarations/mod.ts";
import { handlerEventSource } from "../declarations/source.ts";
import { childPath } from "../declarations/types.ts";
import type { HandlerParameter } from "../expressions/body.ts";
import {
  type LowerDiagnostic,
  lowerFunction,
  type LowerResult,
} from "../expressions/mod.ts";
import {
  type ExpressionLowerContext,
  LoweringError,
  refuse,
} from "../expressions/context.ts";

/** The source bindings and state of one entry pattern. */
export interface HandlerLowerContext {
  readonly expressions: ExpressionLowerContext;
  readonly declarations: LoweredDeclarations;
  readonly pattern: string;
  readonly body: Body;
  readonly exports: ReadonlyMap<string, ts.Expression>;
}

/** A resolved handler declaration plus its selected instance binding. */
export interface BoundHandler {
  readonly id: HandlerId;
  readonly call: ts.CallExpression;
}

/** Resolves a statically bound handler through immutable source aliases. */
export function resolveBoundHandler(
  context: ExpressionLowerContext,
  declarations: LoweredDeclarations,
  expression: ts.Expression,
  state: ts.ParameterDeclaration | undefined,
): BoundHandler | undefined {
  const checker = context.checker;
  let binding = resolveValue(checker, expression);
  if (ts.isPropertyAccessExpression(binding)) {
    const name = binding.name.text;
    const target = resolveValue(checker, binding.expression);
    const object =
      ts.isConditionalExpression(target) && ts.isIdentifier(target.whenFalse) &&
        target.whenFalse.text === "undefined"
        ? target.whenTrue
        : target;
    if (ts.isObjectLiteralExpression(object)) {
      const property = object.properties.find((p) =>
        p.name?.getText() === name
      );
      if (property && ts.isPropertyAssignment(property)) {
        binding = resolveValue(checker, property.initializer);
      }
    }
  }
  if (!ts.isCallExpression(binding)) return;
  const symbol = symbolAt(checker, binding.expression);
  const factory = resolveValue(checker, binding.expression);
  const id = (symbol && declarations.symbols.handlerBySymbol.get(symbol)) ??
    [...declarations.symbols.handlerCalls].find(([, call]) => call === factory)
      ?.[0];
  if (id === undefined) return;
  if (
    binding.arguments.length !== 1 ||
    !declarations.symbols.selected?.has(id) &&
      parameterPath(checker, binding.arguments[0], state)?.length !== 0
  ) {
    refuse(
      binding,
      "Binding a handler to projected or remote state needs a composition binding.",
    );
  }
  return { id, call: declarations.symbols.handlerCalls.get(id)! };
}

/** Builds handler entries and their complete declarations before publishing a plan. */
export function lowerHandlers(
  context: HandlerLowerContext,
): LowerResult<Map<HandlerId, HandlerDef>> {
  const diagnostics: LowerDiagnostic[] = [];
  try {
    const { declarations, expressions, pattern } = context;
    const exports = new Map<HandlerId, VerbId>();
    for (const [name, value] of context.exports) {
      const verb = declarations.symbols.verbByPath.get(
        childPath(pattern, name),
      );
      if (verb === undefined) continue;
      const handler = resolveBoundHandler(
        expressions,
        declarations,
        value,
        context.body.parameters[0],
      );
      if (!handler) {
        refuse(
          value,
          "The exported verb needs a statically resolved handler factory.",
        );
      }
      if (exports.has(handler.id)) {
        refuse(value, "A handler can export one verb in this plan format.");
      }
      exports.set(handler.id, verb);
    }
    const entries = new Map<HandlerId, HandlerEntry>();
    const layouts = new Map<TypeId, HandlerEntry["fields"]>();
    for (const [id, call] of declarations.symbols.handlerCalls) {
      const entry = handlerEntry(context, call);
      if (declarations.callerRequirements.has(id) && !exports.has(id)) {
        refuse(
          call,
          "A whole-event integrity requirement needs an exported verb.",
        );
      }
      entries.set(id, entry);
      layouts.set(entry.type, entry.fields);
    }
    const handlers = new Map<HandlerId, HandlerDef>();
    for (const [id, entry] of entries) {
      const value = lowerWithState(
        {
          ...context,
          expressions: {
            ...expressions,
            resolveField(row, name) {
              const field = layouts.get(row)?.get(name);
              return field
                ? {
                  fieldId: field.id,
                  typeId: field.type.ty,
                  optional: field.type.optional,
                }
                : expressions.resolveField?.(row, name);
            },
            resolveSend(expression) {
              const bound = resolveBoundHandler(
                expressions,
                declarations,
                expression,
                entry.body.parameters[1],
              );
              const target = bound && entries.get(bound.id);
              if (bound && target) {
                return { handler: bound.id, event: target.type };
              }
            },
          },
        },
        entry.body,
        entry.type,
        exports.get(id),
        declarations.symbols.selected?.get(id),
      );
      for (const diagnostic of value.diagnostics) {
        diagnostics.push(diagnostic);
      }
      if (!value.value) return { value: undefined, diagnostics };
      handlers.set(id, value.value);
    }
    return { value: handlers, diagnostics };
  } catch (error) {
    if (!(error instanceof LoweringError)) throw error;
    return {
      value: undefined,
      diagnostics: [...diagnostics, error.diagnostic],
    };
  }
}

interface HandlerEntry {
  readonly body: Body;
  readonly type: TypeId;
  readonly fields: ReadonlyMap<
    string,
    { readonly id: number; readonly type: FieldType }
  >;
}

function handlerEntry(
  context: HandlerLowerContext,
  call: ts.CallExpression,
): HandlerEntry {
  const { expressions, declarations } = context;
  const { checker } = expressions;
  const body = call.arguments[0] && bodyOf(checker, call.arguments[0]);
  if (!body) refuse(call, "The handler must resolve to an authored function.");
  const event = handlerEventSource(checker, call);
  const fields = new Map<
    string,
    { readonly id: number; readonly type: FieldType }
  >();
  const eventType = event?.type;
  if (
    !eventType || eventType.flags & (ts.TypeFlags.Void | ts.TypeFlags.Undefined)
  ) {
    return {
      body,
      type: expressions.internTypeDef({ variant: "Row", fields: new Map() }),
      fields,
    };
  }
  const record = declarations.eventType(call, event);
  const def = expressions.typeDef(record);
  if (def.variant !== "Record") {
    refuse(event.node, "A handler event needs a record of named event fields.");
  }
  for (const { name } of eventType.getProperties()) {
    const id = declarations.recordField(record, name);
    if (id !== undefined) fields.set(name, { id, type: def.fields.get(id)! });
  }
  return { body, type: declarations.eventRow(record), fields };
}

function lowerWithState(
  context: HandlerLowerContext,
  body: Body,
  argumentRowType: number,
  exportedVerb: VerbId | undefined,
  selected?: ReadonlyMap<string, string>,
): LowerResult<HandlerDef> {
  const { expressions, declarations, pattern } = context;
  const { checker } = expressions;
  const parameters = [argumentRowType];
  const state = new Map<number, number>();
  const fields = new Map<string, HandlerParameter>();
  const authoredState = body.parameters[1];
  if (authoredState?.initializer || authoredState?.dotDotDotToken) {
    refuse(
      authoredState,
      "A handler state parameter needs a fixed instance binding.",
    );
  }
  const fieldArgument = (ty: number, input: number, definition?: InputDef) => {
    if (parameters.length >= 64) {
      refuse(authoredState, "A handler supports at most 63 state bindings.");
    }
    if (definition) declarations.inputs.set(input, definition);
    const parameter = parameters.push(ty) - 1;
    state.set(parameter, input);
    return parameter;
  };
  if (authoredState) {
    for (
      const { name } of checker.getTypeAtLocation(authoredState).getProperties()
    ) {
      const path = childPath(pattern, selected?.get(name) ?? name);
      const input = declarations.symbols.inputByPath.get(path);
      const binding = input === undefined
        ? undefined
        : declarations.inputs.get(input);
      if (!binding || input === undefined) {
        refuse(
          authoredState,
          `Handler state member ${name} is absent from the entry pattern.`,
        );
      }
      const collection = declarations.symbols.relationByPath.get(path);
      if (collection !== undefined && !binding.wish) {
        fields.set(name, { collection });
        continue;
      }
      const field = declarations.symbols.fieldByPath.get(path);
      const row = field && declarations.relations.get(field.relation);
      if (field && row && !binding.wish && binding.kind.variant === "Value") {
        const ty = expressions.internTypeDef({
          variant: "Reference",
          kind: {
            variant: "Writable",
            rowType: row.rowType,
            field: field.field,
          },
        });
        const internal = declarations.symbols.handlerStateByPath.get(path);
        if (internal === undefined) {
          refuse(
            authoredState,
            `No locked writable state binding for ${name}.`,
          );
        }
        const parameter = fieldArgument(ty, internal, {
          ty,
          kind: {
            variant: "Reference",
            reads: new Set([field.field]),
            writes: new Set([field.field]),
          },
          default: undefined,
          requiresIntegrity: undefined,
        });
        fields.set(name, { parameter, input: internal, field, writable: true });
      } else {
        fields.set(name, {
          parameter: fieldArgument(binding.ty, input),
          input,
        });
      }
    }
  }
  const ambient = body.parameters[2];
  const result = expressions.internTypeDef({ variant: "Unit" });
  const lowered = lowerFunction(
    {
      ...expressions,
      resolveContext(node) {
        const path = parameterPath(checker, node, ambient);
        if (path?.length !== 1) return;
        const name = path[0];
        if (
          name === "issuer" || name === "sessionKey" || name === "time" ||
          name === "utcDay" ||
          name === "random"
        ) return name;
      },
    },
    body,
    {
      kind: { variant: "Handler" },
      parameters,
      result,
      handler: { state: authoredState, fields },
    },
  );
  if (!lowered.value) {
    return { value: undefined, diagnostics: lowered.diagnostics };
  }
  for (const [parameter, input] of state) {
    const definition = declarations.inputs.get(input)!;
    if (definition.kind.variant !== "Reference") continue;
    const { reads, writesThroughParameters } = lowered.value.effects;
    declarations.inputs.set(input, {
      ...definition,
      kind: {
        variant: "Reference",
        reads: new Set([
          ...definition.kind.reads,
          ...reads.throughParameters.get(parameter) ?? [],
        ]),
        writes: new Set([
          ...definition.kind.writes,
          ...writesThroughParameters.get(parameter) ?? [],
        ]),
      },
    });
  }
  const functionId = expressions.addFunction(lowered.value);
  return {
    value: {
      function: functionId,
      argumentRowType,
      result,
      state,
      exportedVerb,
      bound: false,
      effects: lowered.value.effects,
    },
    diagnostics: lowered.diagnostics,
  };
}

/** Classifies an event from its verified effects and the locked state bindings. */
export function handlerRoute(
  id: HandlerId,
  handler: HandlerDef,
  declarations: LoweredDeclarations,
) {
  const { effects, state } = handler;
  const { reads } = effects;
  const session = (relation: number) =>
    declarations.relations.get(relation)?.scope.variant === "PerSession";
  const writes = new Set([
    ...effects.creates,
    ...effects.removes,
    ...[...effects.writes].map((f) => f.relation),
  ]);
  const writtenInputs = new Set<number>();
  const sessionReads = new Map<string, FieldUse>();
  let readsDurable = false;
  const observe = (use: FieldUse) => {
    if (session(use.relation)) {
      sessionReads.set(`${use.relation}:${use.field}`, use);
    } else readsDurable = true;
  };
  for (const field of reads.fields) observe(field);
  const { handlerStateByPath, fieldByPath, inputByPath } = declarations.symbols;
  const paths = new Map(
    [...handlerStateByPath].map(([path, input]) => [input, path]),
  );
  const capture = (parameter: number) => {
    const input = state.get(parameter);
    return input === undefined ? undefined : paths.get(input);
  };
  let unknownWrite = false;
  let needsIntegrity = false;
  let unknownRead = false;
  for (const [parameter, fields] of reads.throughParameters) {
    const path = capture(parameter);
    const field = path && fieldByPath.get(path);
    if (field && fields.size === 1 && fields.has(field.field)) observe(field);
    else unknownRead = true;
  }
  for (const [parameter, fields] of effects.writesThroughParameters) {
    const path = capture(parameter);
    const field = path && fieldByPath.get(path);
    if (!path || !field || fields.size !== 1 || !fields.has(field.field)) {
      unknownWrite = true;
      continue;
    }
    writes.add(field.relation);
    const input = inputByPath.get(path);
    if (input !== undefined) writtenInputs.add(input);
    const destination = declarations.relations.get(field.relation)?.fields.get(
      field.field,
    );
    needsIntegrity ||= destination?.ty.requiresIntegrity !== undefined ||
      destination?.writeCeiling !== undefined;
  }
  const external = effects.sends.size || effects.effects.size ||
    effects.createsInstances.size;
  const wishes = [...state.values()].some((input) =>
    declarations.inputs.get(input)?.wish
  );
  const reason = () => {
    if ([...effects.context].some(({ variant }) => variant === "SessionKey")) {
      return "the handler uses the authenticated signing key";
    }
    if (wishes) return "the handler reads a named root export";
    if (external) {
      return "the handler sends an event, schedules an effect, or creates an instance";
    }
    if (
      [...effects.context].some(({ variant }) =>
        variant === "Time" || variant === "Random"
      )
    ) {
      return "the handler uses server time or randomness";
    }
    if (
      unknownWrite || needsIntegrity ||
      declarations.callerRequirements.has(id) ||
      [...writes].some((relation) => {
        const policies = declarations.relations.get(relation)!.policies;
        return policies.authorizedWriters !== undefined ||
          policies.writeCeiling !== undefined ||
          policies.authorship !== undefined ||
          policies.representedPrincipal !== undefined;
      })
    ) return "the handler needs server authority";
    if (
      unknownRead || [...reads.relations].some((r) => !session(r)) ||
      [...reads.fields].some((f) => !session(f.relation)) ||
      effects.removes.size ||
      [...effects.writes].some((f) => !session(f.relation))
    ) {
      return "the handler needs rows beyond its bound inputs and support lookups";
    }
  };
  const seen = new Set<TypeId>();
  const needsEvidence = (field: FieldType): boolean => {
    if (field.requiresIntegrity !== undefined) return true;
    if (seen.has(field.ty)) return false;
    seen.add(field.ty);
    const type = declarations.types[field.ty];
    return type?.variant === "Record" &&
      [...type.fields.values()].some(needsEvidence);
  };
  const event = declarations.types[handler.argumentRowType];
  const eventPolicy = event?.variant !== "Row" ||
    [...event.fields.values()].some(needsEvidence);
  const confirmedReason = reason() ??
    (eventPolicy ? "the event needs server authority" : undefined);
  // A captured field is also recorded as a read of its bound input.
  const capturedReads = new Set(
    [...reads.throughParameters.keys()].map((param) => state.get(param)),
  );
  const localFloor = (id: number | undefined): boolean => {
    if (id === undefined) return true;
    const def = declarations.policies.get(id);
    return def !== undefined &&
      def.integrity.variant === "None" &&
      def.authorship === undefined &&
      def.representedPrincipal === undefined &&
      def.authorizedWriters === undefined &&
      [...def.confidentiality.clauses].every((clause) =>
        [...clause.alternatives].every((atom) => atom.kind !== 11)
      );
  };
  const local = !confirmedReason && !readsDurable &&
    [...reads.inputs].every((input) => capturedReads.has(input)) &&
    !reads.queries.size && writes.size > 0 &&
    ![...state.values()].some((input) =>
      declarations.inputs.get(input)?.requiresIntegrity !== undefined
    ) &&
    [
      ...writes,
      ...reads.relations,
      ...sessionReads.values().map((f) => f.relation),
    ]
      .every((id) => {
        const relation = declarations.relations.get(id);
        return session(id) && relation !== undefined &&
          relation.policies.writeCeiling === undefined &&
          relation.policies.authorizedWriters === undefined &&
          localFloor(relation.policies.declaredFloor) &&
          localFloor(relation.policies.existence) &&
          [...relation.fields.values()].every((f) =>
            localFloor(f.floor) && f.writeCeiling === undefined &&
            f.ty.requiresIntegrity === undefined
          );
      });
  return {
    local,
    sessionReads: new Set(sessionReads.values()),
    writtenInputs,
    confirmedReason,
  };
}
