/** Owns the executable tables and the bindings shared by all lowering passes. */

import ts from "typescript";

import { type Body, symbolAt } from "../check/symbols.ts";
import type {
  Block,
  CollectionRead,
  ExecutablePlan,
  FieldType,
  QueryDef,
  RelationId,
  SiteId,
  TypeId,
  WorkCounts,
} from "../plan/schema.ts";
import { parameterPath } from "./bindings.ts";
import type { LoweredDeclarations } from "./declarations/mod.ts";
import { childPath } from "./declarations/types.ts";
import {
  type ExpressionLowerContext,
  refuse,
  type RelationBinding,
} from "./expressions/context.ts";
import type { CompileSites } from "./sites.ts";

const profileHash =
  "daf07afa2a354e67bfcdc648703a7c000d24e0a5acef4da99a783cc0ab9e49ef";

/** Creates the single owner of all executable tables for a pattern entry. */
export function assembly(
  program: ts.Program,
  declarations: LoweredDeclarations,
  pattern: string,
  body: Body,
  sites: CompileSites,
) {
  const functions: ExecutablePlan["functions"][number][] = [];
  const queries = new Map<number, QueryDef>();
  let nextQuery = 0;
  const reads = new Map<string, { site: SiteId; read: CollectionRead }>();
  const work = new Map<string, { site: SiteId; work: WorkCounts }>();
  const types = declarations.types;
  const { authoring, relationByPath, inputByPath, rowFieldNames } =
    declarations.symbols;
  const checker = authoring.checker;
  const fields = new Map<TypeId, ReadonlyMap<string, number>>();
  const relations = new Map<RelationId, RelationBinding>();
  const fieldShape = (field: number, shape: FieldType) => ({
    fieldId: field,
    typeId: shape.ty,
    optional: shape.optional,
  });
  for (const relation of relationByPath.values()) {
    const rowType = declarations.symbols.rowTypes.get(relation)!;
    const layout = rowFieldNames.get(relation)!;
    if (layout.size) fields.set(rowType, layout);
    const row = types[rowType];
    if (row.variant !== "Row") continue;
    const ownFields = new Map<string, ReturnType<typeof fieldShape>>();
    for (const [name, slot] of layout) {
      const type = row.fields.get(slot);
      if (type) ownFields.set(name, fieldShape(slot, type));
    }
    const def = declarations.relations.get(relation);
    if (!def) continue;
    const scope = def.scope.variant === "PerSpace"
      ? "Space"
      : def.scope.variant === "PerSession"
      ? "Session"
      : "User";
    relations.set(relation, {
      relation,
      rowType,
      fields: ownFields,
      scope,
      inputOrder: true,
    });
  }
  const statePath = (node: ts.Expression | ts.Symbol) =>
    parameterPath(checker, node, body.parameters[0])?.reduce(
      childPath,
      pattern,
    );
  const reserveQuery = () => nextQuery++;
  // Keep each accumulator and the loops populating it in the same query body.
  const folds = new Map<ts.Symbol, ts.Statement[]>();
  if (ts.isBlock(body.body)) {
    for (const statement of body.body.statements) {
      if (ts.isVariableStatement(statement)) {
        for (
          const { name, initializer } of statement.declarationList.declarations
        ) {
          if (
            initializer && ts.isNewExpression(initializer) &&
            ts.isIdentifier(initializer.expression) &&
            initializer.expression.text === "Map" &&
            authoring.librarySymbol(symbolAt(checker, initializer.expression))
          ) {
            const symbol = symbolAt(checker, name);
            if (symbol) folds.set(symbol, [statement]);
          }
        }
      } else if (ts.isForOfStatement(statement)) {
        let found = false;
        const collect = (node: ts.Node): void => {
          if (
            ts.isCallExpression(node) &&
            ts.isPropertyAccessExpression(node.expression) &&
            authoring.libraryMember(symbolAt(checker, node.expression.name)) ===
              "Map.set"
          ) {
            const symbol = symbolAt(checker, node.expression.expression);
            const fold = symbol && folds.get(symbol);
            if (fold) {
              fold.push(statement);
              found = true;
            }
          }
          ts.forEachChild(node, collect);
        };
        collect(statement.statement);
        if (!found) {
          refuse(statement, "A pattern loop must populate a local map.");
        }
      }
    }
  }
  const context: ExpressionLowerContext = {
    folds,
    program,
    checker,
    symbols: authoring,
    internType: declarations.internType,
    internTypeDef: declarations.internTypeDef,
    typeDef: (id) => types[id],
    internConstant: declarations.internConstant,
    relationDef: (relation) => declarations.relations.get(relation),
    resolveRelation(node) {
      const path = statePath(node);
      const relation = path === undefined
        ? undefined
        : relationByPath.get(path);
      if (relation !== undefined) {
        const binding = relations.get(relation);
        if (binding) {
          return {
            ...binding,
            rowType: declarations.internTypeDef({
              variant: "Reference",
              kind: { variant: "RowRef", rowType: binding.rowType },
            }),
          };
        }
      }
    },
    relationsForType: (type) =>
      [...relations.values()].filter((rel) => rel.rowType === type),
    resolveField(type, name) {
      const def = types[type];
      if (def.variant === "Reference" && def.kind.variant === "RowRef") {
        type = def.kind.rowType;
      }
      const slot = fields.get(type)?.get(name) ??
        declarations.recordField(type, name);
      const row = types[type];
      if (
        slot === undefined ||
        (row.variant !== "Record" && row.variant !== "Row")
      ) return;
      const shape = row.fields.get(slot);
      if (shape) return fieldShape(slot, shape);
    },
    resolveInput(node) {
      const path = statePath(node);
      const input = path === undefined ? undefined : inputByPath.get(path);
      if (input === undefined) return;
      const binding = declarations.inputs.get(input)!;
      const type = types[binding.ty];
      if (type.variant === "Array") return { input, element: type.element };
      if (type.variant === "Reference" && type.kind.variant === "Collection") {
        return { input, element: type.kind.rowType };
      }
      if (binding.kind.variant === "Query") {
        refuse(
          node,
          "This query-valued input requires M7.6 composition binding.",
        );
      }
      return {
        input,
        element: binding.ty,
        singleton: true,
        requiresIntegrity: binding.requiresIntegrity,
      };
    },
    resolveContext(node) {
      const path = parameterPath(checker, node, body.parameters[1]);
      if (path?.length !== 1) return;
      if (path[0] === "viewer" || path[0] === "utcDay") return path[0];
    },
    resolveSiteId: (node, kind) => sites.resolve(node, kind),
    addFunction: (value) => functions.push(value) - 1,
    addQuery(definition) {
      const id = reserveQuery();
      queries.set(id, definition);
      return id;
    },
    addSearchIndex(relation, index) {
      const definition = declarations.relations.get(relation)!;
      const id = definition.indexes.size;
      declarations.relations.set(relation, {
        ...definition,
        indexes: new Map([...definition.indexes, [id, index]]),
      });
      return id;
    },
    recordCollectionRead(site, read) {
      reads.set(site.toHex(), { site, read });
    },
    recordWork(site, count) {
      work.set(site.toHex(), { site, work: count });
    },
  };
  const plan: ExecutablePlan = {
    header: {
      formatVersion: 1,
      languageVersion: 1,
      executionProfile: Uint8Array.fromHex(profileHash),
      lineage: Uint8Array.fromHex(declarations.lock.lineage),
    },
    types,
    functions,
    queries,
    relations: declarations.relations,
    inputs: declarations.inputs,
    constants: declarations.constants,
    policies: declarations.policies,
    handlers: new Map(),
    rules: new Map(),
    effects: new Map(),
    templates: new Map(),
    views: new Map(),
    subPlans: new Map(),
    labels: new Map(),
    interface: {
      outputs: new Map(),
      queries: new Map(),
      verbs: new Map(),
      provides: new Map(),
      requires: new Map(),
      relationWork: new Map(),
      collectionReads: new Map(),
    },
  };
  return { plan, context, queries, reserveQuery, reads, work };
}

