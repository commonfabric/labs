/** Owns the executable tables and the bindings shared by all lowering passes. */

import ts from "typescript";

import { sha256 } from "@commonfabric/content-hash";

import { type Body, resolveValue, symbolAt } from "../check/symbols.ts";
import type {
  Block,
  CollectionRead,
  ExecutablePlan,
  FieldType,
  MinimumInterface,
  Operation,
  QueryDef,
  RelationId,
  SiteId,
  SubPlanUse,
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
  installed: ReadonlyMap<
    ts.Expression,
    { hash: Uint8Array; id: number; path: string }
  > = new Map(),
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
  const keptBySymbol = new Map<ts.Symbol, number>();
  for (const [path, kept] of declarations.symbols.keptByPath) {
    if (!path.startsWith(pattern + "/kept:")) continue;
    const symbol = symbolAt(checker, kept.declaration.name);
    if (symbol) keptBySymbol.set(symbol, kept.relation);
  }
  for (const [path, relation] of relationByPath) {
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
    const def = declarations.relations.get(relation) ??
      declarations.symbols.keptByPath.get(path)?.row;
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
  const origins = new Map<Operation, ts.Node>();
  const context: ExpressionLowerContext = {
    origins,
    contracts: declarations.symbols.contracts.table,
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
      const symbol = "kind" in node ? symbolAt(checker, node) : node;
      const kept = symbol && keptBySymbol.get(symbol);
      if (kept !== undefined && declarations.relations.has(kept)) {
        return relations.get(kept);
      }
      const path = statePath(node);
      const relation = path === undefined
        ? undefined
        : relationByPath.get(path);
      if (relation !== undefined) {
        const input = path && inputByPath.get(path);
        if (typeof input === "number") {
          const supplied = declarations.inputs.get(input);
          if (
            supplied && supplied.default === undefined &&
            types[supplied.ty].variant === "Array"
          ) return;
        }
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
    copyLayout(source, target, names) {
      fields.set(
        target,
        new Map(names.flatMap((name) => {
          const id = declarations.recordField(source, name);
          return id === undefined ? [] : [[name, id]];
        })),
      );
    },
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
      if (
        ts.isBinaryExpression(node) && ts.isIdentifier(node.right) &&
        node.right.text === "undefined" &&
        (node.operatorToken.kind === ts.SyntaxKind.EqualsEqualsEqualsToken ||
          node.operatorToken.kind ===
            ts.SyntaxKind.ExclamationEqualsEqualsToken)
      ) {
        const path = statePath(node.left);
        const input = path && declarations.symbols.handlerStateByPath.get(path);
        if (typeof input === "number") {
          const def = declarations.inputs.get(input);
          if (def?.kind.variant === "Value") {
            return {
              input,
              element: def.ty,
              singleton: true,
              negated: node.operatorToken.kind ===
                ts.SyntaxKind.EqualsEqualsEqualsToken,
            };
          }
        }
      }
      if (ts.isCallExpression(node)) {
        const path = statePath(node.expression);
        const input = path === undefined ? undefined : inputByPath.get(path);
        if (input === undefined) return;
        const def = declarations.inputs.get(input)!;
        if (def.kind.variant !== "Query") return;
        const ref = types[def.ty];
        if (ref.variant === "Reference" && ref.kind.variant === "Query") {
          const sig = types[ref.kind.signature];
          if (sig.variant === "Signature") {
            return {
              input,
              element: sig.result,
              parameters: def.kind.parameters,
            };
          }
        }
      }
      const path = statePath(node);
      const input = path === undefined ? undefined : inputByPath.get(path);
      if (input === undefined) return;
      const binding = declarations.inputs.get(input)!;
      const type = types[binding.ty];
      if (binding.wish && type.variant === "Array") {
        return { input, element: binding.ty, singleton: true };
      }
      if (type.variant === "Array") return { input, element: type.element };
      if (type.variant === "Reference" && type.kind.variant === "Collection") {
        return { input, element: type.kind.rowType };
      }
      if (type.variant === "Reference" && type.kind.variant === "Members") {
        return {
          input,
          element: context.internTypeDef({
            variant: "Reference",
            kind: { variant: "Instance", interface: type.kind.interface },
          }),
        };
      }
      if (binding.kind.variant === "Query") return;
      return {
        input,
        element: binding.ty,
        singleton: true,
        requiresIntegrity: binding.requiresIntegrity,
      };
    },
    resolveIntegrity: (node) => declarations.symbols.guards.get(node),
    resolvePattern(node, reference) {
      if (reference === undefined) {
        const child = installed.get(resolveValue(checker, node));
        if (!child) return;
        const subPlan = subPlans.size;
        subPlans.set(subPlan, {
          mode: { variant: "Once" },
          site: sites.resolve(node, "pattern-ref"),
          target: { variant: "Plan", hash: child.hash },
          bindings: new Map(),
        });
        links.set(subPlan, child.path);
        requires.set(
          child.id,
          declarations.symbols.contracts.table.get(child.id)!,
        );
        return {
          subPlan,
          inputs: new Map(),
          type: context.internTypeDef({
            variant: "Reference",
            kind: { variant: "PatternRef", interface: child.id },
          }),
        };
      }

      const ref = types[reference];
      if (
        ref.variant !== "Reference" || ref.kind.variant !== "PatternRef"
      ) return;
      const id = ref.kind.interface;
      const contract = declarations.symbols.contracts.table.get(id)!;
      requires.set(id, contract);
      const inputs = new Map(
        [...contract.inputs].map((
          [fieldId, field],
        ) => [field.name.current, {
          fieldId,
          typeId: field.ty.ty,
          optional: field.ty.optional,
        }]),
      );
      const subPlan = subPlans.size;
      if (ts.isCallExpression(node)) {
        subPlans.set(subPlan, {
          site: sites.resolve(node, "instance"),
          target: { variant: "Reference", interface: id },
          mode: { variant: "Once" },
          bindings: new Map(),
        });
      }
      return {
        inputs,
        subPlan,
        bind(bindings) {
          const remaining = {
            ...contract,
            inputs: new Map(
              [...contract.inputs].filter(([id]) => !bindings.has(id)),
            ),
          };
          const id = declarations.symbols.contracts.internContract(remaining);
          requires.set(id, remaining);
          return context.internTypeDef({
            variant: "Reference",
            kind: { variant: "PatternRef", interface: id },
          });
        },
        type: context.internTypeDef({
          variant: "Reference",
          kind: { variant: "PatternRef", interface: id },
        }),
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
  const subPlans = new Map<number, SubPlanUse>();
  const requires = new Map<number, MinimumInterface>(
    [...declarations.symbols.contracts.table].filter(([id]) =>
      ![...installed.values()].some((child) => child.id === id)
    ),
  );
  const links = new Map<number, string>();
  const plan: ExecutablePlan = {
    header: {
      formatVersion: 1,
      languageVersion: 1,
      executionProfile: Uint8Array.fromHex(profileHash),
      lineage: sha256(
        new TextEncoder().encode(
          JSON.stringify([declarations.lock.lineage, pattern]),
        ),
      ),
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
    subPlans,
    labels: new Map(),
    interface: {
      outputs: new Map(),
      queries: new Map(),
      verbs: new Map(),
      provides: new Map(),
      requires,
      relationWork: new Map(),
      collectionReads: new Map(),
    },
  };
  return {
    plan,
    context,
    queries,
    reserveQuery,
    reads,
    work,
    subPlans,
    requires,
    links,
    origins,
    installed,
  };
}

/** Accumulates the static work exposed by a query graph. */
export function queryWork(
  definition: QueryDef,
  plan: ExecutablePlan,
): WorkCounts {
  const relationsScanned = new Set<RelationId>();
  let referenceHops = 0;
  for (const { operator } of definition.nodes) {
    if (operator.variant === "Scan") relationsScanned.add(operator.relation);
    const fn = "function" in operator
      ? operator.function
      : operator.variant === "Filter"
      ? operator.predicate
      : operator.variant === "Sort"
      ? operator.compare
      : undefined;
    if (fn !== undefined) {
      const count = verbWork(plan, fn);
      referenceHops += count.referenceHops;
      for (const relation of count.relationsScanned) {
        relationsScanned.add(relation);
      }
    }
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
    firstResultRoundTrips: 1,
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
    const work = queryWork(plan.queries.get(id)!, plan);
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
    firstResultRoundTrips: 1,
  };
}
