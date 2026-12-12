/** Lowers derived values to typed collection operators or pure recomputation. */

import ts from "typescript";

import { type Body, bodyOf, symbolAt, unwrap } from "../../check/symbols.ts";
import type {
  CollectionRead,
  ElementIdentity,
  Function as PlanFunction,
  FunctionId,
  GuardedInput,
  IndexDef,
  Metric,
  Operator,
  OrderKey,
  Parameter,
  QueryArgument,
  QueryDef,
  QueryEdge,
  QueryId,
  QueryNode,
  RelationId,
  TypeId,
  ViewInput,
} from "../../plan/schema.ts";
import { buildExpression, buildFunction } from "./body.ts";
import {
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
  initializer,
  isMember,
  type Member,
  method,
  nameOf,
  parameterField,
  singleResult,
} from "./syntax.ts";

/** Requests the raw indexed rows used by a search consumer that owns scoring. */
export interface QueryOptions {
  readonly searchCandidates?: boolean;
}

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
  readonly singleton: boolean;
}

/** A row-only projection or filter whose search can use the source index. */
interface SearchSource {
  readonly relation: RelationBinding;
  readonly projections: readonly Body[];
  readonly filters: readonly { body: Body; depth: number }[];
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
  options: QueryOptions,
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
  return new QueryBuilder(context, diagnostics, options).build(value, kept);
}

/** Collects dependencies and work accounting in operator dependency order. */
class QueryBuilder {
  readonly #context: ExpressionLowerContext;
  readonly #diagnostics: LowerDiagnostic[];
  readonly #settings: QueryOptions;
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

  /** Constructs an instance with no operators or query parameters. */
  constructor(
    context: ExpressionLowerContext,
    diagnostics: LowerDiagnostic[],
    options: QueryOptions,
  ) {
    this.#context = context;
    this.#diagnostics = diagnostics;
    this.#settings = options;
  }

