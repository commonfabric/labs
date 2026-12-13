/** Connects verified-shape view projections and event bindings to the plan. */

import ts from "typescript";

import type { Projection } from "../../flow/mod.ts";
import { bindApplication } from "../composition/mod.ts";
import { resolveValue, unwrap } from "../../check/symbols.ts";
import type {
  EventArgument,
  EventBinding,
  FieldType,
  HandlerDef,
  TemplateDef,
  TemplateNode,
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
  report,
} from "../expressions/context.ts";
import {
  buildProjection,
  prepareList,
  type QueryProjection,
} from "../expressions/query.ts";
import { initializer, nameOf, singleResult } from "../expressions/syntax.ts";
import { handlerEventSource } from "../declarations/source.ts";
import { handlerRoute, resolveBoundHandler } from "../handlers/mod.ts";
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
  readonly mount?: boolean;
  readonly literal?: ViewScope["literal"];
}

interface ViewProjection {
  readonly node: ts.Expression;
  readonly query: number;
  readonly columns: Map<number, Column>;
  readonly source?: ReturnType<typeof prepareList>;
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
  gate?: { condition: ts.Expression; fallback: ts.Expression },
  flow?: Projection[],
): {
  readonly views: ReadonlyMap<number, ViewDef>;
  readonly templates: ReadonlyMap<number, TemplateDef>;
} {
  const { context, queries, reserveQuery } = state;
  const { checker } = context;
  const templates = new Map<number, TemplateDef>();
  // Bindings acquire their template only after lowering its children.
  const predictions = new Map<EventBinding, {
    inputs: ReadonlySet<number>;
    holes: Set<number>;
  }>();
  const captures = new Map<number, ((row: number) => void)[]>();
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
    columns.set(field, { ...column, literal: scope.literal });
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
    if (column.literal) {
      const { parameter, value } = column.literal;
      scope.bindParameter(
        parameter.name,
        scope.expression(
          value,
          context.internType(checker.getTypeAtLocation(parameter)),
        ),
      );
    }
    const optional = field.optional
      ? type({ variant: "Optional", value: field.ty })
      : undefined;
    const produce = () => {
      if (use?.variant === "Selector") return scope.condition(node);
      if (use?.variant === "Constant") {
        const value = scope.emit(
          { variant: "Constant", constant: use.constant },
          field.ty,
        );
        return optional === undefined ? value : scope.emit(
          { variant: "OptionalSome", value: scope.slot(value) },
          optional,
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
    bindMemberView(node, scope) {
      const ty = declarations.internType(checker.getTypeAtLocation(node), node);
      const ref = context.typeDef(ty);
      if (ref.variant !== "Reference" || ref.kind.variant !== "Instance") {
        return;
      }
      const id = ref.kind.interface;
      const contract = state.requires.get(id);
      if (!contract) return;
      // The provider's root view occupies slot zero. Keep named queries separate.
      if (!contract.queries.has(root)) {
        const queries = new Map(contract.queries);
        queries.set(root, {
          name: { current: "UI", former: new Set() },
          parameters: [],
          rowType: type({ variant: "Row", fields: new Map() }),
        });
        state.requires.set(id, { ...contract, queries });
      }
      const { field } = addColumn(scope, {
        node,
        mount: true,
        type: { ...shape(ty), optional: scope.guards.length > 0 },
        guards: scope.guards,
      });
      return { field, ty, interface: id, view: root };
    },
    bindListSource(node, scope, callback) {
      if (scope.item) {
        refuse(
          node,
          "A nested or conditional list needs a view query bound to its enclosing row.",
        );
      }
      const source = prepareList(context, node, diagnostics);
      if (!source) return;
      const query = reserveQuery();
      const view = projections.size;
      projections.set(view, {
        node,
        query,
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
        query,
        key: source.key,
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
        ? declarations.eventType(bound.call, eventSource)
        : undefined;
      const arguments_ = new Map<number, EventArgument>();
      if (invocation && row.fields.size) {
        const object = invocation.arguments[0] &&
          unwrap(invocation.arguments[0]);
        if (
          !object || !ts.isObjectLiteralExpression(object) ||
          invocation.arguments.length !== 1
        ) return;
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
          } else if (
            ["String", "Number", "Int", "Bool", "Record"].includes(ty.variant)
          ) {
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
      const { local, sessionReads, confirmedReason, writtenInputs } =
        handlerRoute(bound.id, handler, declarations);
      // A bound verb carries the private handler and its captures over the
      // event transport without adding it to the public interface.
      let target: EventBinding["target"] = {
        variant: "Handler",
        handler: bound.id,
      };
      if (!local && handler.exportedVerb === undefined) {
        const signature = type({
          variant: "Signature",
          parameters: [handler.argumentRowType],
          result: handler.result,
        });
        type({ variant: "Reference", kind: { variant: "Verb", signature } });
        target = {
          variant: "VerbRef",
          reference: {
            variant: "Verb",
            handler: bound.id,
            state: new Map(
              [...handler.state].map((
                [parameter, input],
              ) => [parameter, { variant: "Input", input }]),
            ),
          },
        };
      }
      const holes = new Set<number>();
      const binding: EventBinding = {
        target,
        argumentRowType: handler.argumentRowType,
        arguments: new Map([...arguments_].sort(([a], [b]) => a - b)),
        lookups,
        sessionReads,
        prediction: local
          ? { variant: "SessionLocal" }
          : confirmedReason
          ? { variant: "ConfirmedOnly" }
          : { variant: "Predict", holes },
      };
      if (confirmedReason) {
        diagnostics.push({
          ...report(
            expr,
            `Waiting for confirmation because ${confirmedReason}.`,
            "notice",
            "CLIENT-50",
            event,
          ),
          rewrite: "The server returns the confirmed result in a frame.",
        });
      } else if (!local) {
        predictions.set(binding, { inputs: writtenInputs, holes });
      }
      return binding;
    },
    describeView(view) {
      const projection = projections.get(view)!;
      const fields = new Map(
        [...projection.columns].map(([field, column]) => [field, column.type]),
      );
      const rowType = type({ variant: "Row", fields });
      for (const capture of captures.get(view) ?? []) capture(rowType);
      const record = (scope: BodyScope) => {
        // A mount reads a handle directly. Omit its optional field on the
        // inactive arm so the active arm carries the unwrapped handle.
        const fields: { field: number; value: number }[] = [];
        const mounts: [number, Column][] = [];
        for (const [field, column] of projection.columns) {
          if (column.mount && column.guards.length) {
            mounts.push([field, column]);
          } else fields.push({ field, value: scope.slot(emit(column, scope)) });
        }
        let row = scope.emit(
          { variant: "RecordNew", fields: [...fields] },
          rowType,
        );
        for (const [position, [field, column]] of mounts.entries()) {
          const guarded = (index: number): Value => {
            const guard = column.guards[index];
            if (!guard) {
              const value = scope.expression(column.node, column.type.ty);
              return scope.emit({
                variant: "RecordNew",
                fields: [...fields, { field, value: scope.slot(value) }],
              }, rowType);
            }
            const next = () => guarded(index + 1);
            return scope.when(
              scope.condition(guard.condition),
              rowType,
              guard.when ? next : () => row,
              guard.when ? () => row : next,
            );
          };
          row = guarded(0);
          if (position + 1 < mounts.length) {
            const prior = scope.emit(
              { variant: "RowGet", row: scope.slot(row), field },
              type({ variant: "Optional", value: column.type.ty }),
            );
            fields.push({ field, value: scope.slot(prior) });
          }
        }
        return row;
      };
      const columns: QueryProjection = {
        item: projection.parameter
          ? { source: projection.node, parameter: projection.parameter }
          : undefined,
        sources: [...projection.columns.values()].flatMap((
          { node, guards, use },
        ) => [
          ...guards.map(({ condition }) => condition),
          ...(use?.variant === "Constant" ? [] : [node]),
        ]),
        type: rowType,
        emit: record,
      };
      const query = projection.source?.project(columns) ??
        buildProjection(context, projection.node, columns, diagnostics);
      flow?.push({
        node: projection.node,
        values: [...projection.columns.values()].flatMap(({ node, use }) =>
          use?.variant === "Constant" || use?.variant === "Selector"
            ? []
            : [node]
        ),
        controls: [
          ...(projection.source ? [projection.node] : []),
          ...[...projection.columns.values()].flatMap((
            { node, guards, use },
          ) => [
            ...guards.map((guard) => guard.condition),
            ...(use?.variant === "Selector" ? [node] : []),
          ]),
        ],
        query: projection.query,
      });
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
    bindSubPattern(tag, attributes, scope) {
      return bindApplication(
        state,
        declarations,
        tag,
        attributes,
        scope,
        (node, ty, bind) => {
          const column = addColumn(scope, {
            node,
            type: {
              ...shape(ty),
              optional: shape(ty).optional || scope.guards.length > 0,
            },
            guards: scope.guards,
          });
          if (column.ty === ty) {
            bind({ variant: "Column", field: column.field });
            return;
          }
          // The enclosing region mounts this application only on the present
          // arm. Its child consumes the unwrapped column from that row.
          const pending = captures.get(scope.view) ?? [];
          pending.push((row) => {
            const fn = buildExpression(
              context,
              node,
              [row],
              ty,
              (scope, [item]) => {
                const value = scope.emit({
                  variant: "RowGet",
                  row: scope.slot(item),
                  field: column.field,
                }, column.ty);
                scope.bind(node, value);
                return scope.expression(node, ty);
              },
            );
            bind({ variant: "Compute", function: context.addFunction(fn) });
          });
          captures.set(scope.view, pending);
        },
      );
    },
  };
  const result = lowerView(expression, root, viewContext, gate);
  if (!("views" in result)) {
    const [diagnostic] = result.diagnostics;
    throw new LoweringError({
      ...diagnostic,
      construct: "JSX",
      severity: "error",
    });
  }
  if (!predictions.size) return { views: result.views, templates };
  // Regions intern their arms first. Predicting a selector replaces the
  // whole arm, so its dependencies reach the parent through that selector.
  // Only hole IDs local to the binding's template can go on the wire.
  const dependencies = new Map<number, Set<number>>();
  for (const [id, template] of templates) {
    const columns = projections.get(template.view)!.columns;
    const affected = new Map<number, Set<number>>();
    const inputs = new Set<number>();
    dependencies.set(id, inputs);
    const observe = (input: number, hole: number) => {
      inputs.add(input);
      const holes = affected.get(input) ?? new Set<number>();
      holes.add(hole);
      affected.set(input, holes);
    };
    for (const [hole, definition] of template.holes) {
      if (definition.sink.variant === "Trusted") continue;
      const column = columns.get(definition.field)!;
      const seen = new Set<ts.Node>();
      const visit = (part: ts.Node): void => {
        if (seen.has(part)) return;
        seen.add(part);
        if (ts.isExpression(part)) {
          const input = context.resolveInput?.(part);
          if (input?.singleton) return observe(input.input, hole);
          const alias = initializer(context, part);
          if (alias) return visit(alias);
        }
        ts.forEachChild(part, visit);
      };
      visit(column.node);
      for (const guard of column.guards) visit(guard.condition);
    }
    const events: EventBinding[] = [];
    const collect = (node: TemplateNode): void => {
      if (node.variant === "Region") {
        const arms = [...node.arms.values()];
        if (node.default !== undefined) arms.push(node.default);
        for (const arm of arms) {
          for (const input of dependencies.get(arm)!) {
            observe(input, node.selector);
          }
        }
      } else if ("children" in node) {
        if ("events" in node) {
          for (const event of node.events.values()) events.push(event);
        }
        node.children.forEach(collect);
      }
    };
    collect(template.root);
    for (const event of events) {
      const prediction = predictions.get(event);
      if (!prediction) continue;
      for (const input of prediction.inputs) {
        for (const hole of affected.get(input) ?? []) {
          prediction.holes.add(hole);
        }
      }
    }
  }
  return { views: result.views, templates };
}
