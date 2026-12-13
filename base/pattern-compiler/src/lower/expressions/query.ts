/** Lowers derived values to typed collection operators or pure recomputation. */

import ts from "typescript";

import {
  type Body,
  bodyOf,
  memberKey,
  resolveValue,
  symbolAt,
  unwrap,
} from "../../check/symbols.ts";
import type {
  AggregateKind,
  CollectionRead,
  ElementIdentity,
  FieldType,
  Function as PlanFunction,
  FunctionId,
  GuardedInput,
  IndexDef,
  IndexedSearchSource,
  Literal,
  Operator,
  OrderKey,
  Parameter,
  ParameterSource,
  QueryArgument,
  QueryDef,
  QueryEdge,
  QueryId,
  QueryNode,
  RelationId,
  SearchSpec,
  TypeId,
  ViewInput,
} from "../../plan/schema.ts";
import { type BodyScope, buildExpression, buildFunction } from "./body.ts";

import {
  type ExpressionInput,
  type ExpressionLowerContext,
  fieldAt,
  type LowerDiagnostic,
  LoweringError,
  refuse,
  relationAt,
  type RelationBinding,
  report,
} from "./context.ts";
import {
  availabilityGuards,
  identityTarget,
  initializer,
  isMember,
  type Member,
  method,
  nameOf,
  parameterField,
  projectionResult,
  singleResult,
} from "./syntax.ts";

type BodyValue = ReturnType<BodyScope["expression"]>;

/** A query and, for `Kept<T>`, the relation that materializes its output. */
export interface LoweredQuery {
  readonly query: QueryId;
  readonly definition: QueryDef;
  readonly arguments: ReadonlyMap<number, ts.Expression>;
  readonly kept?: RelationId;
  readonly cardinality: "Many" | "One" | "Optional";
}

/** A typed operator result with its identity and conservative work bound. */
interface Collection {
  readonly edge: QueryEdge;
  readonly identity: ElementIdentity;
  readonly bound?: number;
  readonly incremental: boolean;
  readonly order: readonly OrderKey[];
}

/** One dependency that an Apply evaluator receives as an array. */
interface Dependency {
  readonly node: ts.Expression;
  readonly source: Collection;
  readonly observation?: "some" | "first";
}

/** A row-only projection or filter whose search can use the source index. */
interface SearchSource {
  readonly relation: RelationBinding;
  readonly projections: readonly Body[];
  readonly node: ts.Expression;
  readonly terms: readonly SearchTerm[];
}

/** One row-only test or partition equality on a search branch. */
interface SearchTerm {
  readonly body: Body;
  readonly depth: number;
  readonly expression?: ts.Expression;
  readonly value?: ts.Expression;
}

const ascending = { variant: "Ascending" } as const;
const rowIdentity: OrderKey = {
  column: { variant: "RowIdentity" },
  direction: ascending,
};
const inputOrder: OrderKey = {
  column: { variant: "InputOrder" },
  direction: ascending,
};

/** Resolves the declaration's explicit Kept marker, including alias chains. */
function keptAnnotation(
  context: ExpressionLowerContext,
  type: ts.TypeNode | undefined,
  seen = new Set<ts.Symbol>(),
): boolean {
  if (!type) return false;
  if (ts.isParenthesizedTypeNode(type)) {
    return keptAnnotation(context, type.type, seen);
  }
  if (!ts.isTypeReferenceNode(type)) return false;
  const symbol = symbolAt(context.checker, type.typeName);
  if (!symbol || seen.has(symbol)) return false;
  if (context.symbols.isNamed(symbol, "Kept")) return true;
  seen.add(symbol);
  return symbol.declarations?.some((declaration) =>
    ts.isTypeAliasDeclaration(declaration) &&
    keptAnnotation(context, declaration.type, seen)
  ) ?? false;
}

/** Builds an operator graph for a single derived declaration or expression. */
export function buildQuery(
  context: ExpressionLowerContext,
  source: ts.Expression | ts.VariableDeclaration,
  diagnostics: LowerDiagnostic[],
): LoweredQuery {
  const declaration = ts.isVariableDeclaration(source) ? source : undefined;
  const value = declaration ? declaration.initializer : source as ts.Expression;
  if (!value) refuse(source, "A derived declaration needs an initializer.");
  const kept = keptAnnotation(context, declaration?.type);
  if (
    kept &&
    (!(declaration!.parent.flags & ts.NodeFlags.Const) ||
      !context.addKeptRelation)
  ) {
    throw new LoweringError(
      report(
        source,
        "Kept requires a constant declaration and a derived relation allocation.",
        "error",
        "LANG-83",
        "Kept",
      ),
    );
  }
  return new QueryBuilder(context, diagnostics).build(value, kept);
}

/** A single-row projection over the dependencies of several authored expressions. */
export interface QueryProjection {
  readonly item?: {
    source: ts.Expression;
    parameter: ts.ParameterDeclaration;
    filter?: boolean;
    first?: boolean;
  };
  readonly sources: readonly ts.Expression[];
  readonly type: TypeId;
  readonly emit: (
    scope: BodyScope,
  ) => ReturnType<BodyScope["expression"]>;
}

/** Builds a shared dependency graph for the columns of a view or scalar output. */
export function buildProjection(
  context: ExpressionLowerContext,
  node: ts.Expression,
  projection: QueryProjection,
  diagnostics: LowerDiagnostic[],
): QueryDef {
  return new QueryBuilder(context, diagnostics).project(node, projection);
}

/** Retains the list graph while the template discovers its projected columns. */
export function prepareList(
  context: ExpressionLowerContext,
  node: ts.Expression,
  diagnostics: LowerDiagnostic[],
) {
  return new QueryBuilder(context, diagnostics).list(node);
}

/** Collects dependencies and work accounting in operator dependency order. */
class QueryBuilder {
  readonly #context: ExpressionLowerContext;
  readonly #diagnostics: LowerDiagnostic[];
  readonly #nodes: QueryNode[] = [];
  readonly #inputs = new Map<string, ViewInput>();
  readonly #parameters: Parameter[] = [];
  readonly #arguments = new Map<number, ts.Expression>();
  readonly #parameterKeys = new Map<ts.Symbol | ts.Expression, number>();
  readonly #guards: GuardedInput[] = [];
  readonly #relations = new Set<RelationId>();
  readonly #scans = new Map<RelationId, Collection>();
  readonly #active = new Set<ts.Expression>();
  #scoped = false;
  #list = false;

  /** Constructs an instance with no operators or query parameters. */
  constructor(
    context: ExpressionLowerContext,
    diagnostics: LowerDiagnostic[],
  ) {
    this.#context = context;
    this.#diagnostics = diagnostics;
  }

  /** Chooses the evaluation strategy after the source graph is known. */
  build(node: ts.Expression, kept: boolean): LoweredQuery {
    const base = unwrap(node);
    if (
      this.#context.addPerRowRef && ts.isCallExpression(base) &&
      isMember(base.expression) &&
      method(this.#context, base.expression) === "Array.map"
    ) {
      const callback = base.arguments[0] &&
        bodyOf(this.#context.checker, base.arguments[0]);
      const element = callback && singleResult(callback.body);
      if (
        callback && element &&
        (ts.isJsxElement(element) || ts.isJsxSelfClosingElement(element))
      ) {
        const result = this.#perRowRef(
          element,
          callback,
          this.#lower(base.expression.expression),
        );
        const definition = this.#definition(result);
        return {
          query: this.#context.addQuery(definition),
          definition,
          arguments: this.#arguments,
          cardinality: "Many",
          kept: undefined,
        };
      }
    }
    const occurrence = this.#collectionType(base);
    const find = ts.isCallExpression(base) && isMember(base.expression) &&
      method(this.#context, base.expression) === "Array.find";
    const at = ts.isCallExpression(base) && isMember(base.expression) &&
      method(this.#context, base.expression) === "Array.at";
    let cardinality: LoweredQuery["cardinality"] = occurrence === undefined
      ? "One"
      : "Many";
    let result: Collection | undefined;
    if (!kept && ts.isCallExpression(base)) result = this.#aggregateCall(base);
    if (!kept && !result && (find || at)) {
      result = this.#one(base, base.expression);
      if (result) cardinality = "Optional";
    }
    if (
      !kept && !result && isMember(base) &&
      method(this.#context, base) === "Array.length" &&
      this.#collectionType(base.expression) !== undefined
    ) {
      result = this.#count(base);
    }
    if (!result) {
      result = occurrence === undefined
        ? this.#apply(base, undefined)
        : this.#lower(base);
    }
    if (kept) {
      const layout = this.#context.keptLayout;
      if (
        layout && result.incremental && result.edge.rowType !== layout.rowType
      ) {
        const from = result;
        const fn = this.#dependency(
          buildExpression(
            this.#context,
            node,
            [from.edge.rowType],
            layout.rowType,
            (scope, [item]) =>
              scope.emit({
                variant: "RecordNew",
                fields: [...layout.fields].map(([name, field]) => ({
                  field,
                  value: scope.slot(scope.member(item, name, node)),
                })),
              }, layout.rowType),
          ),
        );
        result = this.#add(layout.rowType, {
          variant: "Map",
          from: from.edge,
          function: fn,
          subKey: undefined,
        }, from);
      }
      const reason = occurrence === undefined
        ? "Kept requires a collection."
        : relationAt(this.#context, base) ||
            this.#context.resolveInput?.(base) || this.#storedAlias(base)
        ? "The collection is already stored or supplied as an input."
        : this.#scoped
        ? "This collection depends on a viewer, time, user, or session."
        : !result.incremental || result.identity.variant === "Untraced"
        ? "The query has no incrementally maintained form with stable row identity."
        : this.#context.typeDef(result.edge.rowType).variant !== "Row"
        ? "The kept relation needs a declaration-assigned row layout."
        : undefined;
      if (reason) {
        throw new LoweringError(
          report(node, reason, "error", "LANG-83", "Kept"),
        );
      }
    }
    const definition = this.#definition(result);
    const query = this.#context.addQuery(definition);
    return {
      query,
      definition,
      arguments: this.#arguments,
      cardinality,
      kept: kept
        ? this.#context.addKeptRelation!(
          query,
          definition,
          this.#site(node, "kept"),
        )
        : undefined,
    };
  }

  /** Uses one query builder for both the list key and its item projection. */
  list(node: ts.Expression) {
    if (this.#collectionType(node) === undefined) return;
    this.#list = true;
    const from = { ...this.#lower(node) };
    if (this.#arguments.size) return;
    if (from.identity.variant === "Untraced") {
      // Recomputed slices still carry the source row references. A map
      // producing display records cannot supply persistent application state.
      const row = this.#context.typeDef(from.edge.rowType);
      const source = this.#nodes.findIndex(({ operator }) =>
        operator.variant === "Scan" || operator.variant === "Input"
      );
      const expression = initializer(this.#context, node) ?? node;
      if (
        row.variant === "Reference" && row.kind.variant === "RowRef" &&
        source >= 0
      ) {
        from.identity = { variant: "Input", from: source };
      } else if (
        ts.isCallExpression(expression) && isMember(expression.expression) &&
        method(this.#context, expression.expression) === "Array.map"
      ) {
        from.identity = { variant: "Input", from: from.edge.node };
      } else return;
    }
    return {
      key: from.identity,
      project: (projection: QueryProjection) =>
        this.#definition(
          this.#apply(node, undefined, undefined, projection, from),
        ),
    };
  }

  /** Projects one row from all of the columns' source dependencies. */
  project(node: ts.Expression, projection: QueryProjection): QueryDef {
    return this.#definition(
      this.#apply(node, undefined, undefined, projection),
    );
  }

  #definition(result: Collection): QueryDef {
    return {
      parameters: [...this.#parameters],
      nodes: [...this.#nodes],
      output: result.edge,
      viewerDependent: [...this.#inputs.values()].some((input) =>
        input.variant === "Viewer"
      ),
      inputs: new Set(this.#inputs.values()),
      identity: result.identity,
      rowSetMode: { variant: "Strict" },
      evaluation: { variant: result.incremental ? "Incremental" : "Recompute" },
      guards: [...this.#guards],
    };
  }

  #storedAlias(node: ts.Expression, seen = new Set<ts.Expression>()): boolean {
    if (seen.has(node)) return false;
    seen.add(node);
    const target = initializer(this.#context, node);
    return target !== undefined &&
      (relationAt(this.#context, target) !== undefined ||
        this.#context.resolveInput?.(target) !== undefined ||
        this.#storedAlias(target, seen));
  }

  #type(node: ts.Expression): TypeId {
    return this.#context.internType(
      this.#context.checker.getTypeAtLocation(node),
    );
  }

  #array(element: TypeId): TypeId {
    return this.#context.internTypeDef({ variant: "Array", element });
  }

  #collectionType(node: ts.Expression): TypeId | undefined {
    const relation = relationAt(this.#context, node);
    if (relation) return relation.rowType;
    const input = this.#context.resolveInput?.(node);
    if (input) return input.singleton ? undefined : input.element;
    const type = this.#context.checker.getTypeAtLocation(node);
    if (
      !this.#context.checker.isArrayType(type) &&
      !this.#context.checker.isTupleType(type) &&
      !this.#context.symbols.isType(type, "Collection")
    ) return;
    const def = this.#context.typeDef(this.#context.internType(type));
    if (def.variant === "Array") return def.element;
    if (
      def.variant === "Reference" &&
      (def.kind.variant === "Collection" || def.kind.variant === "Output")
    ) {
      return def.kind.rowType;
    }
  }

  #site(node: ts.Node, kind: string) {
    return this.#context.resolveSiteId(node, kind);
  }

  #record(
    node: ts.Node,
    kind: string,
    read: "None" | "Point" | "Set" | CollectionRead,
    returned: boolean,
    relations: ReadonlySet<RelationId> = this.#relations,
  ): void {
    const site = this.#site(node, kind);
    this.#context.recordCollectionRead(
      site,
      typeof read === "string" ? { variant: read } : read,
    );
    this.#context.recordWork(site, {
      rowsReturned: returned,
      changesSinceRead: false,
      relationsScanned: new Set(relations),
      referenceHops: 0,
      otherSpaces: 0,
      firstResultRoundTrips: 1,
    });
  }

