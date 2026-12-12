/** Connects verified-shape view projections and event bindings to the plan. */

import ts from "typescript";

import { resolveValue, unwrap } from "../../check/symbols.ts";
import type {
  EventArgument,
  EventBinding,
  FieldType,
  HandlerDef,
  QueryDef,
  TemplateDef,
  TypeId,
  ViewDef,
} from "../../plan/schema.ts";
import type { assembly } from "../assembly.ts";
import type { LoweredDeclarations } from "../declarations/mod.ts";
import { type BodyScope, buildExpression } from "../expressions/body.ts";
import {
  type LowerDiagnostic,
  LoweringError,
  refuse,
} from "../expressions/context.ts";
import { type LoweredQuery, lowerQuery } from "../expressions/mod.ts";
import { buildProjection } from "../expressions/query.ts";
import { nameOf, singleResult } from "../expressions/syntax.ts";
import { handlerEventSource, resolveBoundHandler } from "../handlers/mod.ts";
import {
  lowerView,
  type ViewGuard,
  type ViewLowerContext,
  type ViewScope,
  type ViewValueUse,
} from "./mod.ts";

type Value = ReturnType<BodyScope["expression"]>;

interface Column {
  readonly node: ts.Expression;
  readonly type: FieldType;
  readonly guards: readonly ViewGuard[];
  readonly use?: ViewValueUse;
}

interface ViewProjection {
  readonly node: ts.Expression;
  readonly query: number;
  readonly columns: Map<number, Column>;
  readonly source?: LoweredQuery;
  readonly parameter?: ts.ParameterDeclaration;
}