/** Accumulates the static work exposed by a query graph. */
export function queryWork(definition: QueryDef): WorkCounts {
  const relationsScanned = new Set<RelationId>();
  let referenceHops = 0;
  for (const { operator } of definition.nodes) {
    if (operator.variant === "Scan") relationsScanned.add(operator.relation);
    if (operator.variant === "Lookup" || operator.variant === "PointRead") {
      referenceHops++;
    }
  }
  return {
    rowsReturned: true,
    relationsScanned,
    referenceHops,
    changesSinceRead: false,
    otherSpaces: 0,
    firstResultRoundTrips: 0,
  };
}

/** Counts handler work at each call site, including reads in nested control flow. */
export function verbWork(plan: ExecutablePlan, entry: number): WorkCounts {
  const relationsScanned = new Set<RelationId>();
  let referenceHops = 0;
  const visit = (block: Block) => {
    const resolved = new Set<number>();
    let next = block.parameters.length;
    for (const { operation, result } of block.instructions) {
      switch (operation.variant) {
        case "RowScan":
          relationsScanned.add(operation.relation);
          break;
        case "RowResolve":
          resolved.add(next);
          referenceHops++;
          break;
        case "RowGet":
          if (
            !resolved.has(operation.row) &&
            (operation.row >= block.parameters.length ||
              plan.types[block.parameters[operation.row]].variant ===
                "Reference")
          ) referenceHops++;
          break;
        case "FieldGet":
          referenceHops++;
          break;
        case "Loop":
          visit(operation.body);
          break;
        case "Block":
          visit(operation.arm.body);
          break;
        case "If":
          visit(operation.yes.body);
          visit(operation.no.body);
          break;
        case "Switch":
          for (const arm of operation.arms.values()) visit(arm.body);
          if (operation.default) visit(operation.default.body);
          break;
        case "Call":
          visit(plan.functions[operation.function].body);
          break;
        case "ArraySort":
          visit(plan.functions[operation.compare].body);
          break;
      }
      if (result !== undefined) next++;
    }
  };
  const fn = plan.functions[entry];
  visit(fn.body);
  for (const id of fn.effects.reads.queries) {
    const work = queryWork(plan.queries.get(id)!);
    for (const relation of work.relationsScanned) {
      relationsScanned.add(relation);
    }
    referenceHops += work.referenceHops;
  }
  return {
    rowsReturned: false,
    relationsScanned,
    referenceHops,
    changesSinceRead: false,
    otherSpaces: 0,
    firstResultRoundTrips: 0,
  };
}