  #input(input: ViewInput): void {
    this.#inputs.set(
      JSON.stringify(
        input,
        (_key, value) => typeof value === "bigint" ? value.toString() : value,
      ),
      input,
    );
    if (
      input.variant === "Viewer" || input.variant === "CurrentDate" ||
      input.variant === "TimeBucket"
    ) this.#scoped = true;
  }

  #dependency(body: PlanFunction): FunctionId {
    const id = this.#context.addFunction(body);
    for (const relation of body.effects.reads.relations) {
      this.#input({ variant: "Relation", relation });
    }
    for (const field of body.effects.reads.fields) {
      this.#input({ variant: "Relation", relation: field.relation });
    }
    for (const input of body.effects.reads.inputs) {
      this.#input({ variant: "Binding", input });
    }
    return id;
  }

  #add(
    rowType: TypeId,
    operator: Operator,
    options: Partial<Omit<Collection, "edge">> = {},
  ): Collection {
    const edge = { node: this.#nodes.length, rowType };
    this.#nodes.push({ rowType, operator });
    return {
      identity: { variant: "Untraced" },
      incremental: false,
      order: [inputOrder, rowIdentity],
      ...options,
      edge,
    };
  }

  #scan(
    relation: RelationBinding,
    node: ts.Expression,
    bare = true,
  ): Collection {
    if (bare) {
      this.#record(node, "scan", "Set", true, new Set([relation.relation]));
    }
    const prior = this.#scans.get(relation.relation);
    if (prior) return prior;
    this.#input({ variant: "Relation", relation: relation.relation });
    this.#relations.add(relation.relation);
    this.#scoped ||= relation.scope === "Session" || relation.scope === "User";
    const result = this.#add(relation.rowType, {
      variant: "Scan",
      relation: relation.relation,
    }, {
      bound: relation.bound,
      identity: { variant: "Input", from: this.#nodes.length },
      incremental: true,
      order: relation.inputOrder ? [inputOrder, rowIdentity] : [rowIdentity],
    });
    this.#scans.set(relation.relation, result);
    return result;
  }

  #boundInput(node: ts.Expression): Dependency | undefined {
    const input = this.#context.resolveInput?.(node);
    if (!input || input.singleton) return;
    this.#input({ variant: "Binding", input: input.input });
    const args = new Map<number, QueryArgument>();
    if (input.parameters && ts.isCallExpression(node)) {
      for (const param of input.parameters) {
        const value = node.arguments[param.id];
        if (value) args.set(param.id, this.#argument(value, param.ty));
        else refuse(node, "A bound query argument is missing.");
      }
    }
    const source = this.#add(input.element, {
      variant: "Input",
      input: input.input,
      arguments: args,
    }, {
      bound: input.bound,
      incremental: !input.parameters,
      identity: { variant: "Input", from: this.#nodes.length },
    });
    return { node, source };
  }

  #lower(raw: ts.Expression): Collection {
    const node = unwrap(raw);
    if (this.#active.has(node)) {
      refuse(node, "A collection cannot depend on itself.");
    }
    const relation = relationAt(this.#context, node);
    if (relation) return this.#scan(relation, node);
    const input = this.#boundInput(node);
    if (input) return input.source;
    this.#active.add(node);
    try {
      const alias = initializer(this.#context, node);
      if (alias) return this.#lower(alias);
      if (ts.isConditionalExpression(node)) {
        const empty = unwrap(node.whenFalse);
        const slice = unwrap(node.whenTrue);
        if (
          ts.isArrayLiteralExpression(empty) && !empty.elements.length &&
          ts.isCallExpression(slice) && isMember(slice.expression) &&
          method(this.#context, slice.expression) === "Array.slice"
        ) {
          const sorted = this.#sortable(slice.expression.expression);
          if (
            sorted && ts.isIdentifier(sorted.source) &&
            sorted.compare.parameters.length === 2 &&
            this.#rowOnly(sorted.compare) &&
            slice.arguments.length <= 2 && slice.arguments.every((arg) =>
              this.#simpleBound(arg)
            )
          ) {
            const element = this.#collectionType(sorted.source);
            if (element !== undefined) {
              // Gate the input so the comparator only runs on the selected arm.
              const from = this.#apply(
                node,
                element,
                undefined,
                undefined,
                undefined,
                { slice, source: sorted.source },
              );
              const ordered = this.#sort(
                slice.expression.expression,
                from,
                sorted.compare,
              );
              return this.#window(slice, slice.expression.expression, ordered)!;
            }
          }
        }
      }
      const distinct = this.#distinct(node);
      if (distinct) return distinct;
      if (ts.isArrayLiteralExpression(node) && node.elements.length) {
        const spreads = node.elements.filter(ts.isSpreadElement);
        if (
          spreads.length === node.elements.length &&
          spreads.every((element) =>
            this.#collectionType(element.expression) !== undefined
          )
        ) {
          return this.#union(
            node,
            spreads.map((element) => this.#lower(element.expression)),
          );
        }
      }
      if (ts.isCallExpression(node)) {
        const called = this.#context.symbols.callName(node);
        if (called === "searchText" || called === "nearest") {
          return this.#search(node, called);
        }
        if (isMember(node.expression)) {
          const result = this.#collectionCall(node, node.expression);
          if (result) return result;
        }
      }
      const element = this.#collectionType(node);
      if (element === undefined) {
        refuse(
          node,
          "Expected a collection with a representable element type.",
        );
      }
      const methodName = ts.isCallExpression(node) && isMember(node.expression)
        ? method(this.#context, node.expression)
        : undefined;
      return this.#apply(
        node,
        element,
        methodName === "Array.toSorted" || methodName === "Array.slice"
          ? "The ordering or bounds need the recomputing evaluator."
          : undefined,
      );
    } finally {
      this.#active.delete(node);
    }
  }

  #collectionCall(
    node: ts.CallExpression,
    member: Member,
  ): Collection | undefined {
    const name = method(this.#context, member);
    const receiver = member.expression;
    const element = this.#collectionType(receiver);
    if (element === undefined) return;
    if (
      name === "Array.concat" &&
      node.arguments.every((argument) =>
        this.#collectionType(argument) === element
      )
    ) {
      return this.#union(
        node,
        [receiver, ...node.arguments].map((argument) => this.#lower(argument)),
      );
    }
    if (name === "Array.toSorted" && node.arguments.length === 1) {
      const compare = bodyOf(this.#context.checker, node.arguments[0]);
      if (
        compare && compare.parameters.length === 2 && this.#rowOnly(compare)
      ) {
        return this.#sort(node, this.#lower(receiver), compare);
      }
    }
    if (name === "Array.slice") return this.#window(node, receiver);
    if (
      name !== "Array.filter" && name !== "Array.map" &&
      name !== "Array.flatMap"
    ) return;
    const callback = node.arguments.length === 1 &&
      bodyOf(this.#context.checker, node.arguments[0]);
    if (!callback || callback.parameters.length !== 1) return;
    if (name === "Array.map") {
      const grouped = this.#groupedMap(node, receiver, callback);
      if (grouped) return grouped;
    }
    if (name === "Array.flatMap") {
      const join = this.#join(node, receiver, callback);
      if (join) return join;
    }
    if (!this.#rowOnly(callback)) {
      // Recomputing the whole array would lose input identity before a sort
      // or slice. Project each row with its captured dependencies instead.
      if (this.#list && name === "Array.map") {
        const result = projectionResult(callback.body, this.#context.symbols);
        const type = this.#collectionType(node);
        if (result && type !== undefined) {
          return this.#apply(result, undefined, undefined, {
            item: { source: receiver, parameter: callback.parameters[0] },
            type,
            sources: [result],
            emit: (scope) => scope.expression(result, type),
          });
        }
      }
      const predicate = singleResult(callback.body);
      if (name === "Array.filter" && predicate && this.#context.relationDef) {
        return this.#apply(predicate, undefined, undefined, {
          item: {
            source: receiver,
            parameter: callback.parameters[0],
            filter: true,
          },
          type: this.#bool(),
          sources: [predicate],
          emit: (scope) => scope.condition(predicate),
        });
      }
      return;
    }
    if (name === "Array.flatMap") {
      const element = this.#collectionType(node);
      if (
        element !== undefined &&
        this.#subKeyKind(callback, element) === undefined
      ) {
        if (this.#context.keptLayout) {
          return this.#indexedFlatMap(node, receiver, callback, element);
        }
        return this.#apply(
          node,
          element,
          "flatMap needs an orderable, unique per-row sub-key for incremental identity.",
        );
      }
    }
    const from = this.#lower(receiver);
    if (name === "Array.map") {
      const result = singleResult(callback.body);
      if (
        result &&
        (ts.isJsxElement(result) || ts.isJsxSelfClosingElement(result))
      ) {
        return this.#perRowRef(result, callback, from);
      }
    }
    const map = name !== "Array.filter";
    const elementType = map ? this.#collectionType(node) : from.edge.rowType;
    if (elementType === undefined) {
      refuse(node, "The projection has no representable element type.");
    }
    const result = map
      ? name === "Array.flatMap" ? this.#array(elementType) : elementType
      : this.#bool();
    const fn = this.#dependency(
      buildFunction(this.#context, callback, {
        parameters: [from.edge.rowType],
        result,
      }),
    );
    if (name === "Array.flatMap") {
      const key = this.#subKey(callback, elementType);
      const site = this.#site(node, "flatMap");
      this.#record(node, "flatMap", "Set", true);
      return this.#add(elementType, {
        variant: "Map",
        from: from.edge,
        function: fn,
        subKey: { key, site },
      }, {
        incremental: from.incremental && from.identity.variant !== "Untraced",
        identity: from.identity.variant === "Untraced"
          ? from.identity
          : { variant: "SubKey", from: from.edge.node, key, site },
      });
    }
    this.#record(node, map ? "map" : "filter", "Set", true);
    return this.#add(
      elementType,
      map
        ? { variant: "Map", from: from.edge, function: fn, subKey: undefined }
        : { variant: "Filter", from: from.edge, predicate: fn },
      map ? { ...from, order: [inputOrder, rowIdentity] } : from,
    );
  }

  #perRowRef(
    node: ts.JsxElement | ts.JsxSelfClosingElement,
    callback: Body,
    from: Collection,
  ): Collection {
    const tag = ts.isJsxElement(node)
      ? node.openingElement.tagName
      : node.tagName;
    const name = ts.isPropertyAccessExpression(tag) &&
      parameterField(this.#context, tag, callback.parameters[0].name);
    const field = name
      ? fieldAt(this.#context, from.edge.rowType, name)
      : undefined;
    if (!field || field.optional) {
      refuse(
        node,
        "A per-row pattern element needs a required reference field.",
        "PerRowRef",
      );
    }
    const type = this.#context.typeDef(field.typeId);
    if (
      type.variant !== "Reference" || type.kind.variant !== "PatternRef" ||
      from.identity.variant === "Untraced" || !this.#context.addPerRowRef
    ) {
      refuse(
        node,
        "A per-row pattern needs a linked reference contract and a stable owner identity.",
        "PerRowRef",
      );
    }
    const owner = this.#context.addQuery(this.#definition(from));
    const site = this.#site(node, "per-row-ref");
    const instance = this.#context.addPerRowRef(node, owner, site, field);
    const output = this.#context.typeDef(instance.rowType);
    if (
      output.variant !== "Reference" ||
      (output.kind.variant !== "Instance" &&
        output.kind.variant !== "PerRowRef") ||
      output.kind.interface !== type.kind.interface
    ) {
      refuse(
        node,
        "The instance result disagrees with the pattern contract.",
        "PerRowRef",
      );
    }
    return this.#add(instance.rowType, {
      variant: "PerRowRef",
      from: from.edge,
      pattern: field.fieldId,
      subPlan: instance.subPlan,
    }, { bound: from.bound, order: from.order, incremental: from.incremental });
  }

  /** Gives each occurrence in a row-local array its own key, including duplicates. */
  #indexedFlatMap(
    node: ts.CallExpression,
    receiver: ts.Expression,
    callback: Body,
    element: TypeId,
  ) {
    const from = this.#lower(receiver);
    const index = this.#int();
    const tagged = this.#context.internTypeDef({
      variant: "Row",
      fields: new Map(
        [index, element].map((
          ty,
          id,
        ) => [id, { ty, optional: false, requiresIntegrity: undefined }]),
      ),
    });
    const array = this.#array(tagged);
    const fn = this.#dependency(
      buildExpression(
        this.#context,
        node,
        [from.edge.rowType],
        array,
        (scope, [row]) => {
          const values = scope.callBody(callback, [row], this.#array(element));
          return scope.mapValues(values, array, (item, position) =>
            scope.emit({
              variant: "RecordNew",
              fields: [
                { field: 0, value: scope.slot(position) },
                { field: 1, value: scope.slot(item) },
              ],
            }, tagged));
        },
      ),
    );
    const get = (field: number, ty: number) =>
      this.#dependency(
        buildExpression(this.#context, node, [tagged], ty, (scope, [row]) =>
          scope.emit({ variant: "RowGet", row: scope.slot(row), field }, ty)),
      );
    const key = get(0, index);
    const site = this.#site(node, "flatMap");
    this.#record(node, "flatMap", "Set", true);
    const mapped = this.#add(tagged, {
      variant: "Map",
      from: from.edge,
      function: fn,
      subKey: { key, site },
    }, {
      incremental: from.incremental,
      identity: from.identity.variant === "Untraced"
        ? from.identity
        : { variant: "SubKey", from: from.edge.node, key, site },
    });
    return this.#add(element, {
      variant: "Map",
      from: mapped.edge,
      function: get(1, element),
      subKey: undefined,
    }, mapped);
  }

  #subKeyKind(
    callback: Body,
    element: TypeId,
  ): "Singleton" | "Value" | undefined {
    const result = singleResult(callback.body);
    if (
      !result || !ts.isArrayLiteralExpression(result) ||
      result.elements.some(ts.isSpreadElement)
    ) return;
    if (result.elements.length <= 1) return "Singleton";
    const strings = result.elements.filter(ts.isStringLiteralLike);
    if (
      this.#context.typeDef(element).variant === "String" &&
      strings.length === result.elements.length &&
      new Set(strings.map((item) => item.text)).size === strings.length
    ) return "Value";
  }

  #subKey(callback: Body, element: TypeId): FunctionId {
    const singleton = this.#subKeyKind(callback, element) === "Singleton";
    return this.#dependency(buildExpression(
      this.#context,
      callback,
      [element],
      singleton ? this.#int() : element,
      (scope, [item]) =>
        singleton ? scope.literal({ variant: "Int", value: 0n }) : item,
    ));
  }

  /** Groups a correlated filter once and supplies its matches to each outer row. */
  #groupedMap(
    call: ts.CallExpression,
    receiver: ts.Expression,
    outer: Body,
  ): Collection | undefined {
    if (!ts.isBlock(outer.body) || outer.body.statements.length !== 2) return;
    const [binding, returned] = outer.body.statements;
    if (
      !ts.isVariableStatement(binding) ||
      !(binding.declarationList.flags & ts.NodeFlags.Const) ||
      binding.declarationList.declarations.length !== 1 ||
      !ts.isReturnStatement(returned) || !returned.expression ||
      !this.#rowOnly(outer, returned.expression)
    ) return;
    const { name, initializer: filter } =
      binding.declarationList.declarations[0];
    const option = outer.parameters[0].name;
    if (
      !ts.isIdentifier(name) || !ts.isIdentifier(option) ||
      !filter || !ts.isCallExpression(filter) || !isMember(filter.expression) ||
      method(this.#context, filter.expression) !== "Array.filter" ||
      filter.arguments.length !== 1
    ) return;
    const source = unwrap(filter.expression.expression);
    if (!ts.isIdentifier(source) || this.#rowLocal(source, outer)) return;
    const inner = bodyOf(this.#context.checker, filter.arguments[0]);
    const predicate = inner && singleResult(inner.body);
    if (
      !inner || inner.parameters.length !== 1 ||
      !predicate || !ts.isBinaryExpression(predicate) ||
      predicate.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken
    ) return;
    const keyField = (outerKey: ts.Expression, innerKey: ts.Expression) =>
      ts.isIdentifier(unwrap(outerKey)) &&
        symbolAt(this.#context.checker, unwrap(outerKey)) ===
          symbolAt(this.#context.checker, option)
        ? parameterField(this.#context, innerKey, inner.parameters[0].name)
        : undefined;
    const key = keyField(predicate.left, predicate.right) ??
      keyField(predicate.right, predicate.left);
    const leftType = this.#collectionType(receiver);
    const rightType = this.#collectionType(source);
    const resultType = this.#collectionType(call);
    if (
      key === undefined || leftType === undefined || rightType === undefined ||
      resultType === undefined
    ) return;
    const field = fieldAt(this.#context, rightType, key);
    const keyType = this.#context.typeDef(leftType);
    // Row references and these scalar keys have identical strict and group equality.
    if (
      !field || field.optional || field.typeId !== leftType ||
      !["Bool", "Int", "String", "Enum", "Date", "Time"].includes(
          keyType.variant,
        ) &&
        !(keyType.variant === "Reference" && keyType.kind.variant === "RowRef")
    ) return;
    const left = this.#lower(receiver);
    const right = this.#lower(source);
    const marks = this.#array(rightType);
    const column = (ty: TypeId, optional = false) => ({
      ty,
      optional,
      requiresIntegrity: undefined,
    });
    const leftFields = new Map([[0, column(leftType)]]);
    const rightFields = new Map([[1, column(leftType)], [2, column(marks)]]);
    const leftRow = this.#context.internTypeDef({
      variant: "Row",
      fields: leftFields,
    });
    const groupRow = this.#context.internTypeDef({
      variant: "Row",
      fields: rightFields,
    });
    const joinedRow = this.#context.internTypeDef({
      variant: "Row",
      fields: new Map([...leftFields, [1, column(leftType, true)], [
        2,
        column(marks, true),
      ], [3, column(this.#bool())]]),
    });
    const leftFn = this.#dependency(buildExpression(
      this.#context,
      call,
      [leftType],
      leftRow,
      (scope, [value]) =>
        scope.emit({
          variant: "RecordNew",
          fields: [{ field: 0, value: scope.slot(value) }],
        }, leftRow),
    ));
    const projected = this.#add(leftRow, {
      variant: "Map",
      from: left.edge,
      function: leftFn,
      subKey: undefined,
    }, left);
    const groupKey = this.#dependency(buildExpression(
      this.#context,
      filter,
      [rightType],
      leftType,
      (scope, [row]) => scope.member(row, key, filter),
    ));
    const grouped = this.#add(groupRow, {
      variant: "Group",
      from: right.edge,
      key: groupKey,
      site: this.#site(filter, "group"),
      aggregates: new Map([[2, {
        kind: { variant: "Collect" },
        value: undefined,
        predicate: undefined,
        empty: undefined,
      }]]),
    });
    const site = this.#site(call, "join");
    const joined = this.#add(joinedRow, {
      variant: "Join",
      left: projected.edge,
      right: grouped.edge,
      on: [{ left: 0, right: 1 }],
      kind: { variant: "Left", matched: 3 },
      site,
    }, {
      identity: left.identity.variant === "Untraced" ||
          right.identity.variant === "Untraced"
        ? { variant: "Untraced" }
        : {
          variant: "Join",
          left: projected.edge.node,
          right: grouped.edge.node,
          site,
        },
    });
    const optionalMarks = this.#context.internTypeDef({
      variant: "Optional",
      value: marks,
    });
    const result = returned.expression;
    const project = this.#dependency(buildExpression(
      this.#context,
      result,
      [joinedRow],
      resultType,
      (scope, [row]) => {
        const read = (field: number, type: TypeId) =>
          scope.emit({ variant: "RowGet", row: scope.slot(row), field }, type);
        scope.bindParameter(option, read(0, leftType));
        const present = read(2, optionalMarks);
        const matches = scope.when(
          scope.emit(
            { variant: "OptionalIsSome", value: scope.slot(present) },
            this.#bool(),
          ),
          marks,
          () =>
            scope.emit(
              { variant: "OptionalGet", value: scope.slot(present) },
              marks,
            ),
          () => scope.emit({ variant: "ArrayNew", elements: [] }, marks),
        );
        scope.bind(name, matches);
        return scope.expression(result, resultType);
      },
    ));
    this.#record(
      call,
      "join",
      "Set",
      true,
      this.#receiverRelations(joined.edge).scans,
    );
    return this.#add(resultType, {
      variant: "Map",
      from: joined.edge,
      function: project,
      subKey: undefined,
    }, joined);
  }

  #join(
    call: ts.CallExpression,
    receiver: ts.Expression,
    outer: Body,
  ): Collection | undefined {
    const result = singleResult(outer.body);
    if (
      !result || !ts.isCallExpression(result) || !isMember(result.expression) ||
      method(this.#context, result.expression) !== "Array.filter" ||
      result.arguments.length !== 1
    ) return;
    const inner = bodyOf(this.#context.checker, result.arguments[0]);
    const innerSource = result.expression.expression;
    if (
      !inner || inner.parameters.length !== 1 ||
      this.#rowLocal(innerSource, outer)
    ) return;
    const predicate = singleResult(inner.body);
    if (
      !predicate || !ts.isBinaryExpression(predicate) ||
      predicate.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken
    ) return;
    const pair = (left: ts.Expression, right: ts.Expression) => {
      const outerKey = parameterField(
        this.#context,
        left,
        outer.parameters[0].name,
      );
      const innerKey = parameterField(
        this.#context,
        right,
        inner.parameters[0].name,
      );
      return outerKey !== undefined && innerKey !== undefined
        ? { outerKey, innerKey }
        : undefined;
    };
    const keys = pair(predicate.left, predicate.right) ??
      pair(predicate.right, predicate.left);
    const leftType = this.#collectionType(receiver);
    const rightType = this.#collectionType(innerSource);
    if (!keys || leftType === undefined || rightType === undefined) return;
    const a = fieldAt(this.#context, leftType, keys.outerKey);
    const b = fieldAt(this.#context, rightType, keys.innerKey);
    if (!a || !b || a.optional || b.optional || a.typeId !== b.typeId) return;
    const type = this.#context.typeDef(a.typeId);
    if (
      !this.#equalityKey(a.typeId) &&
      !(type.variant === "Reference" && type.kind.variant === "RowRef")
    ) return;
    if (this.#context.keptLayout) {
      // The verifier follows an ordered index through a scan or filter.
      // Project the joined right row only after matching the stored columns.
      const scan = (expr: ts.Expression, field: number) => {
        const binding = relationAt(this.#context, expr);
        const def = binding && this.#context.relationDef?.(binding.relation);
        if (!binding || !def) {
          refuse(expr, "A kept join needs two stored relations.");
        }
        const row = this.#context.typeDef(def.rowType);
        if (row.variant !== "Row") {
          refuse(expr, "A kept join needs stored row layouts.");
        }
        this.#context.addSearchIndex(binding.relation, {
          variant: "Ordered",
          keys: [
            { column: { variant: "Field", field }, direction: ascending },
            rowIdentity,
          ],
        });
        return {
          row,
          source: this.#scan({ ...binding, rowType: def.rowType }, expr),
          type: def.rowType,
        };
      };
      const l = scan(receiver, a.fieldId);
      const r = scan(innerSource, b.fieldId);
      const fields = new Map([...l.row.fields, ...r.row.fields]);
      if (fields.size !== l.row.fields.size + r.row.fields.size) {
        refuse(call, "The kept join needs distinct left and right column IDs.");
      }
      const row = this.#context.internTypeDef({ variant: "Row", fields });
      const site = this.#site(call, "join");
      const left = l.source.edge, right = r.source.edge;
      const joined = this.#add(row, {
        variant: "Join",
        left,
        right,
        on: [{ left: a.fieldId, right: b.fieldId }],
        kind: { variant: "Inner" },
        site,
      }, {
        incremental: true,
        identity: { variant: "Join", left: left.node, right: right.node, site },
      });
      const fn = this.#dependency(
        buildExpression(
          this.#context,
          call,
          [row],
          r.type,
          (scope, [item]) =>
            scope.emit({
              variant: "RecordNew",
              fields: [...r.row.fields].map(([field, def]) => ({
                field,
                value: scope.slot(
                  scope.emit(
                    { variant: "RowGet", row: scope.slot(item), field },
                    def.optional
                      ? this.#context.internTypeDef({
                        variant: "Optional",
                        value: def.ty,
                      })
                      : def.ty,
                  ),
                ),
              })),
            }, r.type),
        ),
      );
      this.#record(call, "join", "Set", true);
      return this.#add(r.type, {
        variant: "Map",
        from: joined.edge,
        function: fn,
        subKey: undefined,
      }, joined);
    }
    const left = this.#lower(receiver);
    const right = this.#lower(innerSource);
    const field = (ty: TypeId) => ({
      ty,
      optional: false,
      requiresIntegrity: undefined,
    });
    const leftFields = new Map([[0, field(a.typeId)]]);
    const rightFields = new Map([[1, field(b.typeId)], [2, field(rightType)]]);
    const project = (
      source: Collection,
      fields: typeof leftFields,
      key: number,
      name: string,
      item?: number,
    ): Collection => {
      const row = this.#context.internTypeDef({ variant: "Row", fields });
      const fn = this.#dependency(buildExpression(
        this.#context,
        call,
        [source.edge.rowType],
        row,
        (scope, [value]) =>
          scope.emit({
            variant: "RecordNew",
            fields: [
              {
                field: key,
                value: scope.slot(scope.member(value, name, call)),
              },
              ...(item === undefined
                ? []
                : [{ field: item, value: scope.slot(value) }]),
            ],
          }, row),
      ));
      return this.#add(row, {
        variant: "Map",
        from: source.edge,
        function: fn,
        subKey: undefined,
      }, {
        ...source,
        order: [inputOrder, rowIdentity],
      });
    };
    const l = project(left, leftFields, 0, keys.outerKey);
    const r = project(right, rightFields, 1, keys.innerKey, 2);
    const row = this.#context.internTypeDef({
      variant: "Row",
      fields: new Map([...leftFields, ...rightFields]),
    });
    const site = this.#site(call, "join");
    const joined = this.#add(row, {
      variant: "Join",
      left: l.edge,
      right: r.edge,
      on: [{ left: 0, right: 1 }],
      kind: { variant: "Inner" },
      site,
    }, {
      identity:
        l.identity.variant === "Untraced" || r.identity.variant === "Untraced"
          ? { variant: "Untraced" }
          : { variant: "Join", left: l.edge.node, right: r.edge.node, site },
    });
    const fn = this.#dependency(
      buildExpression(
        this.#context,
        call,
        [row],
        rightType,
        (scope, [value]) =>
          scope.emit(
            { variant: "RowGet", row: scope.slot(value), field: 2 },
            rightType,
          ),
      ),
    );
    this.#record(call, "join", "Set", true);
    return this.#add(rightType, {
      variant: "Map",
      from: joined.edge,
      function: fn,
      subKey: undefined,
    }, joined);
  }

  #distinct(node: ts.Expression): Collection | undefined {
    const spread =
      ts.isArrayLiteralExpression(node) && node.elements.length === 1 &&
        ts.isSpreadElement(node.elements[0])
        ? node.elements[0].expression
        : undefined;
    const fromCall = ts.isCallExpression(node) && isMember(node.expression) &&
        method(this.#context, node.expression) === "ArrayConstructor.from" &&
        node.arguments.length === 1
      ? node.arguments[0]
      : undefined;
    const set = spread ?? fromCall;
    if (!set || !ts.isNewExpression(unwrap(set))) return;
    const calls = unwrap(set) as ts.NewExpression;
    const constructor = symbolAt(this.#context.checker, calls.expression);
    if (
      constructor?.name !== "Set" ||
      !this.#context.symbols.librarySymbol(constructor) ||
      calls.arguments?.length !== 1
    ) return;
    const source = calls.arguments[0];
    const type = this.#collectionType(source);
    if (type === undefined || !this.#ordered(type)) return;
    const from = this.#lower(source);
    const key = this.#dependency(
      buildExpression(this.#context, node, [type], type, (_, [value]) => value),
    );
    const site = this.#site(node, "distinct");
    this.#record(node, "distinct", "Set", true);
    return this.#add(type, {
      variant: "Distinct",
      from: from.edge,
      key,
      site,
    }, {
      bound: from.bound,
      identity: from.identity.variant === "Untraced"
        ? from.identity
        : { variant: "Distinct", key, site },
    });
  }

  #rowOnly(body: Body, expression: ts.Node = body.body): boolean {
    const checker = this.#context.checker;
    const file = body.getSourceFile();
    let captures = false;
    const visit = (node: ts.Node): void => {
      if (captures) return;
      if (
        ts.isIdentifier(node) &&
        !(isMember(node.parent) && ts.isPropertyAccessExpression(node.parent) &&
          node.parent.name === node)
      ) {
        const symbol = symbolAt(checker, node);
        const declaration = symbol?.valueDeclaration;
        if (
          declaration && declaration.getSourceFile() === file &&
          (declaration.getStart() < body.getStart() ||
            declaration.getEnd() > body.getEnd()) &&
          !ts.isFunctionDeclaration(declaration)
        ) captures = true;
      }
      ts.forEachChild(node, visit);
    };
    visit(expression);
    return !captures;
  }

  #int(): TypeId {
    return this.#context.internTypeDef({ variant: "Int" });
  }
  #bool(): TypeId {
    return this.#context.internTypeDef({ variant: "Bool" });
  }

  #union(node: ts.Node, sources: readonly Collection[]): Collection {
    const row = sources[0].edge.rowType;
    if (sources.some(({ edge }) => edge.rowType !== row)) {
      refuse(node, "Union branches must have the same element type.");
    }
    const bound = sources.every((source) => source.bound !== undefined)
      ? sources.reduce((total, source) => total + source.bound!, 0)
      : undefined;
    return this.#add(row, {
      variant: "Union",
      sources: sources.map(({ edge }) => edge),
    }, { bound, incremental: sources.every((source) => source.incremental) });
  }

  #constant(value: number): QueryArgument {
    return {
      variant: "Constant",
      id: this.#context.internConstant({
        variant: "Value",
        ty: this.#int(),
        value: { variant: "Int", value: BigInt(value) },
      }),
    };
  }

  #key(node: ts.Expression): ts.Symbol | ts.Expression {
    return ts.isIdentifier(node)
      ? symbolAt(this.#context.checker, node) ?? node
      : node;
  }

  #argument(node: ts.Expression, required: TypeId): QueryArgument {
    node = unwrap(node);
    if (
      ts.isStringLiteralLike(node) &&
      this.#context.typeDef(required).variant === "String"
    ) {
      return {
        variant: "Constant",
        id: this.#context.internConstant({
          variant: "Value",
          ty: required,
          value: { variant: "String", value: node.text },
        }),
      };
    }
    if (
      ts.isNumericLiteral(node) &&
      this.#context.typeDef(required).variant === "Number"
    ) {
      return {
        variant: "Constant",
        id: this.#context.internConstant({
          variant: "Value",
          ty: required,
          value: { variant: "Number", value: Number(node.text) },
        }),
      };
    }
    const binding = this.#scalarBinding(node);
    if (binding && binding.type !== required) {
      refuse(node, "The argument type disagrees with its operator.");
    }
    return this.#parameter(
      node,
      required,
      binding?.source ?? { variant: "Caller" },
    );
  }

  #scalarBinding(node: ts.Expression): {
    type: TypeId;
    source: ParameterSource;
    binding?: ExpressionInput;
  } | undefined {
    const binding = this.#context.resolveInput?.(node);
    const name = this.#context.resolveContext?.(node);
    const source = binding?.source ??
      (name === "viewer"
        ? { variant: "Viewer" } as const
        : name === "utcDay"
        ? { variant: "CurrentDate" } as const
        : name === "time"
        ? { variant: "TimeBucket", seconds: 1n } as const
        : binding?.singleton
        ? { variant: "Input", input: binding.input } as const
        : undefined);
    if (!source) return;
    const type = source.variant === "Viewer"
      ? this.#context.internTypeDef({ variant: "Principal" })
      : source.variant === "CurrentDate"
      ? this.#context.internTypeDef({ variant: "Date" })
      : source.variant === "TimeBucket"
      ? this.#context.internTypeDef({ variant: "Time" })
      : binding?.element ?? this.#type(node);
    return { type, source, binding };
  }

  #parameter(
    node: ts.Expression,
    type: TypeId,
    source: ParameterSource,
  ): Extract<QueryArgument, { variant: "Parameter" }> {
    const key = this.#key(node);
    const id = this.#parameterKeys.get(key) ?? this.#parameters.length;
    if (id === this.#parameters.length) {
      this.#parameters.push({ id, ty: type, source });
      this.#parameterKeys.set(key, id);
      switch (source.variant) {
        case "Caller":
          this.#arguments.set(id, node);
          break;
        case "Input":
          this.#input({ variant: "Binding", input: source.input });
          break;
        case "Viewer":
        case "CurrentDate":
        case "TimeBucket":
          this.#input(source);
          break;
      }
    } else if (this.#parameters[id].ty !== type) {
      refuse(node, "The same query parameter is used with incompatible types.");
    }
    return { variant: "Parameter", id };
  }

  #guardPath(raw: ts.Expression, seen = new Set<ts.Expression>()): {
    parameter: number;
    path: number[];
    type: TypeId;
  } | undefined {
    const node = unwrap(raw);
    if (seen.has(node)) return;
    seen.add(node);
    const bound = this.#scalarBinding(node);
    if (bound) {
      const { id } = this.#parameter(node, bound.type, bound.source);
      return { parameter: id, path: [], type: bound.type };
    }
    const alias = initializer(this.#context, node);
    if (alias) return this.#guardPath(alias, seen);
    if (!isMember(node) || ts.isOptionalChain(node)) return;
    const root = this.#guardPath(node.expression, seen);
    const name = memberKey(node, this.#context.checker);
    const field = root && name !== undefined &&
      fieldAt(this.#context, root.type, name);
    if (root && field) {
      return {
        ...root,
        path: [...root.path, field.fieldId],
        type: field.typeId,
      };
    }
  }

  /** Keeps an authored comparator and its stable input order in the graph. */
  #sort(node: ts.Expression, from: Collection, compare: Body): Collection {
    const element = from.edge.rowType;
    const fn = this.#dependency(buildFunction(this.#context, compare, {
      parameters: [element, element],
      result: this.#context.internTypeDef({ variant: "Number" }),
    }));
    this.#record(node, "sort", "Set", true);
    return this.#add(
      element,
      { variant: "Sort", from: from.edge, compare: fn },
      { identity: from.identity, bound: from.bound },
    );
  }

  #simpleBound(node: ts.Expression): boolean {
    if (this.#nonnegative(node) !== undefined) return true;
    const scalar = this.#scalarBinding(node);
    return !!scalar && scalar.binding?.requiresIntegrity === undefined;
  }

  #window(
    call: ts.CallExpression,
    receiver: ts.Expression,
    prepared?: Collection,
  ): Collection | undefined {
    const [start, end] = call.arguments;
    if (call.arguments.length > 2) return;
    if (
      call.arguments.some((arg) =>
        ts.isPrefixUnaryExpression(arg) && !ts.isNumericLiteral(arg.operand)
      )
    ) return;
    const offset = start ? this.#nonnegative(start) : 0;
    const endIndex = end && this.#nonnegative(end);
    const sorted = prepared ? undefined : this.#sortable(receiver);
    if (sorted === null) return;
    let from = prepared ?? this.#lower(sorted?.source ?? receiver);
    const order = sorted && this.#sortKeys(sorted.compare, from.edge.rowType);
    if (sorted && !order) {
      if (
        !this.#rowOnly(sorted.compare) ||
        sorted.compare.parameters.length !== 2 ||
        !call.arguments.every((arg) => this.#simpleBound(arg))
      ) return;
      from = this.#sort(receiver, from, sorted.compare);
    }
    if (offset !== undefined && endIndex !== undefined) {
      const count = Math.max(0, endIndex - offset);
      return this.#addWindow(
        from,
        order || from.order,
        this.#constant(count),
        offset,
        count,
      );
    }
    const bound = (node: ts.Expression | undefined): QueryArgument => {
      if (!node) {
        return {
          variant: "Constant",
          id: this.#context.internConstant({
            variant: "Value",
            ty: this.#context.internTypeDef({ variant: "Unit" }),
            value: { variant: "Unit" },
          }),
        };
      }
      if (
        ts.isPrefixUnaryExpression(node) &&
        node.operator === ts.SyntaxKind.MinusToken &&
        ts.isNumericLiteral(node.operand)
      ) {
        return {
          variant: "Constant",
          id: this.#context.internConstant({
            variant: "Value",
            ty: this.#type(node),
            value: { variant: "Number", value: -Number(node.operand.text) },
          }),
        };
      }
      const index = this.#nonnegative(node);
      return index === undefined
        ? this.#argument(node, this.#type(node))
        : this.#constant(index);
    };
    return this.#add(from.edge.rowType, {
      variant: "Window",
      from: from.edge,
      spec: {
        order: order || from.order,
        anchor: { variant: "Slice" },
        direction: ascending,
        offset: start && bound(start),
        count: bound(end),
      },
    }, { identity: from.identity, bound: from.bound });
  }

  #sortable(
    receiver: ts.Expression,
  ): { source: ts.Expression; compare: Body } | null | undefined {
    const source = unwrap(initializer(this.#context, receiver) ?? receiver);
    if (
      ts.isCallExpression(source) && isMember(source.expression) &&
      method(this.#context, source.expression) === "Array.toSorted"
    ) {
      const compare = source.arguments.length === 1 &&
        bodyOf(this.#context.checker, source.arguments[0]);
      return compare ? { source: source.expression.expression, compare } : null;
    }
  }

  #sortKeys(compare: Body, row: TypeId): readonly OrderKey[] | undefined {
    const [a, b] = compare.parameters;
    const result = singleResult(compare.body);
    if (!a || !b || !result || this.#context.typeDef(row).variant !== "Row") {
      return;
    }
    const keys: OrderKey[] = [];
    const collect = (raw: ts.Expression): boolean => {
      const node = unwrap(raw);
      if (!ts.isBinaryExpression(node)) return false;
      if (node.operatorToken.kind === ts.SyntaxKind.BarBarToken) {
        return collect(node.left) && collect(node.right);
      }
      if (node.operatorToken.kind !== ts.SyntaxKind.MinusToken) return false;
      const left = parameterField(this.#context, node.left, a.name);
      const right = parameterField(this.#context, node.right, b.name);
      const reverseLeft = parameterField(this.#context, node.left, b.name);
      const reverseRight = parameterField(this.#context, node.right, a.name);
      const name = left && left === right
        ? left
        : reverseLeft && reverseLeft === reverseRight
        ? reverseLeft
        : undefined;
      if (!name) return false;
      const field = fieldAt(this.#context, row, name);
      if (
        !field || field.optional || !field.finite ||
        this.#context.typeDef(field.typeId).variant !== "Number" ||
        keys.some((key) =>
          key.column.variant === "Field" && key.column.field === field.fieldId
        )
      ) return false;
      keys.push({
        column: { variant: "Field", field: field.fieldId },
        direction: { variant: left === name ? "Ascending" : "Descending" },
      });
      return true;
    };
    return collect(result) ? [...keys, inputOrder, rowIdentity] : undefined;
  }

  #addWindow(
    from: Collection,
    order: readonly OrderKey[],
    count: QueryArgument,
    offset: number,
    bound?: number,
  ): Collection {
    const producer = this.#nodes[from.edge.node].operator;
    const scan = producer.variant === "Scan" &&
      this.#scans.get(producer.relation);
    const incremental = from.incremental && !!scan &&
      (order.length === 1 || (order.length === 2 && scan.order.length === 2));
    return this.#add(from.edge.rowType, {
      variant: "Window",
      from: from.edge,
      spec: {
        order,
        anchor: { variant: "Start" },
        direction: ascending,
        offset: offset ? this.#constant(offset) : undefined,
        count,
      },
    }, {
      identity: from.identity,
      order: [inputOrder, rowIdentity],
      bound: bound ?? from.bound,
      incremental,
    });
  }

  #nonnegative(raw: ts.Expression): number | undefined {
    const node = unwrap(raw);
    if (!ts.isNumericLiteral(node)) return;
    const number = Number(node.text);
    if (Number.isSafeInteger(number) && number >= 0) return number;
  }

  #one(call: ts.CallExpression, member: Member): Collection | undefined {
    if (method(this.#context, member) === "Array.at") {
      if (
        call.arguments.length !== 1 ||
        this.#nonnegative(call.arguments[0]) !== 0
      ) return;
      const sorted = this.#sortable(member.expression);
      if (sorted === null) return;
      const from = this.#lower(sorted?.source ?? member.expression);
      const order = sorted && this.#sortKeys(sorted.compare, from.edge.rowType);
      if (sorted && !order) return;
      return this.#addWindow(
        from,
        order || from.order,
        this.#constant(1),
        0,
        1,
      );
    }
    const predicate = call.arguments.length === 1 &&
      bodyOf(this.#context.checker, call.arguments[0]);
    if (!predicate || predicate.parameters.length !== 1) return;
    const relation = relationAt(this.#context, member.expression);
    const expression = singleResult(predicate.body);
    if (
      relation && expression && ts.isBinaryExpression(expression) &&
      expression.operatorToken.kind === ts.SyntaxKind.EqualsEqualsEqualsToken
    ) {
      const parameter = predicate.parameters[0].name;
      const isRow = (node: ts.Expression) =>
        ts.isIdentifier(node) && ts.isIdentifier(parameter) &&
        symbolAt(this.#context.checker, node) ===
          symbolAt(this.#context.checker, parameter);
      const reference = isRow(expression.left)
        ? expression.right
        : isRow(expression.right)
        ? expression.left
        : undefined;
      if (reference && !this.#rowLocal(reference, predicate)) {
        const type = this.#type(reference);
        const def = this.#context.typeDef(type);
        if (
          def.variant === "Reference" && def.kind.variant === "RowRef" &&
          def.kind.rowType === relation.rowType
        ) {
          this.#input({ variant: "Relation", relation: relation.relation });
          this.#scoped ||= relation.scope === "User" ||
            relation.scope === "Session";
          this.#record(call, "find", "Point", true, new Set());
          return this.#add(relation.rowType, {
            variant: "PointRead",
            relation: relation.relation,
            reference: this.#argument(reference, type),
          }, {
            bound: 1,
            incremental: true,
            identity: { variant: "Input", from: this.#nodes.length },
          });
        }
      }
    }
    if (!this.#rowOnly(predicate)) return;
    const from = this.#lower(member.expression);
    const fn = this.#dependency(
      buildFunction(this.#context, predicate, {
        parameters: [from.edge.rowType],
        result: this.#bool(),
      }),
    );
    const filtered = this.#add(from.edge.rowType, {
      variant: "Filter",
      from: from.edge,
      predicate: fn,
    }, from);
    this.#record(call, "find", "Set", true);
    return this.#addWindow(filtered, from.order, this.#constant(1), 0, 1);
  }

  #count(node: Member): Collection {
    const number = this.#context.internTypeDef({ variant: "Number" });
    return this.#aggregate(
      node,
      this.#lower(node.expression),
      number,
      "Count",
      { variant: "Number", value: 0 },
    );
  }

  #aggregateCall(node: ts.CallExpression): Collection | undefined {
    if (!isMember(node.expression)) return;
    const methodName = method(this.#context, node.expression);
    if (
      (methodName === "Math.min" || methodName === "Math.max") &&
      node.arguments.length === 1 && ts.isSpreadElement(node.arguments[0])
    ) {
      const receiver = node.arguments[0].expression;
      const type = this.#collectionType(receiver);
      if (
        type === undefined || this.#context.typeDef(type).variant !== "Number"
      ) return;
      const from = this.#lower(receiver);
      const value = this.#dependency(buildExpression(
        this.#context,
        node,
        [type],
        type,
        (_, [value]) => value,
      ));
      return this.#aggregate(
        node,
        from,
        type,
        methodName === "Math.min" ? "Min" : "Max",
        {
          variant: "Number",
          value: methodName === "Math.min" ? Infinity : -Infinity,
        },
        value,
      );
    }
    // Checked integer addition can fault before an exact aggregate sum would.
  }

  #aggregate(
    node: ts.Node,
    from: Collection,
    type: TypeId,
    kind: AggregateKind["variant"],
    empty: Literal,
    value?: FunctionId,
  ): Collection {
    const key = this.#dependency(
      buildExpression(
        this.#context,
        node,
        [from.edge.rowType],
        this.#int(),
        (scope) => scope.literal({ variant: "Int", value: 0n }),
      ),
    );
    const groupRow = this.#context.internTypeDef({
      variant: "Row",
      fields: new Map([
        [0, { ty: this.#int(), optional: false, requiresIntegrity: undefined }],
        [1, { ty: type, optional: false, requiresIntegrity: undefined }],
      ]),
    });
    const site = this.#site(node, kind.toLowerCase());
    const group = this.#add(groupRow, {
      variant: "Group",
      from: from.edge,
      key,
      site,
      aggregates: new Map([[1, {
        kind: { variant: kind },
        value,
        predicate: undefined,
        empty: undefined,
      }]]),
    }, {
      bound: 1,
      identity: from.identity.variant === "Untraced"
        ? from.identity
        : { variant: "Group", key, site },
    });
    const result = this.#array(type);
    const fn = this.#dependency(
      buildExpression(
        this.#context,
        node,
        [this.#array(groupRow)],
        result,
        (scope, [groups]) => {
          const zero = scope.literal({ variant: "Int", value: 0n });
          const size = scope.emit({
            variant: "ArrayLen",
            array: scope.slot(groups),
          }, this.#int());
          const value = scope.when(
            scope.compare(size, zero, "Equal", node),
            type,
            () => scope.literal(empty, type),
            () => {
              const row = scope.arrayIndex(groups, zero, groupRow);
              return scope.emit({
                variant: "RowGet",
                row: scope.slot(row),
                field: 1,
              }, type);
            },
          );
          return scope.emit({
            variant: "ArrayNew",
            elements: [scope.slot(value)],
          }, result);
        },
      ),
    );
    this.#record(node, kind.toLowerCase(), "Set", true);
    return this.#add(type, {
      variant: "Apply",
      sources: [group.edge],
      function: fn,
    }, { bound: 1 });
  }

  #apply(
    node: ts.Expression,
    element: TypeId | undefined,
    reason?: string,
    projection?: QueryProjection,
    prepared?: Collection,
    guardedSort?: { slice: ts.CallExpression; source: ts.Expression },
  ): Collection {
    const item = projection?.item;
    const from = prepared ?? (item && this.#lower(item.source));
    const dependencies = new Map<ts.Symbol | ts.Expression, Dependency>();
    const collectionCalls = new Map<ts.Node, string>();
    const values = new Map<ts.Symbol | ts.Expression, {
      node: ts.Expression;
      type: TypeId;
      argument: QueryArgument;
      requirement?: number;
      negated?: boolean;
      guard?: Omit<GuardedInput, "consumer">;
    }>();
    const expanded = new Set<ts.Expression>();
    const folds = new Set<ts.Statement>();
    const searches = new Map<
      ts.CallExpression,
      (scope: BodyScope) => BodyValue
    >();
    const memberFields = new Map<Member, { field: number; ty: FieldType }>();
    const itemType = from && this.#context.typeDef(from.edge.rowType);
    const contractId =
      itemType?.variant === "Reference" && itemType.kind.variant === "Instance"
        ? itemType.kind.interface
        : undefined;
    const contract = contractId === undefined
      ? undefined
      : this.#context.contracts?.get(contractId);
    const outputs = new Map(
      [...contract?.outputs ?? []].map((
        [field, entry],
      ) => [entry.name.current, { field, ty: entry.ty }]),
    );
    const checker = this.#context.checker;
    const visit = (part: ts.Node): void => {
      if (
        contract && item && isMember(part) &&
        symbolAt(checker, resolveValue(checker, part.expression))
            ?.valueDeclaration === item.parameter
      ) {
        const name = memberKey(part, checker);
        const output = name && outputs.get(name);
        if (output) {
          memberFields.set(part, output);
          return;
        }
      }
      if (ts.isIdentifier(part)) {
        const symbol = symbolAt(this.#context.checker, part);
        const statements = symbol && this.#context.folds?.get(symbol);
        if (statements) {
          for (const statement of statements) {
            if (!folds.has(statement)) {
              folds.add(statement);
              visit(statement);
            }
          }
          return;
        }
      }
      if (ts.isCallExpression(part)) {
        if (part === guardedSort?.slice) {
          visit(guardedSort.source);
          return;
        }
        if (isMember(part.expression)) {
          const target = identityTarget(this.#context, part, part.expression);
          const relation = target &&
            relationAt(this.#context, part.expression.expression);
          if (
            target && relation && this.#type(target) === relation.rowType &&
            this.#context.typeDef(relation.rowType).variant === "Reference"
          ) {
            const includes =
              method(this.#context, part.expression) === "Array.includes";
            searches.set(
              part,
              (scope) =>
                scope.membership(part, relation.relation, target, includes),
            );
            this.#scoped ||= relation.scope === "Session" ||
              relation.scope === "User";
            visit(target);
            return;
          }
        }
        const name = this.#context.symbols.callName(part);
        const raw = part.arguments[0] && unwrap(part.arguments[0]);
        if (
          raw && name &&
          (availabilityGuards.has(name) || name === "hasIntegrity")
        ) {
          const guarded = this.#guardPath(raw);
          if (guarded) {
            const { parameter, path, type } = guarded;
            const available = availabilityGuards.has(name) &&
              this.#context.typeDef(type).variant !== "Available";
            values.set(raw, {
              node: raw,
              type: available
                ? this.#context.internTypeDef({
                  variant: "Available",
                  value: type,
                })
                : type,
              argument: {
                variant: "GuardedParameter",
                id: parameter,
                path,
                available,
              },
              guard: { parameter, path },
            });
            return;
          }
        }
      }
      if (ts.isCallExpression(part) && isMember(part.expression)) {
        const member = method(this.#context, part.expression);
        if (member?.startsWith("Array.")) {
          collectionCalls.set(part, member.slice("Array.".length));
        }
      } else if (
        isMember(part) && method(this.#context, part) === "Array.length"
      ) {
        collectionCalls.set(part, "count");
      }
      if (ts.isExpression(part)) {
        const raw = unwrap(part);
        const key = this.#key(raw);
        if (dependencies.has(key) || values.has(key)) return;
        if (
          projection && isMember(raw) &&
          method(this.#context, raw) === "Array.length" &&
          ts.isBinaryExpression(raw.parent) && raw.parent.left === raw &&
          [
            ts.SyntaxKind.EqualsEqualsEqualsToken,
            ts.SyntaxKind.ExclamationEqualsEqualsToken,
          ].includes(raw.parent.operatorToken.kind) &&
          this.#nonnegative(raw.parent.right) === 0 &&
          this.#collectionType(raw.expression) !== undefined
        ) {
          const from = this.#lower(raw.expression);
          dependencies.set(key, {
            node: raw,
            source: this.#addWindow(from, from.order, this.#constant(1), 0, 1),
            observation: "first",
          });
          return;
        }
        if (
          projection && ts.isCallExpression(raw) && isMember(raw.expression)
        ) {
          const receiver = raw.expression.expression;
          const methodName = method(this.#context, raw.expression);
          if (
            methodName === "Array.at" && raw.arguments.length === 1 &&
            this.#nonnegative(raw.arguments[0]) === 0 &&
            this.#collectionType(receiver) !== undefined
          ) {
            const from = this.#lower(receiver);
            dependencies.set(key, {
              node: receiver,
              source: this.#addWindow(
                from,
                from.order,
                this.#constant(1),
                0,
                1,
              ),
              observation: "first",
            });
            return;
          }
          if (
            methodName === "Array.some" && raw.arguments.length === 1 &&
            relationAt(this.#context, receiver)
          ) {
            const callback = bodyOf(this.#context.checker, raw.arguments[0]);
            const predicate = callback && singleResult(callback.body);
            if (callback && predicate && callback.parameters.length === 1) {
              const source = this.#apply(predicate, undefined, undefined, {
                item: {
                  source: receiver,
                  parameter: callback.parameters[0],
                  filter: true,
                  first: true,
                },
                type: this.#bool(),
                sources: [predicate],
                emit: (scope) => scope.condition(predicate),
              });
              dependencies.set(key, { node: raw, source, observation: "some" });
              return;
            }
          }
        }
        if (raw !== node && ts.isCallExpression(raw)) {
          const called = this.#context.symbols.callName(raw);
          // A derived target may be absent outside the selected conditional arm.
          // Compute it and the keys only when the authored search is reached.
          if (
            this.#context.relationDef &&
            (called === "searchText" || called === "nearest")
          ) {
            const [receiver, second, third, fourth] = raw.arguments;
            const text = called === "searchText";
            const target = text ? second : third;
            if (
              target && !this.#scalarBinding(target) &&
              !ts.isStringLiteralLike(target)
            ) {
              const options = text
                ? this.#options(third, ["fields", "weights", "match", "prefix"])
                : fourth
                ? this.#options(fourth, ["metric"])
                : new Map<string, ts.Expression>();
              const key = text ? options.get("fields") : second;
              const callback = key && bodyOf(this.#context.checker, key);
              const row = this.#collectionType(receiver);
              const hit = this.#collectionType(raw);
              if (
                !callback || callback.parameters.length !== 1 ||
                !this.#rowOnly(callback) || row === undefined ||
                hit === undefined
              ) refuse(raw, "Expected a row-only search projection.");
              const spec = this.#searchSpec(raw, options, text);
              const keyType = text
                ? this.#array(
                  this.#context.internTypeDef({ variant: "String" }),
                )
                : this.#returnType(callback);
              const { emit } = this.#rankRows(
                raw,
                callback,
                spec,
                row,
                keyType,
                hit,
                false,
                true,
              );
              searches.set(
                raw,
                (scope) =>
                  emit(scope, [
                    scope.expression(receiver),
                    scope.expression(target),
                  ]),
              );
              visit(receiver);
              visit(target);
              const source = dependencies.get(this.#key(receiver))?.source;
              if (source) {
                const { relations, scans } = this.#receiverRelations(
                  source.edge,
                );
                this.#record(
                  raw,
                  called,
                  {
                    variant: text ? "TextSearch" : "VectorSearch",
                    relations,
                    indexed: false,
                  },
                  true,
                  scans,
                );
              }
              return;
            }
          }
          if (
            (called === "searchText" || called === "nearest") &&
            !this.#rowLocal(raw, node, raw)
          ) {
            dependencies.set(key, {
              node: raw,
              source: this.#search(raw, called),
            });
            return;
          }
          if (
            isMember(raw.expression) &&
            method(this.#context, raw.expression) === "Array.slice" &&
            !this.#context.relationDef &&
            this.#isSearch(raw.expression.expression) &&
            !this.#rowLocal(raw, node, raw)
          ) {
            const source = this.#window(raw, raw.expression.expression);
            if (source) {
              dependencies.set(key, { node: raw, source });
              return;
            }
          }
        }
        const scalar = this.#scalarBinding(raw);
        if (scalar) {
          values.set(key, {
            node: raw,
            type: scalar.type,
            argument: this.#parameter(raw, scalar.type, scalar.source),
            requirement: scalar.binding?.requiresIntegrity,
            negated: scalar.binding?.negated,
          });
          return;
        }
        const relation = relationAt(this.#context, raw);
        const dep = relation
          ? { node: raw, source: this.#scan(relation, raw) }
          : this.#boundInput(raw);
        if (dep) {
          dependencies.set(key, dep);
          return;
        }
        if (this.#active.has(raw) && raw !== node) {
          refuse(raw, "Cyclic recomputation dependency.");
        }
        if (
          ts.isIdentifier(raw) &&
          !(ts.isPropertyAccessExpression(raw.parent) &&
            raw.parent.name === raw)
        ) {
          const target = initializer(this.#context, raw);
          if (target && !expanded.has(target)) {
            expanded.add(target);
            if (
              !ts.isFunctionLike(target) &&
              this.#collectionType(raw) !== undefined &&
              !(item && this.#inside(target, item.parameter.parent)) &&
              !this.#inside(target, node) && !this.#rowLocal(target, node)
            ) {
              const source = this.#lower(target);
              dependencies.set(key, { node: raw, source });
              return;
            }
            if (!this.#inside(target, node)) visit(target);
          }
        }
      }
      ts.forEachChild(part, visit);
    };
    (projection?.sources ?? [node]).forEach(visit);
    const sources = [...dependencies.values()];
    const edges = sources.map(({ source }) => source.edge);
    // Members projects public fields in input order. Keep Project over the
    // handles so mounts and event arguments retain the original occurrence.
    if (contract && contractId !== undefined && memberFields.size && from) {
      const source = this.#nodes[from.edge.node].operator;
      if (source.variant !== "Input") {
        refuse(node, "Member fields require the original collection input.");
      }
      this.#input({
        variant: "Members",
        collection: { variant: "Binding", input: source.input },
        interface: contractId,
      });
      const row = this.#context.internTypeDef({
        variant: "Row",
        fields: new Map(
          [...contract.outputs].map(([id, field]) => [id, field.ty]),
        ),
      });
      const fields = this.#add(row, {
        variant: "Members",
        from: from.edge,
        interface: contractId,
      });
      edges.push(from.edge, fields.edge);
    }
    const rowType = projection?.type ?? element ?? this.#type(node);
    const result = from ? rowType : this.#array(rowType);
    const scalars = [...values.values()];
    const parameters = [
      ...edges.map((edge) => this.#array(edge.rowType)),
      ...scalars.map(({ type }) => type),
      ...(from ? [from.edge.rowType] : []),
    ];
    const fn = buildExpression(
      this.#context,
      node,
      parameters,
      result,
      (scope, args) => {
        if (contract && memberFields.size) {
          const row = scope.memberRow(
            args.at(-1)!,
            args[sources.length],
            args[sources.length + 1],
          );
          for (const [access, { field, ty }] of memberFields) {
            const type = ty.optional
              ? this.#context.internTypeDef({
                variant: "Optional",
                value: ty.ty,
              })
              : ty.ty;
            const value = scope.emit({
              variant: "RowGet",
              row: scope.slot(row),
              field,
            }, type);
            scope.bindOccurrence(
              access,
              ty.requiresIntegrity === undefined
                ? value
                : scope.requireIntegrity(value, ty.requiresIntegrity),
            );
          }
        }
        sources.forEach(({ node, observation }, index) => {
          const value = args[index];
          if (observation === "some") {
            const length = scope.member(value, "length", node);
            scope.bindOccurrence(
              node,
              scope.compare(
                length,
                scope.literal({ variant: "Number", value: 0 }),
                "Greater",
                node,
              ),
            );
          } else if (observation) {
            scope.bindOccurrence(
              node,
              isMember(node) && method(this.#context, node) === "Array.length"
                ? scope.member(value, "length", node)
                : value,
            );
          } else scope.bind(node, value);
        });
        for (const [index, { node, type, requirement }] of scalars.entries()) {
          let value = args[edges.length + index];
          if (requirement !== undefined) {
            value = scope.requireIntegrity(value, requirement);
          }
          if (
            ["Date", "Time"].includes(this.#context.typeDef(type).variant) &&
            this.#context.typeDef(this.#type(node)).variant === "Number"
          ) {
            value = scope.emit(
              { variant: "ContextNumber", value: scope.slot(value) },
              this.#type(node),
            );
          }
          if (scalars[index].negated) {
            value = scope.compare(
              value,
              scope.literal({ variant: "Bool", value: false }),
              "Equal",
              node,
            );
          }
          if (scalars[index].guard) scope.bindOccurrence(node, value);
          else scope.bind(node, value);
        }
        if (guardedSort) {
          scope.bindComputation(
            guardedSort.slice,
            () => scope.expression(guardedSort.source),
          );
        }
        for (const [call, emit] of searches) {
          scope.bindComputation(call, () => emit(scope));
        }
        scope.statements([...folds].sort((a, b) => a.pos - b.pos));
        if (item && projection) {
          scope.bindParameter(item.parameter.name, args.at(-1)!);
          return projection.emit(scope);
        }
        if (element !== undefined) return scope.expression(node, result);
        const value = projection?.emit(scope) ??
          scope.expression(node, rowType);
        return scope.emit({
          variant: "ArrayNew",
          elements: [scope.slot(value)],
        }, result);
      },
    );
    const id = this.#dependency(fn);
    for (const { guard } of scalars) {
      if (
        guard &&
        !this.#guards.some(({ parameter, path, consumer }) =>
          consumer === id && parameter === guard.parameter &&
          path.join(",") === guard.path.join(",")
        )
      ) this.#guards.push({ ...guard, consumer: id });
    }
    const unbounded = (memberFields.size > 0 && from?.bound === undefined) ||
      sources.some(({ source }) => source.bound === undefined);
    if (reason || unbounded) {
      this.#diagnostics.push(report(
        node,
        [
          reason,
          unbounded
            ? "Apply recomputes an unbounded input collection."
            : undefined,
        ].filter(Boolean).join(" "),
        "notice",
        "VIEW-11",
        "Apply",
      ));
    }
    for (const [site, kind] of collectionCalls) {
      this.#record(site, kind, edges.length ? "Set" : "None", true);
    }
    this.#record(node, "apply", edges.length ? "Set" : "None", true);
    if (from && item) {
      return this.#add(item.filter ? from.edge.rowType : rowType, {
        variant: "Project",
        from: from.edge,
        sources: edges,
        arguments: scalars.map((s) => s.argument),
        function: id,
        filter: !!item.filter,
        first: !!item.first,
      }, { identity: from.identity, bound: item.first ? 1 : from.bound });
    }
    return this.#add(
      rowType,
      scalars.length
        ? {
          variant: "ApplyWithArguments",
          sources: edges,
          arguments: scalars.map(({ argument }) => argument),
          function: id,
          site: this.#site(node, "apply"),
        }
        : { variant: "Apply", sources: edges, function: id },
      {
        bound: element === undefined ? 1 : undefined,
      },
    );
  }

  #inside(node: ts.Node, outer: ts.Node): boolean {
    return node.getSourceFile() === outer.getSourceFile() &&
      node.pos >= outer.pos && node.end <= outer.end;
  }

  #rowLocal(target: ts.Node, outer: ts.Node, own?: ts.Node): boolean {
    let found = false;
    const visit = (node: ts.Node): void => {
      if (ts.isIdentifier(node)) {
        const declaration = symbolAt(this.#context.checker, node)
          ?.valueDeclaration;
        if (
          declaration && this.#inside(declaration, outer) &&
          (!own || !this.#inside(declaration, own))
        ) found = true;
      }
      if (!found) ts.forEachChild(node, visit);
    };
    visit(target);
    return found;
  }

  /** Recognizes a direct search or a constant alias of its results. */
  #isSearch(node: ts.Expression, seen = new Set<ts.Expression>()): boolean {
    node = unwrap(node);
    if (seen.has(node)) return false;
    seen.add(node);
    if (ts.isCallExpression(node)) {
      const name = this.#context.symbols.callName(node);
      return name === "searchText" || name === "nearest";
    }
    const alias = initializer(this.#context, node);
    return alias !== undefined && this.#isSearch(alias, seen);
  }

  /** Finds the full scans and indexed reads supplying an operator's input. */
  #receiverRelations(edge: QueryEdge): {
    relations: ReadonlySet<RelationId>;
    scans: ReadonlySet<RelationId>;
  } {
    const relations = new Set<RelationId>();
    const scans = new Set<RelationId>();
    const pending = [edge];
    const seen = new Set<number>();
    for (let i = 0; i < pending.length; i++) {
      const { node } = pending[i];
      if (seen.has(node)) continue;
      seen.add(node);
      const operator = this.#nodes[node].operator;
      if (operator.variant === "Scan") {
        relations.add(operator.relation);
        scans.add(operator.relation);
      } else if (operator.variant === "Join") {
        pending.push(operator.left, operator.right);
      } else if (operator.variant === "IndexedSearch") {
        for (const { from } of operator.sources) {
          const scan = this.#nodes[from.node].operator;
          if (scan.variant === "Scan") relations.add(scan.relation);
        }
      } else if ("from" in operator) {
        pending.push(operator.from);
      } else if ("sources" in operator) {
        for (const source of operator.sources) pending.push(source);
      }
    }
    return { relations, scans };
  }

  #search(call: ts.CallExpression, name: "searchText" | "nearest"): Collection {
    const [receiver, second, third, fourth] = call.arguments;
    if (
      !receiver || !second || !third ||
      call.arguments.length > (name === "nearest" ? 4 : 3)
    ) {
      refuse(call, "The search requires a collection, key, and target.", name);
    }
    const text = name === "searchText";
    const options = text
      ? this.#options(third, ["fields", "weights", "match", "prefix"])
      : fourth
      ? this.#options(fourth, ["metric"])
      : new Map<string, ts.Expression>();
    const key = text ? options.get("fields") : second;
    const callback = key && bodyOf(this.#context.checker, key);
    if (
      !callback || callback.parameters.length !== 1 || !this.#rowOnly(callback)
    ) {
      refuse(call, "The search key needs a row-only callable.", name);
    }
    const target = text ? second : third;
    const spec = this.#searchSpec(call, options, text);
    let resultType = this.#collectionType(call);
    if (resultType === undefined) {
      refuse(call, "Search hits need an authored result layout.", name);
    }
    let branches = this.#searchSources(receiver);
    const site = this.#site(call, name);
    const keyType = spec.variant === "Text"
      ? this.#array(this.#context.internTypeDef({ variant: "String" }))
      : this.#returnType(callback);
    const { argument, type: targetType } = text
      ? {
        argument: this.#argument(target, this.#type(target)),
        type: this.#type(target),
      }
      : this.#vectorTarget(target, keyType);
    let sources: IndexedSearchSource[] | undefined;
    let fallback: Collection | undefined;
    let rows = this.#collectionType(receiver);
    let reason = this.#searchFallbackReason(receiver);
    // Index key functions consume materialized rows. Keep that layout through
    // the hit and its item projection when the view reads the hit's fields.
    if (
      this.#list && branches?.length === 1 && !branches[0].projections.length &&
      rows !== undefined
    ) {
      const ref = this.#context.typeDef(rows);
      const hit = this.#context.typeDef(resultType);
      const item = fieldAt(this.#context, resultType, "row");
      if (
        ref.variant === "Reference" && ref.kind.variant === "RowRef" &&
        hit.variant === "Record" && item
      ) {
        const branch = branches[0];
        const original = resultType;
        rows = ref.kind.rowType;
        branches = [{
          ...branch,
          relation: { ...branch.relation, rowType: rows },
        }];
        const fields = new Map(hit.fields);
        fields.set(item.fieldId, { ...fields.get(item.fieldId)!, ty: rows });
        resultType = this.#context.internTypeDef({ variant: "Record", fields });
        this.#context.copyLayout?.(original, resultType, [
          "row",
          "score",
          "spans",
        ]);
      }
    }
    if (branches && rows !== undefined) {
      try {
        const indexes = branches.map((branch) =>
          this.#prepareSearchIndex(branch, callback, keyType, spec, site, rows!)
        );
        sources = indexes.map(({ branch, index, values, project }) => ({
          from: this.#scan(branch.relation, branch.node, false).edge,
          index: this.#context.addSearchIndex(branch.relation.relation, index),
          parts: values.map(({ value, type }) => this.#argument(value, type)),
          project,
        }));
      } catch (error) {
        if (!(error instanceof LoweringError)) throw error;
        reason =
          "The search projection or filter cannot be evaluated from its source row alone.";
      }
    }
    if (!sources) {
      fallback = this.#lower(receiver);
      rows = fallback.edge.rowType;
      const keptAccepted = !this.#scoped && fallback.incremental &&
        fallback.identity.variant !== "Untraced" &&
        this.#context.typeDef(rows).variant === "Row" &&
        !relationAt(this.#context, receiver) && !this.#storedAlias(receiver);
      this.#diagnostics.push({
        ...report(
          call,
          `${reason} Search recomputes. Kept would ${
            keptAccepted ? "be accepted" : "be refused"
          }.`,
          "notice",
          "SEARCH-40",
          name,
        ),
        searchFallback: { reason, keptAccepted },
      });
    }
    const functionId = this.#searchFunction(
      call,
      callback,
      spec,
      rows!,
      targetType,
      keyType,
      resultType,
      sources !== undefined,
    );
    const { relations, scans } = sources && branches
      ? {
        relations: new Set(branches.map(({ relation }) => relation.relation)),
        scans: new Set<RelationId>(),
      }
      : this.#receiverRelations(fallback!.edge);
    this.#record(
      call,
      name,
      {
        variant: text ? "TextSearch" : "VectorSearch",
        relations,
        indexed: sources !== undefined,
      },
      true,
      scans,
    );
    return this.#add(
      resultType,
      sources
        ? {
          variant: "IndexedSearch",
          sources,
          target: argument,
          rows: rows!,
          function: functionId,
          site,
        }
        : {
          variant: "RecomputedSearch",
          from: fallback!.edge,
          target: argument,
          function: functionId,
          direction: { variant: text ? "Descending" : "Ascending" },
        },
      sources?.length === 1
        ? { identity: { variant: "Input", from: sources[0].from.node } }
        : { identity: fallback?.identity ?? { variant: "Untraced" } },
    );
  }

  /** Adapts absent targets and numeric embeddings to the key's vector type. */
  #vectorTarget(node: ts.Expression, key: TypeId): {
    argument: QueryArgument;
    type: TypeId;
  } {
    const authored = this.#type(node);
    const definition = this.#context.typeDef(authored);
    const keyDef = this.#context.typeDef(key);
    const vector = keyDef.variant === "Optional" ? keyDef.value : key;
    const payload = definition.variant === "Optional"
      ? definition.value
      : authored;
    const target = this.#context.typeDef(payload);
    if (target.variant === "Vector") {
      return { argument: this.#argument(node, authored), type: authored };
    }
    const vectorDef = this.#context.typeDef(vector);
    const empty = target.variant === "Unit";
    if (
      vectorDef.variant !== "Vector" ||
      (!empty && (vectorDef.source.variant !== "Numbers" ||
        target.variant !== "Array" ||
        this.#context.typeDef(target.element).variant !== "Number"))
    ) refuse(node, "Nearest needs a vector target of the key's source.");
    const type = this.#context.internTypeDef({
      variant: "Optional",
      value: vector,
    });
    const none = (scope: BodyScope) =>
      scope.emit({ variant: "OptionalNone" }, type);
    if (
      empty && ts.isIdentifier(unwrap(node)) &&
      unwrap(node).getText() === "undefined" &&
      !symbolAt(this.#context.checker, unwrap(node))?.valueDeclaration
    ) {
      const fn = this.#dependency(
        buildExpression(this.#context, node, [], type, none),
      );
      return { argument: { variant: "Compute", function: fn }, type };
    }
    const argument = this.#argument(node, authored);
    if (argument.variant !== "Parameter") {
      throw new TypeError("Expected target parameter");
    }
    const fn = this.#dependency(buildExpression(
      this.#context,
      node,
      [authored],
      type,
      (scope, [value]) => {
        if (empty) return none(scope);
        const convert = (numbers: BodyValue) =>
          scope.emit({
            variant: "OptionalSome",
            value: scope.slot(scope.emit({
              variant: "ToVector",
              numbers: scope.slot(numbers),
            }, vector)),
          }, type);
        return definition.variant === "Optional"
          ? scope.when(
            scope.emit(
              { variant: "OptionalIsSome", value: scope.slot(value) },
              this.#bool(),
            ),
            type,
            () =>
              convert(scope.emit({
                variant: "OptionalGet",
                value: scope.slot(value),
              }, payload)),
            () => none(scope),
          )
          : convert(value);
      },
    ));
    return {
      argument: {
        variant: "ComputeWithParameter",
        id: argument.id,
        function: fn,
      },
      type,
    };
  }

  #searchFallbackReason(raw: ts.Expression): string {
    const node = unwrap(raw);
    const alias = initializer(this.#context, node);
    if (alias && alias !== node && !ts.isIdentifier(unwrap(alias))) {
      return this.#searchFallbackReason(alias);
    }
    const operation = ts.isCallExpression(node) && isMember(node.expression)
      ? method(this.#context, node.expression)
      : undefined;
    switch (operation) {
      case "Array.slice":
      case "Array.toSorted":
        return "The search input is a window or reordered collection.";
      case "Array.flatMap":
        return "The search input is a flatMap, which can emit several elements per source row.";
      case "Array.filter":
        return "The filter cannot select search partitions by row-only tests and parameter equality.";
      default:
        return "The collection has no composable index.";
    }
  }

  #searchSpec(
    node: ts.Node,
    options: ReadonlyMap<string, ts.Expression>,
    text: boolean,
  ): SearchSpec {
    if (!text) {
      const metric = options.get("metric");
      if (
        metric &&
        (!ts.isStringLiteralLike(metric) ||
          !["cosine", "euclidean"].includes(metric.text))
      ) {
        refuse(metric, "Expected a static vector metric.");
      }
      return {
        variant: "Vector",
        metric: {
          variant: metric && ts.isStringLiteralLike(metric) &&
              metric.text === "euclidean"
            ? "Euclidean"
            : "Cosine",
        },
      };
    }
    const prefix = options.get("prefix");
    const match = options.get("match");
    const weights = options.get("weights");
    if (
      prefix &&
      ![ts.SyntaxKind.TrueKeyword, ts.SyntaxKind.FalseKeyword].includes(
        prefix.kind,
      )
    ) {
      refuse(prefix, "Expected a static prefix option.");
    }
    if (
      match &&
      (!ts.isStringLiteralLike(match) || !["all", "any"].includes(match.text))
    ) {
      refuse(match, "Expected a static match mode.");
    }
    if (weights && !ts.isArrayLiteralExpression(weights)) {
      refuse(weights, "Expected a static array of search weights.");
    }
    const parsed = weights?.elements.map((weight) => {
      if (
        !ts.isNumericLiteral(weight) || !Number.isFinite(Number(weight.text)) ||
        Number(weight.text) <= 0
      ) {
        refuse(weight, "Index weights must be finite positive numbers.");
      }
      return Number(weight.text);
    });
    if (!options.has("fields")) {
      refuse(node, "Text search requires a fields callback.");
    }
    return {
      variant: "Text",
      prefix: prefix?.kind === ts.SyntaxKind.TrueKeyword,
      any: !!match && ts.isStringLiteralLike(match) && match.text === "any",
      weights: parsed,
    };
  }

  #returnType(body: Body): TypeId {
    const checker = this.#context.checker;
    return this.#context.internType(checker.getReturnTypeOfSignature(
      checker.getSignatureFromDeclaration(body)!,
    ));
  }

  #prepareSearchIndex(
    branch: SearchSource,
    callback: Body,
    keyType: TypeId,
    spec: SearchSpec,
    site: Uint8Array,
    rows: TypeId,
  ): {
    branch: SearchSource;
    index: IndexDef;
    values: readonly { value: ts.Expression; type: TypeId }[];
    project?: FunctionId;
  } {
    const row = branch.relation.rowType;
    const staticTerms = branch.terms.filter(({ value }) => !value);
    const projectionTypes = branch.projections.map((body) =>
      this.#returnType(body)
    );
    if ((projectionTypes.at(-1) ?? row) !== rows) {
      refuse(branch.node, "The indexed branch has a different item layout.");
    }
    const projected = (
      scope: BodyScope,
      input: BodyValue,
      depth: number,
    ): BodyValue => {
      for (let i = 0; i < depth; i++) {
        input = scope.callBody(
          branch.projections[i],
          [input],
          projectionTypes[i],
        );
      }
      return input;
    };
    const onRow = (
      term: SearchTerm,
      scope: BodyScope,
      input: BodyValue,
      result: TypeId,
    ) => {
      const value = projected(scope, input, term.depth);
      if (!term.expression) return scope.callBody(term.body, [value], result);
      scope.bindParameter(term.body.parameters[0].name, value);
      return scope.expression(term.expression, result);
    };
    const indexFunction = (
      type: TypeId,
      build: (scope: BodyScope, row: BodyValue) => BodyValue,
    ) =>
      this.#indexFunction(
        buildExpression(
          this.#context,
          branch.node,
          [row],
          type,
          (scope, [row]) => build(scope, row),
        ),
        branch.node,
      );
    const filter = staticTerms.length
      ? indexFunction(this.#bool(), (scope, input) => {
        const matches = (i: number): BodyValue => {
          const term = staticTerms[i];
          if (!term) return scope.literal({ variant: "Bool", value: true });
          return scope.when(
            onRow(term, scope, input, this.#bool()),
            this.#bool(),
            () => matches(i + 1),
            () => scope.literal({ variant: "Bool", value: false }),
          );
        };
        return matches(0);
      })
      : undefined;
    const parts: FunctionId[] = [];
    const values: { value: ts.Expression; type: TypeId }[] = [];
    for (const term of branch.terms) {
      if (!term.value || !term.expression) continue;
      const type = this.#type(term.expression);
      parts.push(
        indexFunction(type, (scope, input) => onRow(term, scope, input, type)),
      );
      values.push({ value: term.value, type });
    }
    const project = branch.projections.length
      ? indexFunction(
        rows,
        (scope, input) => projected(scope, input, branch.projections.length),
      )
      : undefined;
    const key = indexFunction(
      keyType,
      (scope, input) =>
        scope.callBody(callback, [
          projected(scope, input, branch.projections.length),
        ], keyType),
    );
    return {
      branch,
      index: { variant: "Search", site, key, filter, parts, spec },
      values,
      project,
    };
  }

  #searchFunction(
    node: ts.CallExpression,
    callback: Body,
    spec: SearchSpec,
    row: TypeId,
    target: TypeId,
    keyType: TypeId,
    hit: TypeId,
    indexed: boolean,
  ): FunctionId {
    const keys = this.#array(keyType);
    const { result, emit } = this.#rankRows(
      node,
      callback,
      spec,
      row,
      keyType,
      hit,
      indexed,
      false,
    );
    const parameters = indexed
      ? [this.#array(row), keys, target]
      : [this.#array(row), target];
    return this.#dependency(
      buildExpression(this.#context, node, parameters, result, emit),
    );
  }

  /** Emits the same ranking and authored hit layout for both query and conditional searches. */
  #rankRows(
    node: ts.CallExpression,
    callback: Body,
    spec: SearchSpec,
    row: TypeId,
    keyType: TypeId,
    hit: TypeId,
    indexed: boolean,
    inline: boolean,
  ) {
    const number = this.#context.internTypeDef({ variant: "Number" });
    const authored = this.#context.typeDef(hit);
    const text = spec.variant === "Text";
    const item = fieldAt(this.#context, hit, "item") ??
      fieldAt(this.#context, hit, "row");
    const measure = fieldAt(this.#context, hit, text ? "score" : "distance");
    const spans = text ? fieldAt(this.#context, hit, "spans") : undefined;
    if (
      !item || !measure || item.typeId !== row || measure.typeId !== number ||
      (authored.variant !== "Record" && authored.variant !== "Row") ||
      authored.fields.size !== (text ? 3 : 2) || (text && !spans)
    ) {
      refuse(node, "The authored hit layout disagrees with its search result.");
    }
    const field = (ty: TypeId) => ({
      ty,
      optional: false,
      requiresIntegrity: undefined,
    });
    const span = this.#context.internTypeDef({
      variant: "Record",
      fields: new Map([[0, field(number)], [1, field(number)], [
        2,
        field(number),
      ]]),
    });
    const spanArray = this.#array(span);
    const rank = this.#context.internTypeDef({
      variant: "Record",
      fields: new Map([
        [0, field(this.#int())],
        [1, field(number)],
        ...(text ? [[2, field(spanArray)] as const] : []),
      ]),
    });
    const entryType = this.#context.internTypeDef({
      variant: "Record",
      fields: new Map([[0, field(this.#int())], [1, field(hit)], [
        2,
        field(number),
      ]]),
    });
    const result = this.#array(inline ? hit : entryType);
    const keys = this.#array(keyType);
    const emit = (
      scope: BodyScope,
      [items, arg, query]: readonly BodyValue[],
    ) => {
      const read = (record: BodyValue, field: number, type: TypeId) =>
        scope.emit({
          variant: "RecordGet",
          record: scope.slot(record),
          field,
        }, type);
      const project = indexed ? arg : scope.mapValues(
        items,
        keys,
        (item) => scope.callBody(callback, [item], keyType),
      );
      const ranks = scope.emit({
        variant: "SearchRanks",
        keys: scope.slot(project),
        target: scope.slot(query ?? arg),
        spec,
      }, this.#array(rank));
      return scope.mapValues(ranks, result, (entry) => {
        const position = read(entry, 0, this.#int());
        const rank = read(entry, 1, number);
        const record = [
          {
            field: item.fieldId,
            value: scope.slot(
              scope.arrayIndex(items, position, row),
            ),
          },
          {
            field: measure.fieldId,
            value: scope.slot(rank),
          },
        ];
        if (spans) {
          const layout = this.#context.typeDef(spans.typeId);
          if (layout.variant !== "Array") {
            refuse(node, "Search spans must be an array.");
          }
          const output = scope.mapValues(
            read(entry, 2, spanArray),
            spans.typeId,
            (span) => {
              const fields = ["field", "start", "end"].map((name, i) => {
                const field = fieldAt(this.#context, layout.element, name);
                if (!field || field.typeId !== number) {
                  refuse(node, "Search spans need numeric coordinates.");
                }
                return {
                  field: field.fieldId,
                  value: scope.slot(read(span, i, number)),
                };
              });
              return scope.emit(
                { variant: "RecordNew", fields },
                layout.element,
              );
            },
          );
          record.push({ field: spans.fieldId, value: scope.slot(output) });
        }
        const value = scope.emit(
          { variant: "RecordNew", fields: record },
          hit,
        );
        if (inline) return value;
        return scope.emit({
          variant: "RecordNew",
          fields: [
            { field: 0, value: scope.slot(position) },
            { field: 1, value: scope.slot(value) },
            { field: 2, value: scope.slot(rank) },
          ],
        }, entryType);
      });
    };
    return { result, emit };
  }

  #indexFunction(body: PlanFunction, node: ts.Node): FunctionId {
    if (
      body.effects.reads.queries.size ||
      body.effects.reads.throughParameters.size ||
      body.effects.reads.inputs.size
    ) {
      refuse(node, "The index function can read only its original row.");
    }
    return this.#dependency(body);
  }

  #searchSources(
    raw: ts.Expression,
    active: ReadonlySet<ts.Expression> = new Set(),
  ): readonly SearchSource[] | undefined {
    const node = unwrap(raw);
    if (active.has(node)) return;
    active = new Set([...active, node]);
    const relation = relationAt(this.#context, node);
    if (relation) return [{ node, relation, projections: [], terms: [] }];
    const alias = initializer(this.#context, node);
    if (alias) return this.#searchSources(alias, active);
    const spreads = ts.isArrayLiteralExpression(node)
      ? node.elements.filter(ts.isSpreadElement)
      : [];
    const spread = ts.isArrayLiteralExpression(node) && spreads.length &&
        spreads.length === node.elements.length
      ? spreads.map((element) => element.expression)
      : undefined;
    const member = ts.isCallExpression(node) && isMember(node.expression)
      ? node.expression
      : undefined;
    const operation = member && method(this.#context, member);
    const union = spread ??
      (member && ts.isCallExpression(node) && operation === "Array.concat"
        ? [member.expression, ...node.arguments]
        : undefined);
    if (union) {
      const branches = union.map((branch) =>
        this.#searchSources(branch, active)
      );
      if (branches.every((branch) => branch !== undefined)) {
        return branches.flat();
      }
      return;
    }
    if (
      !member || !ts.isCallExpression(node) || node.arguments.length !== 1 ||
      (operation !== "Array.map" && operation !== "Array.filter")
    ) return;
    const body = bodyOf(this.#context.checker, node.arguments[0]);
    if (!body || body.parameters.length !== 1) return;
    const sources = this.#searchSources(member.expression, active);
    if (!sources) return;
    if (operation === "Array.map") {
      if (!this.#rowOnly(body)) return;
      return sources.map((branch) => ({
        ...branch,
        projections: [...branch.projections, body],
      }));
    }
    const terms = this.#searchTerms(body);
    if (!terms) return;
    return sources.map((branch) => ({
      ...branch,
      terms: [
        ...branch.terms,
        ...terms.map((term) => ({ ...term, depth: branch.projections.length })),
      ],
    }));
  }

  #searchTerms(body: Body): readonly Omit<SearchTerm, "depth">[] | undefined {
    const terms: Omit<SearchTerm, "depth">[] = [];
    const collect = (raw: ts.Expression): boolean => {
      const expression = unwrap(raw);
      if (
        ts.isBinaryExpression(expression) &&
        expression.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken
      ) {
        return collect(expression.left) && collect(expression.right);
      }
      if (this.#rowOnly(body, expression)) {
        terms.push({ body, expression });
        return true;
      }
      if (
        !ts.isBinaryExpression(expression) ||
        expression.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken
      ) return false;
      for (
        const [key, value] of [[expression.left, expression.right], [
          expression.right,
          expression.left,
        ]]
      ) {
        if (
          this.#rowLocal(key, body) && this.#rowOnly(body, key) &&
          !this.#rowLocal(value, body) && this.#equalityKey(this.#type(key)) &&
          this.#type(key) === this.#type(value)
        ) {
          terms.push({ body, expression: key, value });
          return true;
        }
      }
      return false;
    };
    const expression = singleResult(body.body);
    return expression
      ? collect(expression) ? terms : undefined
      : this.#rowOnly(body)
      ? [{ body }]
      : undefined;
  }

  #equalityKey(type: TypeId): boolean {
    return this.#ordered(type) ||
      this.#context.typeDef(type).variant === "Principal";
  }

  #ordered(type: TypeId): boolean {
    return [
      "Bool",
      "Number",
      "Int",
      "Decimal",
      "String",
      "Time",
      "Date",
      "Enum",
      "Opaque",
    ]
      .includes(this.#context.typeDef(type).variant);
  }

  #options(
    raw: ts.Expression,
    allowed: readonly string[],
  ): ReadonlyMap<string, ts.Expression> {
    const node = unwrap(raw);
    if (!ts.isObjectLiteralExpression(node)) {
      refuse(node, "Search options must be a static record.");
    }
    const options = new Map<string, ts.Expression>();
    for (const property of node.properties) {
      if (!ts.isPropertyAssignment(property)) {
        refuse(property, "Expected a static search option.");
      }
      const name = nameOf(property.name);
      if (name === undefined || !allowed.includes(name) || options.has(name)) {
        refuse(property, "Expected a distinct search option name.");
      }
      options.set(name, unwrap(property.initializer));
    }
    return options;
  }
}