/** Lowers the entry UI and every reachable item template. */
export function assembleViews(
  state: ReturnType<typeof assembly>,
  declarations: LoweredDeclarations,
  handlers: ReadonlyMap<number, HandlerDef>,
  expression: ts.Expression,
  stateParameter: ts.ParameterDeclaration | undefined,
  diagnostics: LowerDiagnostic[],
): {
  readonly views: ReadonlyMap<number, ViewDef>;
  readonly templates: ReadonlyMap<number, TemplateDef>;
} {
  const { context, queries, reserveQuery } = state;
  const { checker } = context;
  const templates = new Map<number, TemplateDef>();
  const root = 0;
  const projections = new Map<number, ViewProjection>([[root, {
    node: expression,
    query: reserveQuery(),
    columns: new Map(),
  }]]);
  const type = context.internTypeDef;
  const string = type({ variant: "String" });
  const bool = type({ variant: "Bool" });
  const number = type({ variant: "Number" });

  const addColumn = (scope: ViewScope, column: Column) => {
    const columns = projections.get(scope.view)!.columns;
    const field = columns.size;
    columns.set(field, column);
    return {
      field,
      ty: column.type.optional
        ? type({ variant: "Optional", value: column.type.ty })
        : column.type.ty,
    };
  };
  const shape = (id: TypeId): FieldType => {
    const definition = context.typeDef(id);
    return definition.variant === "Optional"
      ? { ty: definition.value, optional: true, requiresIntegrity: undefined }
      : { ty: id, optional: false, requiresIntegrity: undefined };
  };

  const emit = (column: Column, scope: BodyScope): Value => {
    const { node, use, type: field } = column;
    const optional = field.optional
      ? type({ variant: "Optional", value: field.ty })
      : undefined;
    const produce = () => {
      if (use?.variant === "Selector") return scope.condition(node);
      if (use?.variant === "Constant") {
        return scope.emit(
          { variant: "Constant", constant: use.constant },
          field.ty,
        );
      }
      if (use?.variant === "Attribute" && use.presence) {
        return scope.when(scope.condition(node), optional!, () => {
          const yes = scope.literal({ variant: "Bool", value: true });
          return scope.emit(
            { variant: "OptionalSome", value: scope.slot(yes) },
            optional!,
          );
        }, () => scope.emit({ variant: "OptionalNone" }, optional!));
      }
      return scope.expression(node, optional ?? field.ty);
    };
    const guarded = (index: number): Value => {
      const guard = column.guards[index];
      if (!guard) return produce();
      const condition = scope.condition(guard.condition);
      const absent = () =>
        optional === undefined
          ? scope.literal({ variant: "Bool", value: false })
          : scope.emit({ variant: "OptionalNone" }, optional);
      return scope.when(
        condition,
        optional ?? field.ty,
        guard.when ? () => guarded(index + 1) : absent,
        guard.when ? absent : () => guarded(index + 1),
      );
    };
    return guarded(0);
  };
  const viewContext: ViewLowerContext = {
    program: context.program,
    checker,
    symbols: context.symbols,
    literalTypes: { string, bool, number },
    internConstant: context.internConstant,
    internTemplate(definition) {
      const id = templates.size;
      templates.set(id, definition);
      return id;
    },
    bindValueExpr(node, scope, use) {
      const artifact = use.variant === "Constant"
        ? declarations.constants[use.constant]
        : undefined;
      const field = shape(
        use.variant === "Selector" ||
          (use.variant === "Attribute" && use.presence)
          ? bool
          : artifact?.variant === "Value"
          ? artifact.ty
          : declarations.internType(checker.getTypeAtLocation(node), node),
      );
      const optional = field.optional ||
        use.variant === "Attribute" && use.presence ||
        use.variant !== "Selector" && scope.guards.length > 0;
      return addColumn(scope, {
        node,
        type: { ...field, optional },
        guards: scope.guards,
        use,
      });
    },
    bindListSource(node, scope, callback) {
      if (scope.item || scope.guards.length) {
        refuse(
          node,
          "A nested or conditional list needs a view query bound to its enclosing row.",
        );
      }
      const result = lowerQuery(context, node);
      for (const diagnostic of result.diagnostics) diagnostics.push(diagnostic);
      const source = result.value;
      if (!source) throw new LoweringError(result.diagnostics[0]);
      if (
        source.cardinality !== "Many" ||
        source.definition.identity.variant === "Untraced" ||
        source.arguments.size
      ) return;
      const view = projections.size;
      projections.set(view, {
        node,
        query: source.query,
        source,
        columns: new Map(),
        parameter: callback.parameters[0],
      });
      const count = context.internConstant({
        variant: "Value",
        ty: type({ variant: "Int" }),
        value: { variant: "Int", value: (1n << 63n) - 1n },
      });
      return {
        view,
        query: source.query,
        key: source.definition.identity,
        window: {
          order: [
            {
              column: { variant: "InputOrder" },
              direction: { variant: "Ascending" },
            },
            {
              column: { variant: "RowIdentity" },
              direction: { variant: "Ascending" },
            },
          ],
          anchor: { variant: "Start" },
          direction: { variant: "Ascending" },
          offset: undefined,
          count: { variant: "Constant", id: count },
        },
      };
    },
    bindEventHandler(event, expr, scope): EventBinding | undefined {
      const callback = resolveValue(checker, expr);
      const closure =
        ts.isArrowFunction(callback) || ts.isFunctionExpression(callback)
          ? singleResult(callback.body)
          : undefined;
      const invocation = closure && ts.isCallExpression(closure)
        ? closure
        : undefined;
      const bound = resolveBoundHandler(
        context,
        declarations,
        invocation?.expression ?? expr,
        stateParameter,
      );
      if (!bound) return;
      const handler = handlers.get(bound.id);
      if (!handler) return;
      const row = context.typeDef(handler.argumentRowType);
      if (row.variant !== "Row") {
        throw new TypeError("Handler argument lacks a row layout.");
      }
      const eventSource = handlerEventSource(checker, bound.call);
      const authored = eventSource?.type;
      const typeId = row.fields.size && eventSource
        ? declarations.internType(eventSource.type, eventSource.node)
        : undefined;
      const arguments_ = new Map<number, EventArgument>();
      if (invocation && row.fields.size) {
        const object = invocation.arguments[0] &&
          unwrap(invocation.arguments[0]);
        if (
          !object || !ts.isObjectLiteralExpression(object) ||
          invocation.arguments.length !== 1
        ) return;
        if (scope.guards.length) {
          refuse(
            expr,
            "Guarded event captures need a projection scoped to the active template arm.",
          );
        }
        for (const property of object.properties) {
          if (
            !ts.isPropertyAssignment(property) &&
            !ts.isShorthandPropertyAssignment(property)
          ) return;
          const name = nameOf(property.name);
          const id = name !== undefined && typeId !== undefined
            ? declarations.recordField(typeId, name)
            : undefined;
          const value = ts.isPropertyAssignment(property)
            ? property.initializer
            : property.name;
          const field = id === undefined ? undefined : row.fields.get(id);
          if (id === undefined || !field) return;
          const column = addColumn(scope, {
            node: value,
            type: field,
            guards: [],
          });
          arguments_.set(id, { variant: "Column", field: column.field });
        }
      } else if (invocation?.arguments.length) {
        return;
      } else if (row.fields.size && authored && typeId !== undefined) {
        for (const { name } of authored.getProperties()) {
          const id = declarations.recordField(typeId, name);
          const field = id === undefined ? undefined : row.fields.get(id);
          if (id === undefined || !field) continue;
          const ty = context.typeDef(field.ty);
          if (ty.variant === "Reference") {
            arguments_.set(id, { variant: "Handle", name });
          } else if (["String", "Number", "Int", "Bool"].includes(ty.variant)) {
            arguments_.set(id, { variant: "Payload", name });
          } else {
            refuse(
              expr,
              `Event ${event} needs a payload projection for the structured field ${name}.`,
            );
          }
        }
      }
      const lookups = [...handler.effects.reads.queries].map((query) => {
        if (
          queries.get(query)?.parameters.some(({ source }) =>
            source.variant === "Caller"
          )
        ) {
          refuse(
            expr,
            "An event lookup needs explicit bindings for its caller parameters.",
          );
        }
        return { query, parameters: new Map<number, EventArgument>() };
      });
      const sessionReads = new Set([...handler.effects.reads.fields].filter(
        ({ relation }) =>
          declarations.relations.get(relation)?.scope.variant === "PerSession",
      ));
      return {
        target: { variant: "Handler", handler: bound.id },
        argumentRowType: handler.argumentRowType,
        arguments: new Map([...arguments_].sort(([a], [b]) => a - b)),
        lookups,
        sessionReads,
        prediction: { variant: "ConfirmedOnly" },
      };
    },
    describeView(view) {
      const projection = projections.get(view)!;
      const fields = new Map(
        [...projection.columns].map(([field, column]) => [field, column.type]),
      );
      const rowType = type({ variant: "Row", fields });
      const record = (scope: BodyScope) =>
        scope.emit({
          variant: "RecordNew",
          fields: [...projection.columns].map(([field, column]) => ({
            field,
            value: scope.slot(emit(column, scope)),
          })),
        }, rowType);
      let query: QueryDef;
      if (projection.source) {
        const { definition } = projection.source;
        const parameter = projection.parameter;
        const body = buildExpression(
          context,
          projection.node,
          [definition.output.rowType],
          rowType,
          (scope, [row]) => {
            if (parameter) scope.bindParameter(parameter.name, row);
            return record(scope);
          },
        );
        const functionId = context.addFunction(body);
        query = {
          ...definition,
          nodes: [...definition.nodes, {
            rowType,
            operator: {
              variant: "Map",
              from: definition.output,
              function: functionId,
              subKey: undefined,
            },
          }],
          output: { rowType, node: definition.nodes.length },
        };
      } else {
        query = buildProjection(context, projection.node, {
          sources: [...projection.columns.values()].flatMap((
            { node, guards, use },
          ) => [
            ...guards.map(({ condition }) => condition),
            ...(use?.variant === "Constant" ? [] : [node]),
          ]),
          type: rowType,
          emit: record,
        }, diagnostics);
      }
      queries.set(projection.query, query);
      return {
        query: projection.query,
        rowType,
        inputs: query.inputs,
        kept: undefined,
        demand: { variant: "Cold" },
        label: { variant: "Dynamic" },
      };
    },
    bindSubPattern(tag) {
      refuse(
        tag,
        "Pattern applications in views require M7.6 composition binding.",
      );
    },
  };
  const result = lowerView(expression, root, viewContext);
  if (!("views" in result)) {
    const [diagnostic] = result.diagnostics;
    throw new LoweringError({
      ...diagnostic,
      construct: "JSX",
      severity: "error",
    });
  }
  return { views: result.views, templates };
}