  /** Chooses the evaluation strategy after the source graph is known. */
  build(node: ts.Expression, kept: boolean): LoweredQuery {
    const base = unwrap(node);
    const occurrence = this.#collectionType(base);
    const find = ts.isCallExpression(base) && isMember(base.expression) &&
      method(this.#context, base.expression) === "Array.find";
    const at = ts.isCallExpression(base) && isMember(base.expression) &&
      method(this.#context, base.expression) === "Array.at";
    let cardinality: LoweredQuery["cardinality"] = occurrence === undefined
      ? "One"
      : "Many";
    let result: Collection | undefined;
    if (!kept && ts.isCallExpression(base)) result = this.#guard(base);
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
    read: CollectionRead["variant"],
    returned: boolean,
    relations: ReadonlySet<RelationId> = this.#relations,
  ): void {
    const site = this.#site(node, kind);
    this.#context.recordCollectionRead(site, { variant: read });
    this.#context.recordWork(site, {
      rowsReturned: returned,
      changesSinceRead: false,
      relationsScanned: new Set(relations),
      referenceHops: 0,
      otherSpaces: 0,
      firstResultRoundTrips: 0,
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

  #dependency(body: PlanFunction, source?: ts.Node): FunctionId {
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
    if (source) {
      const guarded = new Set<number>();
      const collect = (block: PlanFunction["body"]) => {
        for (const { operation } of block.instructions) {
          if (operation.variant === "ReasonOf") guarded.add(operation.input);
          if (operation.variant === "Block") collect(operation.arm.body);
          if (operation.variant === "Loop") collect(operation.body);
          if (operation.variant === "If") {
            collect(operation.yes.body);
            collect(operation.no.body);
          }
          if (operation.variant === "Switch") {
            operation.arms.forEach((arm) => collect(arm.body));
            if (operation.default) collect(operation.default.body);
          }
        }
      };
      collect(body.body);
      if (guarded.size) {
        refuse(
          source,
          "A guarded consumer must have a declaration-bound query parameter.",
        );
      }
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

  #scan(relation: RelationBinding): Collection {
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
    if (!input) return;
    this.#input({ variant: "Binding", input: input.input });
    switch (input.source?.variant) {
      case "Viewer":
        this.#input({ variant: "Viewer" });
        break;
      case "CurrentDate":
        this.#input({ variant: "CurrentDate" });
        break;
      case "TimeBucket":
        this.#input({ variant: "TimeBucket", seconds: input.source.seconds });
        break;
    }
    const source = this.#add(input.element, {
      variant: "Input",
      input: input.input,
      arguments: new Map(),
    }, { bound: input.singleton ? 1 : input.bound, incremental: true });
    return { node, source, singleton: input.singleton ?? false };
  }

  #lower(raw: ts.Expression): Collection {
    const node = unwrap(raw);
    if (this.#active.has(node)) {
      refuse(node, "A collection cannot depend on itself.");
    }
    const relation = relationAt(this.#context, node);
    if (relation) return this.#scan(relation);
    const input = this.#boundInput(node);
    if (input && !input.singleton) return input.source;
    this.#active.add(node);
    try {
      const alias = initializer(this.#context, node);
      if (alias) return this.#lower(alias);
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
    if (name === "Array.slice") return this.#window(node, receiver);
    if (
      name !== "Array.filter" && name !== "Array.map" &&
      name !== "Array.flatMap"
    ) return;
    const callback = node.arguments.length === 1 &&
      bodyOf(this.#context.checker, node.arguments[0]);
    if (
      !callback || callback.parameters.length !== 1 || !this.#rowOnly(callback)
    ) return;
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
      callback,
    );
    if (name === "Array.flatMap") {
      const key = this.#subKey(callback, elementType);
      if (key === undefined) {
        return this.#apply(
          node,
          elementType,
          "flatMap needs an orderable, unique per-row sub-key for incremental identity.",
        );
      }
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
      from,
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

  #subKey(callback: Body, element: TypeId): FunctionId | undefined {
    const result = singleResult(callback.body);
    if (!result || !ts.isArrayLiteralExpression(result)) return;
    if (result.elements.length > 1) {
      const strings = result.elements.filter(ts.isStringLiteralLike);
      if (
        this.#context.typeDef(element).variant !== "String" ||
        strings.length !== result.elements.length ||
        new Set(strings.map((item) => item.text)).size !== strings.length
      ) return;
      return this.#dependency(
        buildExpression(
          this.#context,
          callback,
          [element],
          element,
          (_, [item]) => item,
        ),
      );
    }
    // At most one element is emitted per input row, so a constant sub-key is
    // unique within that row and independent of the value it projected.
    return this.#dependency(
      buildExpression(
        this.#context,
        callback,
        [element],
        this.#int(),
        (scope) => scope.literal({ variant: "Int", value: 0n }),
      ),
    );
  }

  #rowOnly(body: Body): boolean {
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
    visit(body.body);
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
    const id = this.#parameterKeys.get(this.#key(node)) ??
      this.#parameters.length;
    if (id === this.#parameters.length) {
      const resolved = this.#context.resolveInput?.(node);
      const source = resolved?.source ?? { variant: "Caller" };
      const type = resolved?.element ?? this.#type(node);
      if (type !== required) {
        refuse(node, "The argument type disagrees with its operator.");
      }
      this.#parameters.push({ id, ty: type, source });
      if (source.variant === "Caller") this.#arguments.set(id, node);
      this.#parameterKeys.set(this.#key(node), id);
      if (source.variant === "Viewer") this.#input({ variant: "Viewer" });
      if (source.variant === "CurrentDate") {
        this.#input({ variant: "CurrentDate" });
      }
      if (source.variant === "TimeBucket") {
        this.#input({ variant: "TimeBucket", seconds: source.seconds });
      }
    } else if (this.#parameters[id].ty !== required) {
      refuse(node, "The same query parameter is used with incompatible types.");
    }
    return { variant: "Parameter", id };
  }

