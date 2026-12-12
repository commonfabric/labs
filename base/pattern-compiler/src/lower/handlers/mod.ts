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
  HandlerDef,
  HandlerId,
  InputDef,
  TypeId,
  VerbId,
} from "../../plan/schema.ts";
import { parameterPath } from "../bindings.ts";
import type { LoweredDeclarations } from "../declarations/mod.ts";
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
  const binding = resolveValue(checker, expression);
  if (!ts.isCallExpression(binding)) return;
  const symbol = symbolAt(checker, binding.expression);
  const factory = resolveValue(checker, binding.expression);
  const id = (symbol && declarations.symbols.handlerBySymbol.get(symbol)) ??
    [...declarations.symbols.handlerCalls].find(([, call]) => call === factory)
      ?.[0];
  if (id === undefined) return;
  if (
    binding.arguments.length !== 1 ||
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
): LowerResult<ReadonlyMap<HandlerId, HandlerDef>> {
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

/** Resolves the factory's event contract even when the body ignores its event. */
export function handlerEventSource(
  checker: ts.TypeChecker,
  call: ts.CallExpression,
) {
  const annotated = call.typeArguments?.[0];
  if (annotated) {
    return { node: annotated, type: checker.getTypeFromTypeNode(annotated) };
  }
  const body = call.arguments[0] && bodyOf(checker, call.arguments[0]);
  const event = body?.parameters[0];
  return event && { node: event, type: checker.getTypeAtLocation(event) };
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
  const record = declarations.internType(eventType, event.node);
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
      const path = childPath(pattern, name);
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
      if (collection !== undefined) {
        fields.set(name, { collection });
        continue;
      }
      const field = declarations.symbols.fieldByPath.get(path);
      const row = field && declarations.relations.get(field.relation);
      if (field && row && binding.kind.variant === "Value") {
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
          name === "issuer" || name === "time" || name === "utcDay" ||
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
      effects: lowered.value.effects,
    },
    diagnostics: lowered.diagnostics,
  };
}