  #window(
    call: ts.CallExpression,
    receiver: ts.Expression,
  ): Collection | undefined {
    const [start, end] = call.arguments;
    const offset = start ? this.#nonnegative(start) : 0;
    if (offset === undefined || !end || call.arguments.length !== 2) return;
    const endIndex = this.#nonnegative(end);
    if (endIndex === undefined) return;
    const count = Math.max(0, endIndex - offset);
    const sorted = this.#sortable(receiver);
    if (sorted === null) return;
    const from = this.#lower(sorted?.source ?? receiver);
    const order = sorted && this.#sortKeys(sorted.compare, from.edge.rowType);
    if (sorted && !order) return;
    return this.#addWindow(
      from,
      order || from.order,
      this.#constant(count),
      offset,
      count,
    );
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
      order,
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
      predicate,
    );
    const filtered = this.#add(from.edge.rowType, {
      variant: "Filter",
      from: from.edge,
      predicate: fn,
    }, from);
    this.#record(call, "find", "Set", true);
    return this.#addWindow(filtered, from.order, this.#constant(1), 0, 1);
  }

  #guard(node: ts.CallExpression): Collection | undefined {
    const name = this.#context.symbols.callName(node);
    if (
      name !== "isPending" && name !== "isRefused" && name !== "hasIntegrity"
    ) return;
    const [argument] = node.arguments;
    const binding = argument && this.#context.resolveInput?.(argument);
    if (
      !binding?.singleton ||
      this.#context.typeDef(binding.element).variant !== "Available"
    ) return;
    const source = this.#boundInput(argument)!.source;
    const parameter = this.#argument(argument, binding.element);
    if (parameter.variant !== "Parameter") {
      refuse(node, "The guard requires a query parameter.", name);
    }
    const fn = this.#dependency(
      buildExpression(
        this.#context,
        node,
        [binding.element],
        this.#bool(),
        (scope, [value]) => {
          scope.bind(argument, value);
          return scope.expression(node, this.#bool());
        },
      ),
    );
    this.#guards.push({ parameter: parameter.id, path: [], consumer: fn });
    return this.#add(this.#bool(), {
      variant: "Map",
      from: source.edge,
      function: fn,
      subKey: undefined,
    }, { bound: 1 });
  }

  #count(node: Member): Collection {
    const from = this.#lower(node.expression);
    const number = this.#context.internTypeDef({ variant: "Number" });
    const key = this.#dependency(
      buildExpression(
        this.#context,
        node,
        [from.edge.rowType],
        this.#int(),
        (scope) => scope.literal({ variant: "Int", value: 0n }),
      ),
    );
    const countRow = this.#context.internTypeDef({
      variant: "Row",
      fields: new Map([
        [0, { ty: this.#int(), optional: false, requiresIntegrity: undefined }],
        [1, { ty: number, optional: false, requiresIntegrity: undefined }],
      ]),
    });
    const site = this.#site(node, "count");
    const group = this.#add(countRow, {
      variant: "Group",
      from: from.edge,
      key,
      site,
      aggregates: new Map([[1, {
        kind: { variant: "Count" },
        value: undefined,
        predicate: undefined,
        empty: undefined,
      }]]),
    }, {
      bound: 1,
      identity: from.identity.variant === "Untraced"
        ? from.identity
        : { variant: "Group", key, site },
    });
    const result = this.#array(number);
    const fn = this.#dependency(
      buildExpression(
        this.#context,
        node,
        [this.#array(countRow)],
        result,
        (scope, [groups]) => {
          const zero = scope.literal({ variant: "Int", value: 0n });
          const size = scope.emit({
            variant: "ArrayLen",
            array: scope.slot(groups),
          }, this.#int());
          const value = scope.when(
            scope.compare(size, zero, "Equal", node),
            number,
            () => scope.literal({ variant: "Number", value: 0 }),
            () => {
              const row = scope.arrayIndex(groups, zero, countRow);
              return scope.emit({
                variant: "RowGet",
                row: scope.slot(row),
                field: 1,
              }, number);
            },
          );
          return scope.emit({
            variant: "ArrayNew",
            elements: [scope.slot(value)],
          }, result);
        },
      ),
    );
    this.#record(node, "count", "Set", true);
    return this.#add(number, {
      variant: "Apply",
      sources: [group.edge],
      function: fn,
    }, { bound: 1 });
  }

  #apply(
    node: ts.Expression,
    element: TypeId | undefined,
    reason?: string,
  ): Collection {
    const dependencies = new Map<ts.Symbol | ts.Expression, Dependency>();
    const collectionCalls = new Map<ts.Node, string>();
    const expanded = new Set<ts.Expression>();
    const visit = (part: ts.Node): void => {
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
        if (dependencies.has(key)) return;
        const relation = relationAt(this.#context, raw);
        const dep = relation
          ? { node: raw, source: this.#scan(relation), singleton: false }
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
              !this.#inside(target, node) && !this.#rowLocal(target, node)
            ) {
              const source = this.#lower(target);
              dependencies.set(key, { node: raw, source, singleton: false });
              return;
            }
            if (!this.#inside(target, node)) visit(target);
          }
        }
      }
      ts.forEachChild(part, visit);
    };
    visit(node);
    const sources = [...dependencies.values()];
    const rowType = element ?? this.#type(node);
    const result = this.#array(rowType);
    const parameters = sources.map((dep) =>
      this.#array(dep.source.edge.rowType)
    );
    const fn = buildExpression(
      this.#context,
      node,
      parameters,
      result,
      (scope, args) => {
        sources.forEach(({ node, singleton, source }, index) =>
          scope.bind(
            node,
            singleton
              ? scope.arrayIndex(
                args[index],
                scope.literal({ variant: "Int", value: 0n }),
                source.edge.rowType,
              )
              : args[index],
          )
        );
        if (element !== undefined) return scope.expression(node, result);
        const value = scope.expression(node, rowType);
        return scope.emit({
          variant: "ArrayNew",
          elements: [scope.slot(value)],
        }, result);
      },
    );
    const id = this.#dependency(fn, node);
    const unbounded = sources.some(({ source }) => source.bound === undefined);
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
      this.#record(site, kind, sources.length ? "Set" : "None", true);
    }
    this.#record(node, "apply", sources.length ? "Set" : "None", true);
    return this.#add(rowType, {
      variant: "Apply",
      sources: sources.map(({ source }) => source.edge),
      function: id,
    }, { bound: element === undefined ? 1 : undefined });
  }

  #inside(node: ts.Node, outer: ts.Node): boolean {
    return node.getSourceFile() === outer.getSourceFile() &&
      node.pos >= outer.pos && node.end <= outer.end;
  }

  #rowLocal(target: ts.Node, outer: ts.Node): boolean {
    let found = false;
    const visit = (node: ts.Node): void => {
      if (ts.isIdentifier(node)) {
        const declaration = symbolAt(this.#context.checker, node)
          ?.valueDeclaration;
        if (declaration && this.#inside(declaration, outer)) found = true;
      }
      if (!found) ts.forEachChild(node, visit);
    };
    visit(target);
    return found;
  }

  #search(call: ts.CallExpression, name: "searchText" | "nearest"): Collection {
    const [receiver] = call.arguments;
    if (!receiver) refuse(call, "The search requires a collection.", name);
    const source = this.#searchSource(receiver);
    if (!source) {
      const explanation =
        "The collection has no composable index. Kept is accepted only for an incrementally maintained collection with stable row identity.";
      this.#diagnostics.push(
        report(call, explanation, "notice", "SEARCH-40", name),
      );
      return refuse(
        call,
        "The bootstrap profile has no pure recomputing search operation.",
        name,
      );
    }
    if (!this.#settings.searchCandidates) {
      refuse(
        call,
        "The bootstrap search operator returns source rows. A scored hit with search metadata has no plan result type.",
        name,
      );
    }
    const scan = this.#scan(source.relation);
    const projectionTypes: TypeId[] = [scan.edge.rowType];
    const projects = source.projections.map((body) => {
      const expression = singleResult(body.body);
      if (!expression) {
        refuse(body, "An indexed projection must have a single result.");
      }
      const result = this.#type(expression);
      const fn = this.#indexFunction(
        buildFunction(this.#context, body, {
          parameters: [projectionTypes.at(-1)!],
          result,
        }),
        body,
      );
      projectionTypes.push(result);
      return { fn, result };
    });
    const site = this.#site(call, name);
    const filter = source.filters.length
      ? this.#indexFunction(
        buildExpression(
          this.#context,
          call,
          [scan.edge.rowType],
          this.#bool(),
          (scope, [row]) => {
            const matches = (
              value: typeof row,
              depth: number,
              index: number,
            ): typeof row => {
              const predicate = source.filters[index];
              if (!predicate) {
                return scope.literal({ variant: "Bool", value: true });
              }
              if (predicate.depth !== depth) {
                const projected = scope.callBody(source.projections[depth], [
                  value,
                ], projectionTypes[depth + 1]);
                return matches(projected, depth + 1, index);
              }
              return scope.when(
                scope.callBody(predicate.body, [value], this.#bool()),
                this.#bool(),
                () => matches(value, depth, index + 1),
                () => scope.literal({ variant: "Bool", value: false }),
              );
            };
            return matches(row, 0, 0);
          },
        ),
        call,
      )
      : undefined;
    let index: IndexDef;
    let operator: Operator;
    if (name === "searchText") {
      if (call.arguments.length !== 3) {
        refuse(call, "Text search requires a query and options.", name);
      }
      const options = this.#options(call.arguments[2], [
        "fields",
        "weights",
        "prefix",
        "match",
      ]);
      const fieldsNode = options.get("fields");
      const fields = fieldsNode && bodyOf(this.#context.checker, fieldsNode);
      const result = fields && singleResult(fields.body);
      if (
        !fields || fields.parameters.length !== 1 || !result ||
        !ts.isArrayLiteralExpression(result) || !result.elements.length
      ) {
        refuse(
          call,
          "A text index needs a fixed array of source columns.",
          name,
        );
      }
      const weights = options.get("weights");
      const columns = result.elements.map((expression, i) => {
        const field = this.#searchColumn(
          expression,
          fields.parameters[0].name,
          source,
        );
        if (
          !field || this.#context.typeDef(field.typeId).variant !== "String" ||
          field.optional
        ) {
          refuse(
            expression,
            "The bootstrap text index requires a non-optional string column.",
          );
        }
        let weight = 1;
        if (weights) {
          if (
            !ts.isArrayLiteralExpression(weights) ||
            weights.elements.length !== result.elements.length
          ) refuse(weights, "Expected one weight per text field.");
          const literal = weights.elements[i];
          if (
            !ts.isNumericLiteral(literal) ||
            !Number.isFinite(Number(literal.text)) || Number(literal.text) <= 0
          ) refuse(literal, "Index weights must be finite positive numbers.");
          weight = Number(literal.text);
        }
        return { column: field.fieldId, weight };
      });
      const prefix = options.get("prefix");
      const match = options.get("match");
      if (
        prefix && prefix.kind !== ts.SyntaxKind.TrueKeyword &&
        prefix.kind !== ts.SyntaxKind.FalseKeyword
      ) {
        refuse(
          prefix,
          "An indexed text search requires a static prefix option.",
        );
      }
      if (
        match &&
        (!ts.isStringLiteralLike(match) || !["all", "any"].includes(match.text))
      ) {
        refuse(match, "An indexed text search requires a static match mode.");
      }
      const text = this.#argument(
        call.arguments[1],
        this.#context.internTypeDef({ variant: "String" }),
      );
      index = { variant: "Text", site, fields: columns, filter };
      operator = {
        variant: "TextSearch",
        from: scan.edge,
        index: this.#context.addSearchIndex(source.relation.relation, index),
        text,
        mode: {
          variant:
            match && ts.isStringLiteralLike(match) && match.text === "any"
              ? "Any"
              : "All",
        },
        prefix: prefix?.kind === ts.SyntaxKind.TrueKeyword,
      };
    } else {
      if (call.arguments.length < 3 || call.arguments.length > 4) {
        refuse(call, "Nearest requires a key and target.", name);
      }
      const key = bodyOf(this.#context.checker, call.arguments[1]);
      const ret = key && singleResult(key.body);
      if (!key || !ret || key.parameters.length !== 1 || !this.#rowOnly(key)) {
        refuse(call, "An indexed vector key needs a row-only callable.", name);
      }
      const field = this.#searchColumn(ret, key.parameters[0].name, source);
      if (!field || this.#context.typeDef(field.typeId).variant !== "Vector") {
        refuse(
          ret,
          "The bootstrap vector index requires a vector column.",
          name,
        );
      }
      const options = call.arguments[3]
        ? this.#options(call.arguments[3], ["metric"])
        : new Map<string, ts.Expression>();
      const option = options.get("metric");
      if (
        option &&
        (!ts.isStringLiteralLike(option) ||
          !["cosine", "euclidean"].includes(option.text))
      ) refuse(option, "Expected a static vector metric.");
      const metric: Metric = {
        variant: option && ts.isStringLiteralLike(option) &&
            option.text === "euclidean"
          ? "Euclidean"
          : "Cosine",
      };
      const target = this.#argument(call.arguments[2], field.typeId);
      index = { variant: "Vector", site, key: field.fieldId, metric, filter };
      operator = {
        variant: "Nearest",
        from: scan.edge,
        index: this.#context.addSearchIndex(source.relation.relation, index),
        target,
      };
    }
    // Search keeps source positions for subsequent windows. Search planning
    // counts the index access separately from an unbounded collection scan.
    this.#record(call, name, "Set", true, new Set());
    let result = this.#add(scan.edge.rowType, operator, {
      ...scan,
      incremental: false,
      order: [inputOrder, rowIdentity],
    });
    for (const { fn, result: rowType } of projects) {
      result = this.#add(rowType, {
        variant: "Map",
        from: result.edge,
        function: fn,
        subKey: undefined,
      }, result);
    }
    return result;
  }

  #indexFunction(body: PlanFunction, node: ts.Node): FunctionId {
    if (
      body.effects.reads.queries.size ||
      body.effects.reads.throughParameters.size ||
      body.effects.reads.inputs.size
    ) {
      refuse(node, "The index function can read only its original row.");
    }
    return this.#dependency(body, node);
  }

  #searchColumn(
    expression: ts.Expression,
    parameter: ts.BindingName,
    source: SearchSource,
  ) {
    let field = parameterField(this.#context, expression, parameter);
    for (const projection of [...source.projections].reverse()) {
      const result = singleResult(projection.body);
      if (!field || !result || !ts.isObjectLiteralExpression(result)) return;
      const property = result.properties.find((property) =>
        ts.isPropertyAssignment(property) && nameOf(property.name) === field
      );
      if (!property || !ts.isPropertyAssignment(property)) return;
      field = parameterField(
        this.#context,
        property.initializer,
        projection.parameters[0].name,
      );
    }
    return field === undefined ? undefined : source.relation.fields.get(field);
  }

  #searchSource(
    raw: ts.Expression,
    active = new Set<ts.Expression>(),
  ): SearchSource | undefined {
    const node = unwrap(raw);
    if (active.has(node)) return;
    active.add(node);
    const relation = relationAt(this.#context, node);
    if (relation) return { relation, projections: [], filters: [] };
    const alias = initializer(this.#context, node);
    if (alias) return this.#searchSource(alias, active);
    if (
      !ts.isCallExpression(node) || !isMember(node.expression) ||
      node.arguments.length !== 1
    ) return;
    const operation = method(this.#context, node.expression);
    if (operation !== "Array.map" && operation !== "Array.filter") return;
    const body = bodyOf(this.#context.checker, node.arguments[0]);
    if (!body || body.parameters.length !== 1 || !this.#rowOnly(body)) return;
    const source = this.#searchSource(node.expression.expression, active);
    if (!source) return;
    if (operation === "Array.map") {
      return { ...source, projections: [...source.projections, body] };
    }
    // The wire index can hold one row predicate. Parameterized partitions
    // need the SEARCH-39 selector and cannot be represented by this field.
    return {
      ...source,
      filters: [...source.filters, { body, depth: source.projections.length }],
    };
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
