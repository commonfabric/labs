/** Structured SSA construction for functions shared by queries and handlers. */

import ts from "typescript";

import {
  type Body,
  bodyOf,
  memberKey,
  symbolAt,
  unwrap,
} from "../../check/symbols.ts";
import type {
  Arithmetic,
  Arm,
  Block,
  Branch,
  Comparison,
  Constant,
  ContextValue,
  EffectSummary,
  EventTarget,
  Exit,
  FieldUse,
  Function as PlanFunction,
  FunctionId,
  FunctionKind,
  Instruction,
  Literal,
  Operation,
  PolicyId,
  QueryId,
  RelationId,
  TypeDef,
  TypeId,
  ValueId,
} from "../../plan/schema.ts";
import { parameterPath } from "../bindings.ts";
import { brand } from "../declarations/source.ts";
import {
  type ExpressionLowerContext,
  fieldAt,
  LoweringError,
  refuse,
  report,
} from "./context.ts";
import { library, profile, type Shape } from "./profile.ts";
import {
  availabilityGuards,
  identityTarget,
  initializer,
  isMember,
  type Member,
  method,
  nameOf,
} from "./syntax.ts";

/** Overrides for building a function over an operator's exact input types. */
export interface FunctionOptions {
  readonly kind?: FunctionKind;
  readonly parameters?: readonly TypeId[];
  readonly result?: TypeId;
  readonly handler?: HandlerParameters;
}

/** A handler's flattened state arguments and unforgeable context parameter. */
export interface HandlerParameters {
  readonly fields: ReadonlyMap<string, HandlerParameter>;
  readonly state: ts.ParameterDeclaration | undefined;
}

/** One typed state binding at the handler's entry. */
export interface HandlerParameter {
  readonly parameter?: number;
  readonly input?: number;
  readonly field?: FieldUse;
  readonly collection?: RelationId;
  readonly writable?: boolean;
}

/** A value in the slot numbering of its defining block. */
interface Value {
  readonly frame: Frame;
  readonly id: ValueId;
  readonly type: TypeId;
}

/** The operations and explicit imports of a single structured block. */
interface Frame {
  readonly parent?: Frame;
  readonly parameters: TypeId[];
  readonly instructions: Instruction[];
  readonly arguments: ValueId[];
  readonly result?: TypeId;

  exit?: Exit;
}

/** A mutable slot or an immutable lexical binding. */
type Binding = Value | { readonly local: number; readonly type: TypeId };

/** A loop or switch destination in the source. */
interface Control {
  readonly break: Frame;
  readonly continue?: Frame;
}

/** Additional scope used by an operator-generated function. */
export interface BodyScope {
  statements(nodes: readonly ts.Statement[]): void;
  expression(node: ts.Expression, expected?: TypeId): Value;
  membership(
    node: ts.CallExpression,
    relation: RelationId,
    target: ts.Expression,
    includes: boolean,
  ): Value;
  condition(node: ts.Expression): Value;
  emit(operation: Operation, type: TypeId): Value;
  literal(literal: Literal, type?: TypeId): Value;
  slot(value: Value): ValueId;
  bind(node: ts.Expression, value: Value): void;
  bindOccurrence(node: ts.Expression, value: Value): void;
  bindComputation(node: ts.Expression, emit: () => Value): void;
  bindParameter(node: ts.BindingName, value: Value): void;
  member(value: Value, name: string, node: ts.Node): Value;
  memberRow(member: Value, handles: Value, rows: Value): Value;
  mapValues(
    array: Value,
    result: TypeId,
    map: (item: Value, index: Value) => Value,
  ): Value;
  requireIntegrity(value: Value, requirement: PolicyId): Value;
  callBody(body: Body, args: readonly Value[], result: TypeId): Value;
  compare(
    left: Value,
    right: Value,
    operator: Comparison["variant"],
    node: ts.Node,
  ): Value;
  arrayTransform(
    array: Value,
    name: string,
    callback: Body,
    result: TypeId,
  ): Value;
  arrayIndex(array: Value, index: Value, type: TypeId, absent?: boolean): Value;
  when(
    condition: Value,
    type: TypeId,
    yes: () => Value,
    no: () => Value,
  ): Value;
}

const arithmetic = new Map<ts.SyntaxKind, Arithmetic["variant"]>([
  [ts.SyntaxKind.PlusToken, "Add"],
  [ts.SyntaxKind.MinusToken, "Subtract"],
  [ts.SyntaxKind.AsteriskToken, "Multiply"],
  [ts.SyntaxKind.SlashToken, "Divide"],
  [ts.SyntaxKind.PercentToken, "Remainder"],
  [ts.SyntaxKind.AsteriskAsteriskToken, "Power"],
]);
const comparisons = new Map<ts.SyntaxKind, Comparison["variant"]>([
  [ts.SyntaxKind.EqualsEqualsEqualsToken, "Equal"],
  [ts.SyntaxKind.ExclamationEqualsEqualsToken, "NotEqual"],
  [ts.SyntaxKind.LessThanToken, "Less"],
  [ts.SyntaxKind.LessThanEqualsToken, "LessEqual"],
  [ts.SyntaxKind.GreaterThanToken, "Greater"],
  [ts.SyntaxKind.GreaterThanEqualsToken, "GreaterEqual"],
]);
const compound = new Map([
  [ts.SyntaxKind.PlusEqualsToken, ts.SyntaxKind.PlusToken],
  [ts.SyntaxKind.MinusEqualsToken, ts.SyntaxKind.MinusToken],
  [ts.SyntaxKind.AsteriskEqualsToken, ts.SyntaxKind.AsteriskToken],
  [ts.SyntaxKind.SlashEqualsToken, ts.SyntaxKind.SlashToken],
  [ts.SyntaxKind.PercentEqualsToken, ts.SyntaxKind.PercentToken],
]);

/** Gets the authored signature and rejects callable modifiers outside the IR. */
function signature(
  context: ExpressionLowerContext,
  body: Body,
  options: FunctionOptions,
) {
  const async = ts.getModifiers(body)?.find((modifier) =>
    modifier.kind === ts.SyntaxKind.AsyncKeyword
  );
  if (async) {
    refuse(async, "A function must run to completion inside one core entry.");
  }
  if ("asteriskToken" in body && body.asteriskToken) {
    refuse(body.asteriskToken, "A generator cannot suspend a core entry.");
  }
  const sig = context.checker.getSignatureFromDeclaration(body);
  if (!sig) refuse(body, "The callable has no checked signature.");
  return {
    parameters: options.parameters ??
      body.parameters.map((parameter) =>
        context.internType(context.checker.getTypeAtLocation(parameter))
      ),
    result: options.result ??
      context.internType(context.checker.getReturnTypeOfSignature(sig)),
  };
}

/** Builds a plan function with a typed source signature and explicit captures. */
export function buildFunction(
  context: ExpressionLowerContext,
  body: Body,
  options: FunctionOptions = {},
  captures: readonly { symbol: ts.Symbol; type: TypeId }[] = [],
  active = new Set<Body>(),
): PlanFunction {
  if (active.has(body)) {
    refuse(
      body,
      "Recursive helpers require a declaration-assigned function ID.",
    );
  }
  active.add(body);
  try {
    const types = signature(context, body, options);
    const builder = new Builder(
      context,
      options.kind ?? { variant: "Pure" },
      [...types.parameters, ...captures.map(({ type }) => type)],
      types.result,
      active,
      body,
    );
    builder.source(body, captures, options.handler);
    return builder.finish();
  } finally {
    active.delete(body);
  }
}

/** Builds an operator function from already typed parameters and a generated expression. */
export function buildExpression(
  context: ExpressionLowerContext,
  node: ts.Node,
  parameters: readonly TypeId[],
  result: TypeId,
  build: (scope: BodyScope, args: readonly Value[]) => Value,
): PlanFunction {
  const builder = new Builder(
    context,
    { variant: "Pure" },
    parameters,
    result,
    new Set(),
    node,
  );
  builder.result(build(builder, builder.parameters()));
  return builder.finish();
}

/** Builds blocks and effects together so callers use the same lowering rules. */
class Builder implements BodyScope {
  readonly #root: Frame;
  #frame: Frame;
  readonly #computations = new Map<ts.Expression, () => Value>();
  readonly #bindings = new Map<ts.Symbol | ts.Expression, Binding>();
  readonly #locals: TypeId[] = [];
  readonly #controls: Control[] = [];
  readonly #calls = new Set<FunctionId>();
  readonly #relations = new Set<number>();
  readonly #queries = new Set<QueryId>();
  readonly #writtenFields = new Map<string, FieldUse>();
  readonly #writesThrough = new Map<number, Set<number>>();
  readonly #createdRows = new Set<RelationId>();
  readonly #removedRows = new Set<RelationId>();
  readonly #sends = new Map<number | string, EventTarget>();
  readonly #readsInputs = new Set<number>();
  #handler?: HandlerParameters;
  readonly #stateAliases = new Map<
    ts.ParameterDeclaration,
    ts.ParameterDeclaration
  >();

  readonly #collectionAliases = new Map<
    ts.ParameterDeclaration,
    HandlerParameter
  >();
  #loopDepth = 0;
  readonly #fields = new Map<string, FieldUse>();
  readonly #through = new Map<number, Set<number>>();
  readonly #contextUses = new Map<ContextValue["variant"], ContextValue>();
  readonly #created = new Set<number>();
  readonly #active: Set<Body>;
  readonly #context: ExpressionLowerContext;
  readonly #kind: FunctionKind;
  readonly #returnType: TypeId;
  readonly #node: ts.Node;
  #origin?: ts.Node;
  #inlineReturn?: Frame;

  /** Constructs an instance for one authored or operator-generated function. */
  constructor(
    context: ExpressionLowerContext,
    kind: FunctionKind,
    parameters: readonly TypeId[],
    result: TypeId,
    active: Set<Body>,
    node: ts.Node,
  ) {
    this.#context = context;
    this.#kind = kind;
    this.#returnType = result;
    this.#active = active;
    this.#node = node;
    this.#root = this.#frame = {
      parameters: [...parameters],
      instructions: [],
      arguments: [],
    };
  }

  /** Returns the entry block's parameter slots. */
  parameters(): readonly Value[] {
    return this.#root.parameters.map((type, id) => ({
      type,
      id,
      frame: this.#root,
    }));
  }

  /** Lowers an authored function, including parameter destructuring. */
  source(
    body: Body,
    captures: readonly { symbol: ts.Symbol; type: TypeId }[],
    handler?: HandlerParameters,
  ): void {
    const args = this.parameters();
    captures.forEach(({ symbol }, index) =>
      this.#bindings.set(symbol, args[body.parameters.length + index])
    );
    this.#handler = handler;
    if (handler) {
      const event = body.parameters[0];
      if (event) this.#bindName(event.name, args[0], true);
      if (handler.state) this.#bindState(handler.state);
    } else this.#bindParameters(body, args);
    if (ts.isBlock(body.body)) {
      this.#statements(body.body.statements);
      if (!this.#frame.exit && this.#def(this.#returnType).variant !== "Unit") {
        refuse(
          body.body,
          "The function can fall through without its declared result.",
        );
      }
    } else {
      const value = this.#def(this.#returnType).variant === "Unit"
        ? (this.expression(body.body), this.literal({ variant: "Unit" }))
        : this.expression(body.body, this.#returnType);
      this.result(value);
    }
  }

  /** Completes the entry block with a typed result. */
  result(value: Value): void {
    this.#frame.exit = { variant: "Return", value: this.slot(value) };
  }

  /** Produces the function and the verifier's declared dependency summary. */
  finish(): PlanFunction {
    const effects: EffectSummary = {
      reads: {
        relations: this.#relations,
        fields: new Set(this.#fields.values()),
        throughParameters: this.#through,
        queries: this.#queries,
        inputs: this.#readsInputs,
      },
      writes: new Set(this.#writtenFields.values()),
      writesThroughParameters: this.#writesThrough,
      creates: this.#createdRows,
      createsInstances: this.#created,
      removes: this.#removedRows,
      sends: new Set(this.#sends.values()),
      effects: new Set(),
      context: new Set(this.#contextUses.values()),
    };
    return {
      kind: this.#kind,
      signature: this.#type({
        variant: "Signature",
        parameters: this.#root.parameters,
        result: this.#returnType,
      }),
      locals: this.#locals,
      body: this.#block(this.#root, { variant: "Return", value: undefined }),
      effects,
      calls: this.#calls,
      resultLabel: { variant: "Dynamic" },
    };
  }

  /** Binds a symbol or a particular source expression to an operator argument. */
  bind(node: ts.Expression, value: Value): void {
    this.#bindings.set(
      ts.isIdentifier(node)
        ? symbolAt(this.#context.checker, node) ?? node
        : node,
      value,
    );
  }

  /** Supplies the raw argument for one authored guard occurrence. */
  bindOccurrence(node: ts.Expression, value: Value): void {
    this.#bindings.set(node, value);
  }

  /** Binds a parameter pattern to the value an operator supplies. */
  bindParameter(node: ts.BindingName, value: Value): void {
    this.#bindName(node, value, false);
  }

  /** Imports a value into the current block and gives its block-relative slot. */
  slot(value: Value): ValueId {
    return this.#import(this.#frame, value).id;
  }

  /** Appends one result-producing instruction. */
  emit(operation: Operation, type: TypeId): Value {
    const frame = this.#frame;
    const id = frame.parameters.length + frame.instructions.length;
    this.#context.origins?.set(operation, this.#origin ?? this.#node);
    frame.instructions.push({ operation, result: type });
    return { frame, id, type };
  }

  /** Adds a portable typed constant. */
  literal(literal: Literal, type = this.#literalType(literal)): Value {
    return this.emit({
      variant: "Constant",
      constant: this.#context.internConstant({
        variant: "Value",
        ty: type,
        value: literal,
      }),
    }, type);
  }

  /** Reads a statically named member using the receiver's declared layout. */
  member(value: Value, name: string, node: ts.Node): Value {
    const base = this.#def(value.type);
    if (name === "size" && base.variant === "Set") {
      return this.#numberFromInt(
        this.emit({ variant: "SetSize", set: this.slot(value) }, this.#int()),
      );
    }
    if (base.variant === "Union") {
      const result = this.#authored(node);
      return this.#switch(
        value,
        result,
        new Map([...base.cases].map(([tag, payload]) => [tag, () => {
          if (!fieldAt(this.#context, payload, name)) {
            return this.#fault("Missing union field.");
          }
          const item = this.emit({
            variant: "UnionGet",
            union: this.slot(value),
            tag,
          }, payload);
          const field = this.member(item, name, node);
          return this.#coerce(node, field, result);
        }])),
      )!;
    }
    if (name === "length" && base.variant === "Array") {
      const length = this.emit(
        { variant: "ArrayLen", array: this.slot(value) },
        this.#int(),
      );
      return this.emit({
        variant: "Convert",
        from: { variant: "Int" },
        to: { variant: "Number" },
        loss: { variant: "Round", rounding: { variant: "HalfEven" } },
        value: this.slot(length),
      }, this.#number());
    }
    if (name === "length" && base.variant === "String") {
      return this.#lib(profile.stringLength, [value], this.#number());
    }
    const row = base.variant === "Reference" && base.kind.variant === "RowRef"
      ? base.kind.rowType
      : value.type;
    const field = fieldAt(this.#context, row, name);
    if (!field || !["Record", "Row", "Reference"].includes(base.variant)) {
      refuse(node, `The receiver has no encoded field \`${name}\`.`, name);
    }
    const layout = this.#def(row);
    if (layout.variant !== "Record" && layout.variant !== "Row") {
      refuse(node, "The receiver has no record or row layout.", name);
    }
    const declared = layout.fields.get(field.fieldId);
    if (!declared || declared.ty !== field.typeId) {
      refuse(node, "The field binding disagrees with the plan type.", name);
    }
    const type = declared.optional
      ? this.#optional(field.typeId)
      : field.typeId;
    if (base.variant === "Record") {
      const read = this.emit({
        variant: "RecordGet",
        record: this.slot(value),
        field: field.fieldId,
      }, type);
      return declared.requiresIntegrity === undefined
        ? read
        : this.requireIntegrity(read, declared.requiresIntegrity);
    }
    if (
      base.variant === "Row" || value.frame !== this.#root ||
      value.id >= this.#root.parameters.length || this.#loopDepth ||
      (this.#kind.variant === "Pure" &&
        this.#context.relationsForType?.(row).length === 1)
    ) {
      if (base.variant !== "Row") {
        if (
          value.frame === this.#root && value.id < this.#root.parameters.length
        ) {
          this.#referenceEffect(this.#through, value.id, field.fieldId);
        }
        // A loop can join a computed reference with an item parameter of
        // the same type. RowResolve preserves that parameter's read contract.
        if (this.#loopDepth && this.#kind.variant === "Pure") {
          for (const [id, type] of this.#root.parameters.entries()) {
            if (type === value.type) {
              this.#referenceEffect(this.#through, id, field.fieldId);
            }
          }
        }
        value = this.#pointRead(value, row, node);
      }
      for (const { relation } of this.#context.relationsForType?.(row) ?? []) {
        this.#relations.add(relation);
        this.#fields.set(`${relation}:${field.fieldId}`, {
          relation,
          field: field.fieldId,
        });
      }
    } else {
      const fields = this.#through.get(value.id) ?? new Set();
      fields.add(field.fieldId);
      this.#through.set(value.id, fields);
    }
    const read = this.emit({
      variant: "RowGet",
      row: this.slot(value),
      field: field.fieldId,
    }, type);
    return declared.requiresIntegrity === undefined
      ? read
      : this.requireIntegrity(read, declared.requiresIntegrity);
  }

  /** Matches a projected interface row without replacing the item identity. */
  memberRow(member: Value, handles: Value, rows: Value): Value {
    const index = this.#local(
      this.#int(),
      this.literal({ variant: "Int", value: -1n }),
    );
    this.#iterate(handles, member.type, (handle, position, loop) => {
      this.#if(
        this.compare(member, handle, "Equal", this.#node),
        undefined,
        () => {
          this.#store(index, position);
          this.#leave(loop, "Leave");
        },
        () => {},
      );
    });
    return this.arrayIndex(
      rows,
      this.#load(index),
      this.#arrayElement(rows.type, this.#node),
    );
  }

  /** Projects an array through a generated expression. */
  mapValues(
    array: Value,
    result: TypeId,
    map: (item: Value, index: Value) => Value,
  ): Value {
    const output = this.emit({ variant: "ArrayNew", elements: [] }, result);
    this.#iterate(
      array,
      this.#arrayElement(array.type, this.#node),
      (item, index) => {
        this.#push(output, map(item, index));
      },
    );
    return output;
  }

  /** Refuses a read whose label lacks the integrity required by its type. */
  requireIntegrity(value: Value, requirement: PolicyId): Value {
    // RULING-PENDING(LABEL-92)
    const meets = this.emit({
      variant: "LabelMeets",
      value: this.slot(value),
      requirement,
    }, this.#bool());
    return this.emit({
      variant: "RequireIntegrity",
      value: this.slot(value),
      meets: this.slot(meets),
    }, value.type);
  }

  /** Emits a core array read with explicit bounds semantics. */
  arrayIndex(array: Value, index: Value, type: TypeId, absent = false): Value {
    return this.emit({
      variant: "ArrayGet",
      array: this.slot(array),
      index: this.slot(index),
      outOfRange: { variant: absent ? "Absent" : "Fault" },
    }, type);
  }

  /** Builds two value-producing arms with a shared result type. */
  when(
    condition: Value,
    type: TypeId,
    yes: () => Value,
    no: () => Value,
  ): Value {
    return this.#if(condition, type, yes, no)!;
  }

  /** Invokes a statically resolved helper with typed lexical captures. */
  callBody(body: Body, args: readonly Value[], result: TypeId): Value {
    const captures = this.#captures(body);
    const functionBody = buildFunction(
      this.#context,
      body,
      {
        kind: this.#kind,
        parameters: args.map(({ type }) => type),
        result,
      },
      captures,
      this.#active,
    );
    const id = this.#context.addFunction(functionBody);
    const values = [...args, ...captures.map(({ value }) => value)];
    const effects = functionBody.effects;
    for (
      const parameter of new Set([
        ...effects.reads.throughParameters.keys(),
        ...effects.writesThroughParameters.keys(),
      ])
    ) {
      const value = values[parameter];
      if (
        value.frame === this.#root && value.id < this.#root.parameters.length
      ) continue;
      const type = this.#def(value.type);
      if (type.variant === "Reference" && type.kind.variant === "RowRef") {
        values[parameter] = this.#pointRead(value, type.kind.rowType, body);
      }
    }
    this.#cover(id, effects, values);
    return this.emit({
      variant: "Call",
      function: id,
      arguments: values.map((value) => this.slot(value)),
    }, result);
  }

  /** Keeps a derived operation in its original control-flow arm. */
  bindComputation(node: ts.Expression, emit: () => Value): void {
    this.#computations.set(node, emit);
  }

  /** Lowers an expression with an optional plan type supplied by its consumer. */
  expression(original: ts.Expression, expected?: TypeId): Value {
    const prior = this.#origin;
    this.#origin = original;
    try {
      const node = ts.isNonNullExpression(original)
        ? original
        : unwrap(original);
      const key = ts.isIdentifier(node)
        ? symbolAt(this.#context.checker, node) ?? node
        : node;
      const known = this.#bindings.get(node) ?? this.#bindings.get(key);
      let value: Value;
      if (known) {
        value = this.#load(known);
        const natural = this.#def(value.type);
        const narrowed = this.#context.checker.getTypeAtLocation(node);
        if (
          natural.variant === "Optional" && expected !== value.type &&
          (expected === natural.value ||
            !this.#context.checker.isTypeAssignableTo(
              this.#context.checker.getUndefinedType(),
              narrowed,
            ))
        ) {
          value = this.#requirePresent(value, natural.value);
        }
      } else {
        value = this.#computations.get(node)?.() ??
          this.#expression(node, expected);
      }
      return expected === undefined
        ? value
        : this.#coerce(node, value, expected);
    } finally {
      this.#origin = prior;
    }
  }

  /** Evaluates an authored expression with JavaScript truthiness. */
  condition(node: ts.Expression): Value {
    return this.#truth(this.expression(node), node);
  }

  /** Compares two core values, preserving optional absence and reference identity. */
  compare(
    left: Value,
    right: Value,
    op: Comparison["variant"],
    node: ts.Node,
  ): Value {
    const l = this.#def(left.type);
    const r = this.#def(right.type);
    if (l.variant === "Optional" || r.variant === "Optional") {
      if (op !== "Equal" && op !== "NotEqual") {
        refuse(node, "An optional comparison must test equality.");
      }
      const equality = this.#optionalEqual(left, right, node);
      return op === "Equal" ? equality : this.#not(equality);
    }
    if (left.type !== right.type) {
      if (
        l.variant === "Unit" || r.variant === "Unit" ||
        l.variant === "FunctionLocal" || r.variant === "FunctionLocal"
      ) {
        return this.literal({ variant: "Bool", value: op === "NotEqual" });
      }
      refuse(node, "The verifier requires matching comparison types.");
    }
    if (
      l.variant === "Int" || l.variant === "Number" || l.variant === "Decimal"
    ) {
      const variant = l.variant === "Int"
        ? "IntCompare"
        : l.variant === "Number"
        ? "NumberCompare"
        : "DecimalCompare";
      return this.emit({
        variant,
        op: { variant: op },
        left: this.slot(left),
        right: this.slot(right),
      }, this.#bool());
    }
    if (l.variant === "String") {
      const less = () =>
        this.#lib(profile.stringLess, [left, right], this.#bool());
      const greater = () =>
        this.#lib(profile.stringGreater, [left, right], this.#bool());
      if (op === "Less") return less();
      if (op === "Greater") return greater();
      if (op === "LessEqual") return this.#not(greater());
      if (op === "GreaterEqual") return this.#not(less());
      const differs = this.#if(
        less(),
        this.#bool(),
        () => this.literal({ variant: "Bool", value: true }),
        greater,
      )!;
      return op === "Equal" ? this.#not(differs) : differs;
    }
    if (op !== "Equal" && op !== "NotEqual") {
      refuse(node, `Ordering is undefined for \`${l.variant}\`.`);
    }
    if (l.variant === "Unit" || l.variant === "FunctionLocal") {
      return this.literal({ variant: "Bool", value: op === "Equal" });
    }
    if (
      l.variant === "Principal" || l.variant === "Date" || l.variant === "Time"
    ) {
      // These scalar types have the same equality as a local set key.
      const set = this.emit(
        { variant: "SetNew", values: [this.slot(left)] },
        this.#type({ variant: "Set", element: left.type }),
      );
      const equal = this.emit({
        variant: "SetHas",
        set: this.slot(set),
        value: this.slot(right),
      }, this.#bool());
      return op === "Equal" ? equal : this.#not(equal);
    }
    const variant = l.variant === "Bool"
      ? "BoolEq"
      : l.variant === "Enum"
      ? "EnumEq"
      : l.variant === "Reference"
      ? "RefEq"
      : undefined;
    if (!variant) {
      refuse(
        node,
        `The profile has no equality instruction for \`${l.variant}\`.`,
      );
    }
    const equal = this.emit({
      variant,
      left: this.slot(left),
      right: this.slot(right),
    }, this.#bool());
    return op === "Equal" ? equal : this.#not(equal);
  }

  /** Lowers array callbacks with a verifier-typed loop and native short circuit. */
  arrayTransform(
    array: Value,
    name: string,
    callback: Body,
    result: TypeId,
  ): Value {
    const source = this.#def(array.type);
    if (source.variant !== "Array") {
      refuse(callback, "Array callback requires an array receiver.", name);
    }
    const mode = name === "findIndex" || name === "some" || name === "every" ||
      (name === "find" || name === "findLast");
    const defaultValue = name === "findIndex"
      ? this.literal({ variant: "Number", value: -1 })
      : (name === "find" || name === "findLast")
      ? this.#none(result)
      : mode
      ? this.literal({ variant: "Bool", value: name === "every" })
      : this.emit({ variant: "ArrayNew", elements: [] }, result);
    const local = this.#local(defaultValue.type, defaultValue);
    this.#iterate(
      array,
      source.element,
      (item, index, control) => {
        const args = [item, this.#numberFromInt(index), array].slice(
          0,
          callback.parameters.length,
        );
        const desired = name === "map"
          ? this.#arrayElement(result, callback)
          : name === "flatMap"
          ? result
          : this.#bool();
        const computed = this.#inline(callback, args, desired);
        if (name === "map") {
          this.#push(this.#load(local), computed);
        } else if (name === "flatMap") {
          this.#iterate(
            computed,
            this.#arrayElement(result, callback),
            (entry) => this.#push(this.#load(local), entry),
          );
        } else {
          const condition = name === "every" ? this.#not(computed) : computed;
          this.#if(condition, undefined, () => {
            if (name === "filter") this.#push(this.#load(local), item);
            else {
              this.#store(
                local,
                (name === "find" || name === "findLast")
                  ? this.#coerce(callback, item, result)
                  : name === "findIndex"
                  ? this.#numberFromInt(index)
                  : this.literal({ variant: "Bool", value: name === "some" }),
              );
              this.#leave(control, "Leave");
            }
          }, () => {});
        }
      },
      false,
      name === "findLast",
    );
    return this.#load(local);
  }

  #expression(node: ts.Expression, expected?: TypeId): Value {
    if (
      ts.isNewExpression(node) && ts.isIdentifier(node.expression) &&
      this.#context.symbols.librarySymbol(
        symbolAt(this.#context.checker, node.expression),
      )
    ) {
      const checker = this.#context.checker;
      const args = checker.getTypeArguments(
        checker.getTypeAtLocation(node) as ts.TypeReference,
      );
      const values = node.arguments ?? [];
      if (
        node.expression.text === "Map" && args.length === 2 && !values.length
      ) {
        const [key, value] = args.map((type) => this.#context.internType(type));
        return this.emit(
          { variant: "MapNew", entries: [] },
          this.#type({ variant: "Map", key, value }),
        );
      }
      if (
        node.expression.text === "Set" && args.length === 1 &&
        values.length <= 1
      ) {
        const element = this.#context.internType(args[0]);
        const set = this.emit(
          { variant: "SetNew", values: [] },
          this.#type({ variant: "Set", element }),
        );
        if (values.length) {
          this.#iterate(
            this.expression(values[0], this.#arrayType(element)),
            element,
            (item) => {
              this.emit({
                variant: "SetAdd",
                set: this.slot(set),
                value: this.slot(item),
              }, set.type);
            },
          );
        }
        return set;
      }
    }
    const context = this.#contextValue(node);
    if (context) return context;
    const state = this.#stateField(node);
    if (state) return this.#readState(state, node);
    if (ts.isIdentifier(node)) {
      if (this.#undefined(node)) return this.#undefinedValue(expected);
      const pattern = this.#context.resolvePattern?.(node);
      if (pattern) {
        return this.emit(
          { variant: "PatternRef", subPlan: pattern.subPlan },
          pattern.type,
        );
      }
      const initial = initializer(this.#context, node);
      if (initial && !ts.isFunctionLike(unwrap(initial))) {
        const result = this.expression(initial);
        const type = this.#def(result.type);
        const checked = this.#context.checker.getTypeAtLocation(node);
        if (
          type.variant === "Optional" && !checked.isUnion() &&
          !(checked.flags & ts.TypeFlags.Undefined)
        ) return this.#requirePresent(result, type.value);
        return this.#coerce(node, result, expected ?? result.type);
      }
      refuse(node, `No value binding for \`${node.text}\`.`, node.text);
    }
    if (
      node.kind === ts.SyntaxKind.TrueKeyword ||
      node.kind === ts.SyntaxKind.FalseKeyword
    ) {
      return this.literal({
        variant: "Bool",
        value: node.kind === ts.SyntaxKind.TrueKeyword,
      });
    }
    if (node.kind === ts.SyntaxKind.NullKeyword) {
      return this.emit(
        { variant: "Null" },
        this.#type({ variant: "FunctionLocal", ty: { variant: "Null" } }),
      );
    }
    if (ts.isNumericLiteral(node)) {
      return this.literal({ variant: "Number", value: Number(node.text) });
    }
    if (ts.isBigIntLiteral(node)) {
      return this.#bigint(node, BigInt(node.text.slice(0, -1)));
    }
    if (ts.isStringLiteralLike(node)) return this.#string(node.text, expected);
    if (ts.isTemplateExpression(node)) {
      let result = this.#string(node.head.text);
      for (const { expression, literal } of node.templateSpans) {
        result = this.#lib(profile.stringConcat, [
          result,
          this.#stringify(this.expression(expression), expression),
          this.#string(literal.text),
        ], this.#text());
      }
      return result;
    }
    if (ts.isArrayLiteralExpression(node)) {
      const type = expected === undefined ? undefined : this.#def(expected);
      return this.#array(
        node,
        type?.variant === "Optional"
          ? type.value
          : expected ?? this.#authored(node),
      );
    }
    if (ts.isObjectLiteralExpression(node)) {
      return this.#record(node, expected ?? this.#authored(node));
    }
    if (isMember(node)) return this.#access(node, expected);
    if (ts.isCallExpression(node)) return this.#callExpression(node, expected);
    if (ts.isBinaryExpression(node)) return this.#binary(node, expected);
    if (ts.isConditionalExpression(node)) {
      const result = expected ?? this.#authored(node);
      return this.#if(
        this.#truth(this.expression(node.condition), node.condition),
        result,
        () => this.expression(node.whenTrue, result),
        () => this.expression(node.whenFalse, result),
      )!;
    }
    if (ts.isPrefixUnaryExpression(node) || ts.isPostfixUnaryExpression(node)) {
      return this.#unary(node);
    }
    if (ts.isTypeOfExpression(node)) {
      return this.#typeof(this.expression(node.expression), node);
    }
    if (ts.isVoidExpression(node)) {
      this.expression(node.expression);
      return this.#undefinedValue(expected);
    }
    if (ts.isNonNullExpression(node)) {
      return this.#requirePresent(
        this.expression(node.expression),
        expected ?? this.#authored(node),
      );
    }
    refuse(node, "This expression has no compiled-row operation.");
  }

  /** Returns the live reference or absence, preserving the caller's missing-row branch. */
  membership(
    node: ts.CallExpression,
    relation: RelationId,
    target: ts.Expression,
    includes: boolean,
  ): Value {
    const reference = this.expression(target);
    this.#relations.add(relation);
    this.#recordPoint(node, includes ? "includes" : "find");
    const found = this.emit({
      variant: "RowResolve",
      relation,
      row: this.slot(reference),
    }, this.#optional(reference.type));
    return includes ? this.#present(found) : found;
  }

  #pointRead(reference: Value, row: TypeId, node: ts.Node): Value {
    const targets = this.#context.relationsForType?.(row) ?? [];
    if (targets.length !== 1) {
      refuse(
        node,
        "An indirect reference read needs one statically determined relation.",
      );
    }
    const { relation, scope } = targets[0];
    if (scope === "User" || scope === "Session") {
      refuse(node, "A scoped point read needs a declaration-supplied binding.");
    }
    this.#relations.add(relation);
    this.#recordPoint(node, "row-member");
    return this.#resolveRow(reference, relation);
  }

  #recordPoint(node: ts.Node, kind: string): void {
    const site = this.#context.resolveSiteId(node, kind);
    this.#context.recordCollectionRead(site, { variant: "Point" });
    this.#context.recordWork(site, {
      rowsReturned: true,
      changesSinceRead: false,
      relationsScanned: new Set(),
      referenceHops: 1,
      otherSpaces: 0,
      firstResultRoundTrips: 1,
    });
  }

  /** Checks live membership before using a reference from a computed value. */
  #resolveRow(value: Value, relation: RelationId): Value {
    this.#relations.add(relation);
    return this.emit(
      { variant: "RowResolve", relation, row: this.slot(value) },
      value.type,
    );
  }

  #type(definition: TypeDef): TypeId {
    return this.#context.internTypeDef(definition);
  }
  #def(type: TypeId): TypeDef {
    return this.#context.typeDef(type);
  }
  #bool(): TypeId {
    return this.#type({ variant: "Bool" });
  }
  #number(): TypeId {
    return this.#type({ variant: "Number" });
  }
  #int(): TypeId {
    return this.#type({ variant: "Int" });
  }
  #unit(): TypeId {
    return this.#type({ variant: "Unit" });
  }
  #text(): TypeId {
    return this.#type({ variant: "String" });
  }
  #optional(value: TypeId): TypeId {
    return this.#type({ variant: "Optional", value });
  }
  #arrayType(element: TypeId): TypeId {
    return this.#type({ variant: "Array", element });
  }
  #authored(node: ts.Node): TypeId {
    return this.#context.internType(
      this.#context.checker.getTypeAtLocation(node),
    );
  }

  #literalType(value: Literal): TypeId {
    switch (value.variant) {
      case "Bool":
      case "Number":
      case "String":
      case "Int":
      case "Unit":
        return this.#type({ variant: value.variant });
      default:
        return refuse(
          this.#node,
          "A composite literal requires its exact plan type.",
        );
    }
  }

  #string(value: string, expected?: TypeId): Value {
    const definition = expected === undefined ? undefined : this.#def(expected);
    if (definition?.variant === "Enum") {
      for (const [tag, text] of definition.cases) {
        if (value === text) {
          return this.literal({ variant: "Enum", tag }, expected);
        }
      }
    }
    if (definition?.variant === "Optional") {
      return this.#string(value, definition.value);
    }
    return this.literal({ variant: "String", value });
  }

  #bigint(node: ts.Node, value: bigint): Value {
    if (BigInt.asIntN(64, value) !== value) {
      refuse(node, "An Int literal must fit in signed 64 bits.");
    }
    return this.literal({ variant: "Int", value });
  }

  #numberFromInt(value: Value): Value {
    return this.emit({
      variant: "Convert",
      from: { variant: "Int" },
      to: { variant: "Number" },
      loss: { variant: "Round", rounding: { variant: "HalfEven" } },
      value: this.slot(value),
    }, this.#number());
  }

  #arrayElement(type: TypeId, node: ts.Node): TypeId {
    const definition = this.#def(type);
    if (definition.variant !== "Array") {
      refuse(node, "The plan type must be an array.");
    }
    return definition.element;
  }

  #undefined(node: ts.Expression): boolean {
    return ts.isIdentifier(node) && node.text === "undefined" &&
      !symbolAt(this.#context.checker, node)?.valueDeclaration;
  }

  #undefinedValue(expected?: TypeId): Value {
    return expected !== undefined && this.#def(expected).variant === "Optional"
      ? this.#none(expected)
      : this.literal({ variant: "Unit" });
  }

  #none(type: TypeId): Value {
    return this.emit({ variant: "OptionalNone" }, type);
  }
  #present(value: Value): Value {
    return this.emit(
      { variant: "OptionalIsSome", value: this.slot(value) },
      this.#bool(),
    );
  }
  #get(value: Value, type: TypeId): Value {
    return this.emit({ variant: "OptionalGet", value: this.slot(value) }, type);
  }
  #not(value: Value): Value {
    return this.emit({ variant: "Not", value: this.slot(value) }, this.#bool());
  }

  #coerce(node: ts.Node, value: Value, expected: TypeId): Value {
    if (value.type === expected) return value;
    const type = this.#def(expected);
    const source = this.#def(value.type);
    if (source.variant === "String" && type.variant === "Enum") {
      const keys = [...type.cases.values()];
      const select = (i: number): Value | void =>
        i === keys.length ? this.#fault("Unknown discriminant.") : this.#if(
          this.compare(value, this.#string(keys[i]), "Equal", node),
          expected,
          () => this.#string(keys[i], expected),
          () => select(i + 1),
        );
      return select(0)!;
    }
    if (
      source.variant === "Enum" &&
      (type.variant === "Enum" || type.variant === "String")
    ) {
      const entries = [...source.cases];
      return this.#switch(
        value,
        expected,
        new Map(
          entries.map(([id, key]) => [id, () => this.#string(key, expected)]),
        ),
      )!;
    }
    if (source.variant === "Optional" && source.value === expected) {
      return this.#requirePresent(value, expected);
    }
    if (
      source.variant === "Reference" && source.kind.variant === "Collection" &&
      type.variant === "Array"
    ) {
      const row = source.kind.rowType;
      for (const rel of this.#context.relationsForType?.(row) ?? []) {
        this.#relations.add(rel.relation);
      }
      return this.emit({
        variant: "CollectionRead",
        collection: this.slot(value),
      }, expected);
    }
    if (type.variant === "Optional") {
      if (this.#def(value.type).variant === "Unit") return this.#none(expected);
      return this.emit({
        variant: "OptionalSome",
        value: this.slot(this.#coerce(node, value, type.value)),
      }, expected);
    }
    if (type.variant === "Union") {
      for (const [tag, payload] of type.cases) {
        if (payload === value.type) {
          return this.emit({
            variant: "UnionNew",
            tag,
            value: this.slot(value),
          }, expected);
        }
      }
    }
    refuse(
      node,
      `Cannot use \`${
        this.#def(value.type).variant
      }\` where \`${type.variant}\` is required.`,
    );
  }

  #requirePresent(value: Value, result: TypeId): Value {
    if (value.type === result) return value;
    const type = this.#def(value.type);
    if (type.variant !== "Optional" || type.value !== result) {
      refuse(
        this.#node,
        "This value cannot be narrowed to the required payload.",
      );
    }
    return this.#if(
      this.#present(value),
      result,
      () => this.#get(value, result),
      () => this.#fault("Expected a present value."),
    )!;
  }

  #optionalEqual(left: Value, right: Value, node: ts.Node): Value {
    const type = this.#def(left.type);
    if (type.variant !== "Optional") {
      return this.#optionalEqual(right, left, node);
    }
    const rightType = this.#def(right.type);
    if (rightType.variant === "Unit") return this.#not(this.#present(left));
    return this.#if(
      this.#present(left),
      this.#bool(),
      () => this.compare(this.#get(left, type.value), right, "Equal", node),
      () =>
        rightType.variant === "Optional"
          ? this.#not(this.#present(right))
          : this.literal({ variant: "Bool", value: false }),
    )!;
  }

  #truth(value: Value, node: ts.Node): Value {
    const type = this.#def(value.type);
    switch (type.variant) {
      case "Bool":
        return value;
      case "Number": {
        const nan = this.#lib(46, [value], this.#bool());
        return this.#if(
          nan,
          this.#bool(),
          () => this.literal({ variant: "Bool", value: false }),
          () =>
            this.compare(
              value,
              this.literal({ variant: "Number", value: 0 }),
              "NotEqual",
              node,
            ),
        )!;
      }
      case "Int":
        return this.compare(
          value,
          this.literal({ variant: "Int", value: 0n }),
          "NotEqual",
          node,
        );
      case "String":
        return this.compare(value, this.#string(""), "NotEqual", node);
      case "Optional":
        return this.#if(
          this.#present(value),
          this.#bool(),
          () => this.#truth(this.#get(value, type.value), node),
          () => this.literal({ variant: "Bool", value: false }),
        )!;
      case "Unit":
      case "FunctionLocal":
        return this.literal({ variant: "Bool", value: false });
      case "Reference":
      case "Array":
      case "Record":
      case "Row":
      case "Set":
      case "Map":
        return this.literal({ variant: "Bool", value: true });
      default:
        return refuse(
          node,
          `Truth testing has no lowering for \`${type.variant}\`.`,
        );
    }
  }

  #typeof(value: Value, node: ts.Node): Value {
    const type = this.#def(value.type);
    if (type.variant === "Optional") {
      return this.#if(
        this.#present(value),
        this.#text(),
        () => this.#typeof(this.#get(value, type.value), node),
        () => this.#string("undefined"),
      )!;
    }
    switch (type.variant) {
      case "Unit":
        return this.#string("undefined");
      case "Bool":
        return this.#string("boolean");
      case "Number":
      case "Time":
      case "Date":
        return this.#string("number");
      case "Int":
        return this.#string("bigint");
      case "String":
      case "Enum":
      case "Principal":
        return this.#string("string");
      case "FunctionLocal":
      case "Array":
      case "Row":
      case "Reference":
      case "Record":
      case "Map":
      case "Set":
        return this.#string("object");
      default:
        return refuse(
          node,
          `No authored typeof representation for \`${type.variant}\`.`,
        );
    }
  }

  #stringify(value: Value, node: ts.Node): Value {
    switch (this.#def(value.type).variant) {
      case "String":
        return value;
      case "Number":
        return this.#lib(profile.numberToString, [value], this.#text());
      case "Int":
        return this.#lib(profile.intToString, [value], this.#text());
      case "Bool":
        return this.#if(
          value,
          this.#text(),
          () => this.#string("true"),
          () => this.#string("false"),
        )!;
      case "Unit":
        return this.#string("undefined");
      case "FunctionLocal":
        return this.#string("null");
      default:
        return refuse(node, "This value has no portable string conversion.");
    }
  }

  #array(node: ts.ArrayLiteralExpression, type: TypeId): Value {
    const element = this.#arrayElement(type, node);
    const arrays: Value[] = [];
    let elements: ValueId[] = [];
    const flush = () => {
      if (elements.length) {
        arrays.push(this.emit({ variant: "ArrayNew", elements }, type));
        elements = [];
      }
    };
    for (const item of node.elements) {
      if (ts.isSpreadElement(item)) {
        flush();
        arrays.push(this.expression(item.expression, type));
      } else {
        elements.push(this.slot(this.expression(item, element)));
      }
    }
    if (!arrays.length) {
      return this.emit({ variant: "ArrayNew", elements }, type);
    }
    flush();
    return this.emit({
      variant: "ArrayConcat",
      arrays: arrays.map((array) => this.slot(array)),
    }, type);
  }

  #record(
    node: ts.ObjectLiteralExpression,
    type: TypeId,
    statement = false,
  ): Value {
    const layout = this.#def(type);
    if (layout.variant === "Union") {
      const payload = this.#authored(node);
      if (this.#def(payload).variant === "Union") {
        refuse(node, "A record must select one union case.");
      }
      return this.#coerce(node, this.#record(node, payload), type);
    }
    if (layout.variant === "Optional") {
      return this.#coerce(node, this.#record(node, layout.value), type);
    }
    if (layout.variant !== "Record" && layout.variant !== "Row") {
      refuse(node, "Expected a record layout.");
    }
    const entries = new Map<number, Value>();
    for (const property of node.properties) {
      if (ts.isSpreadAssignment(property)) {
        const source = this.expression(property.expression);
        for (
          const symbol of this.#context.checker.getPropertiesOfType(
            this.#context.checker.getTypeAtLocation(property.expression),
          )
        ) {
          const field = fieldAt(this.#context, type, symbol.name);
          if (field) {
            entries.set(
              field.fieldId,
              this.member(source, symbol.name, property),
            );
          }
        }
        continue;
      }
      if (
        !ts.isPropertyAssignment(property) &&
        !ts.isShorthandPropertyAssignment(property)
      ) {
        refuse(property, "A record property must supply a data value.");
      }
      const name = nameOf(property.name);
      const field = name === undefined
        ? undefined
        : fieldAt(this.#context, type, name);
      const declared = field && layout.fields.get(field.fieldId);
      if (!field || !declared) {
        refuse(property, "The property needs a statically known plan field.");
      }
      const expected = declared.optional
        ? this.#optional(declared.ty)
        : declared.ty;
      const value = ts.isShorthandPropertyAssignment(property)
        ? this.#shorthand(property, expected)
        : this.expression(property.initializer, expected);
      entries.set(field.fieldId, value);
    }
    if (statement) {
      const issuer = fieldAt(this.#context, type, "issuer");
      if (!issuer || entries.has(issuer.fieldId)) {
        refuse(node, "A statement issuer must come from the event context.");
      }
      const value = { variant: "Principal" } as const;
      this.#contextUses.set(value.variant, value);
      entries.set(
        issuer.fieldId,
        this.emit({ variant: "Context", value }, issuer.typeId),
      );
    }
    for (const [id, field] of layout.fields) {
      const value = entries.get(id);
      if (!value && !field.optional) {
        refuse(node, `Record field ${id} has no value.`);
      }
      if (
        value && value.type !== field.ty &&
        (!field.optional || value.type !== this.#optional(field.ty))
      ) refuse(node, `Record field ${id} has an incompatible value.`);
    }
    return this.emit({
      variant: "RecordNew",
      fields: [...entries].map(([field, value]) => ({
        field,
        value: this.slot(value),
      })),
    }, type);
  }

  #shorthand(
    property: ts.ShorthandPropertyAssignment,
    expected: TypeId,
  ): Value {
    const symbol = this.#context.checker.getShorthandAssignmentValueSymbol(
      property,
    );
    const binding = symbol && this.#bindings.get(symbol);
    if (!binding) return this.expression(property.name, expected);
    const value = this.#load(binding);
    const type = this.#def(value.type);
    return type.variant === "Optional" && type.value === expected
      ? this.#requirePresent(value, expected)
      : this.#coerce(property, value, expected);
  }

  #access(node: Member, expected?: TypeId): Value {
    const direct = this.#contextValue(node);
    if (direct) return direct;
    if (ts.isOptionalChain(node)) {
      return this.#chain(node, expected ?? this.#authored(node));
    }
    let receiver = this.expression(node.expression);
    const base = this.#def(receiver.type);
    if (base.variant === "Optional") {
      receiver = this.#requirePresent(receiver, base.value);
    }
    const value = this.#readMember(node, receiver);
    const type = this.#def(value.type);
    if (
      type.variant === "Optional" && expected !== value.type &&
      (expected === type.value || (ts.isPropertyAccessExpression(node) &&
        !this.#context.checker.getTypeAtLocation(node).isUnion()))
    ) {
      return this.#requirePresent(value, type.value);
    }
    return value;
  }

  #readMember(node: Member, receiver: Value): Value {
    const type = this.#def(receiver.type);
    if (
      ts.isElementAccessExpression(node) &&
      (type.variant === "Array" || type.variant === "String")
    ) {
      const index = this.expression(node.argumentExpression, this.#number());
      return type.variant === "Array"
        ? this.arrayIndex(receiver, index, this.#optional(type.element), true)
        : this.#lib(
          profile.stringIndex,
          [receiver, index],
          this.#optional(this.#text()),
        );
    }
    const name = memberKey(node, this.#context.checker);
    if (name === undefined) {
      refuse(node, "A record field requires a static key.");
    }
    return this.member(receiver, name, node);
  }

  #chain(node: Member | ts.CallExpression, result: TypeId): Value {
    const links: (Member | ts.CallExpression)[] = [];
    let base: ts.Expression = node;
    while (
      (isMember(base) || ts.isCallExpression(base)) && ts.isOptionalChain(base)
    ) {
      links.unshift(base);
      base = base.expression;
    }
    const visit = (index: number, value: Value): Value => {
      const link = links[index];
      if (!link) return this.#coerce(node, value, result);
      const type = this.#def(value.type);
      const advance = (receiver: Value): Value => {
        const next = links[index + 1];
        if (
          isMember(link) && next && ts.isCallExpression(next) &&
          !next.questionDotToken
        ) {
          return visit(index + 2, this.#methodCall(next, link, receiver));
        }
        if (ts.isCallExpression(link)) {
          refuse(link, "An optional call needs a statically resolved method.");
        }
        return visit(index + 1, this.#readMember(link, receiver));
      };
      if (!link.questionDotToken) return advance(value);
      if (type.variant !== "Optional") return advance(value);
      if (this.#def(result).variant !== "Optional") {
        refuse(node, "An optional chain requires an optional result.");
      }
      return this.#if(
        this.#present(value),
        result,
        () => advance(this.#get(value, type.value)),
        () => this.#none(result),
      )!;
    };
    return visit(0, this.expression(base));
  }

  #binary(node: ts.BinaryExpression, expected?: TypeId): Value {
    const token = node.operatorToken.kind;
    const update = compound.get(token);
    if (token === ts.SyntaxKind.EqualsToken || update !== undefined) {
      const target = this.#writeTarget(node.left);
      const prior = update === undefined ? undefined : target.read();
      const right = this.expression(
        node.right,
        token === ts.SyntaxKind.EqualsToken ? target.type : undefined,
      );
      const value = prior
        ? this.#arithmetic(prior, right, update!, node)
        : right;
      target.write(value);
      return value;
    }
    if (token === ts.SyntaxKind.QuestionQuestionToken) {
      const left = this.expression(node.left);
      const type = this.#def(left.type);
      if (type.variant === "Unit" || type.variant === "FunctionLocal") {
        return this.expression(node.right, expected);
      }
      if (type.variant !== "Optional") return left;
      const result = expected ?? this.#authored(node);
      return this.#if(
        this.#present(left),
        result,
        () => this.#coerce(node, this.#get(left, type.value), result),
        () => this.expression(node.right, result),
      )!;
    }
    if (
      token === ts.SyntaxKind.AmpersandAmpersandToken ||
      token === ts.SyntaxKind.BarBarToken
    ) {
      const left = this.expression(node.left);
      const result = expected ?? this.#authored(node);
      const condition = this.#truth(left, node.left);
      const leftDef = this.#def(left.type);
      const skip = () =>
        token === ts.SyntaxKind.BarBarToken && leftDef.variant === "Optional" &&
          leftDef.value === result
          ? this.#requirePresent(left, result)
          : this.#coerce(node.left, left, result);
      const right = () => this.expression(node.right, result);
      const and = token === ts.SyntaxKind.AmpersandAmpersandToken;
      return this.#if(
        condition,
        result,
        and ? right : skip,
        and ? skip : right,
      )!;
    }
    const comparison = comparisons.get(token);
    if (comparison) {
      const literalLeft = ts.isStringLiteralLike(unwrap(node.left));
      const literalRight = ts.isStringLiteralLike(unwrap(node.right));
      const leftType = literalLeft && !literalRight
        ? this.#authored(node.right)
        : undefined;
      const left = this.expression(
        node.left,
        leftType === undefined ? undefined : this.#enumHint(leftType),
      );
      const right = this.expression(
        node.right,
        literalRight ? this.#enumHint(left.type) : undefined,
      );
      return this.compare(left, right, comparison, node);
    }
    if (arithmetic.has(token)) {
      return this.#arithmetic(
        this.expression(node.left),
        this.expression(node.right),
        token,
        node,
      );
    }
    refuse(
      node.operatorToken,
      "This binary operator is outside the execution profile.",
    );
  }

  #enumHint(type: TypeId): TypeId | undefined {
    const def = this.#def(type);
    if (def.variant === "Enum") return type;
    if (def.variant === "Optional") return this.#enumHint(def.value);
  }

  #arithmetic(
    left: Value,
    right: Value,
    token: ts.SyntaxKind,
    node: ts.Node,
  ): Value {
    const op = arithmetic.get(token);
    const type = this.#def(left.type);
    if (
      op === "Add" &&
      (type.variant === "String" || this.#def(right.type).variant === "String")
    ) {
      return this.#lib(profile.stringConcat, [
        this.#stringify(left, node),
        this.#stringify(right, node),
      ], this.#text());
    }
    if (
      !op || right.type !== left.type ||
      (type.variant !== "Number" && type.variant !== "Int")
    ) {
      refuse(
        node,
        `Arithmetic requires two operands of one supported numeric type, received ${type.variant} and ${
          this.#def(right.type).variant
        }.`,
      );
    }
    if (type.variant === "Int" && op === "Power") {
      return this.#lib(66, [left, right], left.type);
    }
    return this.emit({
      variant: type.variant === "Int" ? "IntArithmetic" : "NumberArithmetic",
      op: { variant: op },
      left: this.slot(left),
      right: this.slot(right),
    }, left.type);
  }

  #unary(node: ts.PrefixUnaryExpression | ts.PostfixUnaryExpression): Value {
    const op = node.operator;
    if (
      op === ts.SyntaxKind.PlusPlusToken || op === ts.SyntaxKind.MinusMinusToken
    ) {
      const target = this.#writeTarget(node.operand);
      const prior = target.read();
      const one = this.#def(prior.type).variant === "Int"
        ? this.literal({ variant: "Int", value: 1n })
        : this.literal({ variant: "Number", value: 1 });
      const value = this.#arithmetic(
        prior,
        one,
        op === ts.SyntaxKind.PlusPlusToken
          ? ts.SyntaxKind.PlusToken
          : ts.SyntaxKind.MinusToken,
        node,
      );
      target.write(value);
      return ts.isPrefixUnaryExpression(node) ? value : prior;
    }
    if (op === ts.SyntaxKind.MinusToken && ts.isBigIntLiteral(node.operand)) {
      return this.#bigint(node, -BigInt(node.operand.text.slice(0, -1)));
    }
    const value = this.expression(node.operand);
    if (op === ts.SyntaxKind.ExclamationToken) {
      return this.#not(this.#truth(value, node.operand));
    }
    const type = this.#def(value.type);
    if (op === ts.SyntaxKind.PlusToken && type.variant === "Number") {
      return value;
    }
    if (op === ts.SyntaxKind.MinusToken) {
      const variant = type.variant === "Int"
        ? "IntNegate"
        : type.variant === "Number"
        ? "NumberNegate"
        : type.variant === "Decimal"
        ? "DecimalNegate"
        : undefined;
      if (variant) {
        return this.emit({ variant, value: this.slot(value) }, value.type);
      }
    }
    refuse(
      node,
      "This unary operator is outside the execution profile.",
      ts.SyntaxKind[op],
    );
  }

  #callExpression(node: ts.CallExpression, expected?: TypeId): Value {
    if (ts.isOptionalChain(node)) {
      return this.#chain(node, expected ?? this.#authored(node));
    }
    const name = this.#context.symbols.callName(node);
    const callee = unwrap(node.expression);
    if (name === "hasIntegrity") {
      // RULING-PENDING(LABEL-92)
      const policy = this.#context.resolveIntegrity?.(node);
      if (policy === undefined || node.arguments.length !== 1) {
        refuse(node, "The integrity requirement has no plan policy.", name);
      }
      return this.emit({
        variant: "LabelMeets",
        value: this.slot(this.expression(node.arguments[0])),
        requirement: policy,
      }, this.#bool());
    }
    const reasons = name && availabilityGuards.get(name);
    if (reasons) {
      if (node.arguments.length !== 1) {
        refuse(node, "Expected one guarded input.", name);
      }
      const value = this.expression(node.arguments[0]);
      const type = this.#def(value.type);
      const payload = type.variant === "Optional"
        ? this.#def(type.value)
        : type;
      if (payload.variant !== "Available") {
        // A row field carrying an ordinary value has no availability reason.
        return this.literal({ variant: "Bool", value: name === "isReady" });
      }
      const reason =
        type.variant === "Available" && value.frame === this.#root &&
          value.id < this.#root.parameters.length
          ? this.emit(
            { variant: "ReasonOf", input: value.id },
            this.#type({ variant: "UnavailableReason" }),
          )
          : value;
      const matches = (index: number): Value => {
        const matched = this.emit({
          variant: "ReasonIs",
          value: this.slot(reason),
          reason: { variant: reasons[index] },
        }, this.#bool());
        return index === reasons.length - 1 ? matched : this.when(
          matched,
          this.#bool(),
          () => matched,
          () => matches(index + 1),
        );
      };
      const unavailable = matches(0);
      return name === "isReady" ? this.#not(unavailable) : unavailable;
    }
    if (name === "embed" && node.arguments.length === 1) {
      const request = node.arguments[0];
      const type = this.#context.checker.getTypeAtLocation(request);
      const field = type.getProperty("sink");
      const sink = field && this.#context.checker.getTypeOfSymbol(field);
      if (!sink?.isStringLiteral() || !sink.value || sink.value === "numbers") {
        refuse(node, "Embedding requires a named sink.");
      }
      const text = this.member(this.expression(request), "text", request);
      return this.emit({
        variant: "Embedding",
        sink: sink.value,
        text: this.slot(text),
      }, this.#authored(node));
    }
    if (name === "toVector" && node.arguments.length === 1) {
      const numbers = this.expression(
        node.arguments[0],
        this.#arrayType(this.#number()),
      );
      return this.emit(
        { variant: "ToVector", numbers: this.slot(numbers) },
        this.#type({ variant: "Vector", source: { variant: "Numbers" } }),
      );
    }
    const context = this.#contextValue(callee, true);
    if (context) {
      if (node.arguments.length) {
        refuse(node, "The replayable context operation takes no arguments.");
      }
      return context;
    }
    if (isMember(callee)) {
      const member = method(this.#context, callee);
      if (member === "PatternRef.bind") {
        return this.#patternCall(node, callee.expression, true);
      }
      if (member) return this.#methodCall(node, callee);
    }
    const calleeType = this.#context.checker.getTypeAtLocation(callee);
    if (
      ["PatternRef", "Pattern", "PerRowRef"].some((kind) =>
        this.#context.symbols.isType(calleeType, kind)
      )
    ) {
      return this.#patternCall(node, callee, false, expected);
    }
    const send = this.#kind.variant === "Handler" &&
      (this.#context.resolveSend?.(callee) ?? this.#memberSend(callee));
    if (send) {
      const layout = this.#def(send.event);
      if (layout.variant !== "Row") {
        throw new TypeError("Invalid handler event layout.");
      }
      if (
        node.arguments.length > 1 ||
        (!node.arguments.length && layout.fields.size)
      ) {
        refuse(node, "Supply one event record matching the bound handler.");
      }
      const supplied = node.arguments[0];
      const event =
        !supplied || !layout.fields.size && this.#undefined(supplied)
          ? this.emit({ variant: "RecordNew", fields: [] }, send.event)
          : this.expression(supplied, send.event);
      if ("handler" in send) {
        this.#sends.set(send.handler, {
          variant: "Handler",
          handler: send.handler,
        });
        this.#effect(() => ({
          variant: "Send",
          handler: send.handler,
          event: this.slot(event),
        }));
      } else {
        const { member, target } = send;
        this.#sends.set(`${target.interface}:${target.verb}`, target);
        this.#effect(() => ({
          variant: "SendMember",
          member: this.slot(member),
          interface: target.interface,
          verb: target.verb,
          event: this.slot(event),
        }));
      }
      return this.literal({ variant: "Unit" });
    }
    const body = bodyOf(this.#context.checker, callee);
    const args = node.arguments;
    if (body) {
      if (args.length !== body.parameters.length) {
        refuse(node, "A helper needs one argument for each parameter.");
      }
      const aliases = args.map((argument) => this.#stateParameter(argument));
      const collections = args.map((argument, index) => {
        const binding = this.#stateField(argument);
        const parameter = body.parameters[index];
        if (
          binding?.collection === undefined ||
          !ts.isIdentifier(parameter.name) ||
          parameter.initializer || parameter.dotDotDotToken
        ) return;
        // Preserve evaluation of ordinary array arguments. Only a helper
        // using this parameter exclusively for membership may defer it.
        const symbol = symbolAt(this.#context.checker, parameter.name);
        let probes = 0;
        const otherUse = (part: ts.Node): boolean => {
          if (
            ts.isIdentifier(part) &&
            symbolAt(this.#context.checker, part) === symbol
          ) {
            const member = part.parent;
            if (
              !isMember(member) || member.expression !== part ||
              !ts.isCallExpression(member.parent) ||
              !identityTarget(this.#context, member.parent, member)
            ) return true;
            probes++;
          }
          return !!ts.forEachChild(part, otherUse);
        };
        if (!symbol || otherUse(body.body) || !probes) return;
        return binding;
      });
      if (
        aliases.some(Boolean) || collections.some(Boolean) ||
        this.#capturesState(body.body)
      ) {
        if (this.#active.has(body)) {
          refuse(
            node,
            "A recursive state helper requires a declared recursive call contract.",
          );
        }
        this.#active.add(body);
        body.parameters.forEach((parameter, index) => {
          const state = aliases[index];
          if (state) this.#stateAliases.set(parameter, state);
          const collection = collections[index];
          if (collection) this.#collectionAliases.set(parameter, collection);
        });
        try {
          const sig = this.#context.checker.getSignatureFromDeclaration(body)!;
          const result = this.#context.internType(
            this.#context.checker.getReturnTypeOfSignature(sig),
          );
          const values = args.map((argument, index) =>
            aliases[index] || collections[index]
              ? undefined
              : this.expression(argument)
          );
          return this.#inline(body, values, result);
        } finally {
          this.#active.delete(body);
          body.parameters.forEach((parameter) => {
            this.#stateAliases.delete(parameter);
            this.#collectionAliases.delete(parameter);
          });
        }
      }
      const types = signature(this.#context, body, {});
      return this.callBody(
        body,
        args.map((argument, index) =>
          this.expression(argument, types.parameters[index])
        ),
        types.result,
      );
    }
    const symbol = symbolAt(this.#context.checker, callee);
    if (this.#context.symbols.librarySymbol(symbol) && args.length === 1) {
      const operation = symbol?.name === "Number"
        ? [38, this.#number()]
        : symbol?.name === "BigInt"
        ? [63, this.#int()]
        : undefined;
      if (operation) {
        const value = this.expression(args[0]);
        if (!this.#matches(value.type, "Scalar")) {
          refuse(
            node,
            "The numeric conversion requires a scalar.",
            symbol?.name,
          );
        }
        return this.#lib(operation[0], [value], operation[1]);
      }
      if (symbol?.name === "String") {
        return this.#stringify(this.expression(args[0]), node);
      }
    }
    refuse(
      node,
      "This call has no compiled-row implementation.",
      name ??
        (isMember(callee)
          ? memberKey(callee, this.#context.checker)
          : ts.isIdentifier(callee)
          ? callee.text
          : undefined),
    );
  }

  #contextValue(node: ts.Expression, call = false): Value | undefined {
    const name = this.#context.resolveContext?.(node);
    if (!name || call !== (name === "random")) return;
    if (this.#kind.variant !== "Handler") {
      refuse(node, "Pure functions receive context as bound parameters.", name);
    }
    const variant = name === "issuer"
      ? "Principal"
      : name === "sessionKey"
      ? "SessionKey"
      : name === "time" || name === "utcDay"
      ? "Time"
      : name === "random"
      ? "Random"
      : undefined;
    if (!variant) {
      refuse(
        node,
        "This context member must arrive as a bound parameter.",
        name,
      );
    }
    const value: ContextValue = { variant };
    this.#contextUses.set(variant, value);
    const ambient = this.emit(
      { variant: "Context", value },
      variant === "Random" ? this.#number() : this.#type({
        variant: variant === "SessionKey" ? "Principal" : variant,
      }),
    );
    if (variant !== "Time") return ambient;
    const seconds = this.emit({
      variant: "ContextNumber",
      value: this.slot(ambient),
    }, this.#number());
    if (name !== "utcDay") return seconds;
    const day = this.#arithmetic(
      seconds,
      this.literal({ variant: "Number", value: 86_400 }),
      ts.SyntaxKind.SlashToken,
      node,
    );
    return this.#lib(library.get("Math.floor")!.id, [day], this.#number());
  }

  #patternCall(
    node: ts.CallExpression,
    callee: ts.Expression,
    bind: boolean,
    expected?: TypeId,
  ): Value {
    const ref = this.expression(callee);
    const plan = this.#context.resolvePattern?.(bind ? callee : node, ref.type);
    if (!plan) {
      refuse(
        node,
        "The pattern reference has no declaration-site contract.",
        bind ? "bind" : "instance.create_ref",
      );
    }
    const [argument] = node.arguments;
    if (
      node.arguments.length !== 1 || !ts.isObjectLiteralExpression(argument)
    ) {
      refuse(
        node,
        "Pattern bindings require a statically named input record.",
      );
    }
    const bindings = new Map<number, number>();
    for (const property of argument.properties) {
      if (
        !ts.isPropertyAssignment(property) &&
        !ts.isShorthandPropertyAssignment(property)
      ) {
        refuse(property, "Expected a named pattern input.");
      }
      const name = nameOf(property.name);
      const field = name === undefined ? undefined : plan.inputs.get(name);
      if (!field || bindings.has(field.fieldId)) {
        refuse(property, "Unknown or repeated pattern input.");
      }
      const type = field.optional ? this.#optional(field.typeId) : field.typeId;
      bindings.set(
        field.fieldId,
        this.slot(
          this.expression(
            ts.isPropertyAssignment(property)
              ? property.initializer
              : property.name,
            type,
          ),
        ),
      );
    }
    if (bind) {
      if (!plan.bind) {
        refuse(node, "Cannot resolve the bound pattern interface.");
      }
      return this.emit({
        variant: "PatternBind",
        reference: this.slot(ref),
        bindings,
      }, bindings.size ? plan.bind(bindings) : ref.type);
    }
    if (this.#kind.variant !== "Handler") {
      refuse(
        node,
        "Creating an instance requires a handler.",
        "instance.create_ref",
      );
    }
    const reference = this.#def(ref.type);
    if (
      reference.variant !== "Reference" ||
      reference.kind.variant !== "PatternRef"
    ) {
      refuse(
        node,
        "Instance creation needs an encoded pattern reference.",
        "instance.create_ref",
      );
    }
    const created = this.#type({
      variant: "Reference",
      kind: { variant: "Instance", interface: reference.kind.interface },
    });
    if (expected !== undefined && expected !== created) {
      refuse(node, "The expected instance has a different contract.");
    }
    this.#created.add(plan.subPlan);
    return this.emit({
      variant: "InstanceCreateRef",
      subPlan: plan.subPlan,
      reference: this.slot(ref),
      bindings,
    }, created);
  }

  /** Resolves a verb by its public name on the receiver's minimum interface. */
  #memberSend(callee: ts.Expression) {
    if (!isMember(callee) || !this.#context.contracts) return;
    const { checker, symbols } = this.#context;
    const receiver = callee.expression;
    if (!brand(checker.getTypeAtLocation(receiver), "instance", symbols)) {
      return;
    }
    const id = this.#authored(receiver);
    const ref = this.#def(id);
    if (ref.variant !== "Reference" || ref.kind.variant !== "Instance") return;
    const contract = this.#context.contracts.get(ref.kind.interface);
    const name = memberKey(callee, checker);
    const entry = contract &&
      [...contract.verbs].find(([, verb]) => verb.name.current === name);
    if (!entry) {
      throw new LoweringError(
        report(
          callee,
          "The member must declare the requested verb.",
          "error",
          "LANG-85",
          name,
        ),
      );
    }
    const [verb, declaration] = entry;
    return {
      member: this.expression(receiver, id),
      target: {
        variant: "Member" as const,
        interface: ref.kind.interface,
        verb,
      },
      event: declaration.argumentRowType,
    };
  }

  #methodCall(
    node: ts.CallExpression,
    callee: Member,
    receiver?: Value,
  ): Value {
    const key = method(this.#context, callee);
    const name = memberKey(callee, this.#context.checker);
    if (!key) {
      refuse(node, "This method has no compiled-row implementation.", name);
    }
    const staticMember = key.startsWith("Math.") ||
      key.startsWith("NumberConstructor.") ||
      key.startsWith("ObjectConstructor.");
    const args = node.arguments;
    const collection = this.#stateField(callee.expression)?.collection;
    if (collection !== undefined) {
      const target = identityTarget(this.#context, node, callee);
      if (target) {
        const ref = this.#def(this.#authored(target));
        if (
          ref.variant === "Reference" && ref.kind.variant === "RowRef" &&
          ref.kind.rowType === this.#context.relationDef?.(collection)?.rowType
        ) {
          return this.membership(
            node,
            collection,
            target,
            key === "Array.includes",
          );
        }
      }
      if (key === "Array.push" || key === "Collection.push") {
        return this.#insertRows(node, collection);
      }
      if (
        (key === "Collection.remove" && args.length === 1) ||
        (key === "Collection.moveAfter" && args.length === 2)
      ) {
        return this.#editRow(node, collection, args[0], args[1]);
      }
      if (key.startsWith("Collection.")) {
        refuse(
          node,
          "This ordering edit needs a verified occurrence reference and an occurrence-order column.",
          name,
        );
      }
    }
    if (key === "ArrayConstructor.from" && args.length === 1) {
      const set = this.expression(args[0]);
      const type = this.#def(set.type);
      if (type.variant === "Set") {
        return this.emit(
          { variant: "SetValues", set: this.slot(set) },
          this.#arrayType(type.element),
        );
      }
      refuse(node, "Array.from requires a local set.");
    }
    if (key === "Map.get" || key === "Map.set" || key === "Set.has") {
      const base = receiver ?? this.expression(callee.expression);
      const type = this.#def(base.type);
      if (
        type.variant === "Map" && args.length === (key === "Map.set" ? 2 : 1)
      ) {
        const entry = {
          map: this.slot(base),
          key: this.slot(this.expression(args[0], type.key)),
        };
        return key === "Map.get"
          ? this.emit(
            { variant: "MapGet", ...entry },
            this.#optional(type.value),
          )
          : this.emit({
            variant: "MapSet",
            ...entry,
            value: this.slot(this.expression(args[1], type.value)),
          }, base.type);
      }
      if (type.variant === "Set" && args.length === 1) {
        return this.emit({
          variant: "SetHas",
          set: this.slot(base),
          value: this.slot(this.expression(args[0], type.element)),
        }, this.#bool());
      }
      refuse(node, "Invalid local collection operation.");
    }
    if (key === "Writable.get" || key === "Writable.set") {
      const reference = receiver ?? this.expression(callee.expression);
      const definition = this.#def(reference.type);
      if (
        definition.variant !== "Reference" ||
        definition.kind.variant !== "Writable" ||
        reference.frame !== this.#root ||
        reference.id >= this.#root.parameters.length
      ) {
        refuse(node, "A writable field needs an authenticated entry binding.");
      }
      const { rowType, field } = definition.kind;
      const row = this.#def(rowType);
      if (row.variant !== "Row") throw new TypeError("Invalid writable row.");
      const declared = row.fields.get(field)!;
      const type = declared.optional
        ? this.#optional(declared.ty)
        : declared.ty;
      if (key === "Writable.get" && args.length === 0) {
        this.#referenceEffect(this.#through, reference.id, field);
        const value = this.emit({
          variant: "FieldGet",
          reference: this.slot(reference),
        }, type);
        return declared.requiresIntegrity === undefined
          ? value
          : this.requireIntegrity(value, declared.requiresIntegrity);
      }
      if (
        key === "Writable.set" && args.length === 1 &&
        this.#kind.variant === "Handler"
      ) {
        const value = this.expression(args[0], type);
        this.#referenceEffect(this.#writesThrough, reference.id, field);
        this.#effect(() => ({
          variant: "FieldSet",
          reference: this.slot(reference),
          value: this.slot(value),
        }));
        return this.literal({ variant: "Unit" });
      }
      refuse(
        node,
        "Expected get() or a handler set(value) on a writable field.",
      );
    }
    if (
      key === "ObjectConstructor.assign" && args.length > 1 &&
      !ts.isObjectLiteralExpression(unwrap(args[0])) &&
      this.#kind.variant === "Handler"
    ) {
      const target = this.expression(args[0]);
      const type = this.#def(target.type);
      if (type.variant === "Reference" && type.kind.variant === "RowRef") {
        const updates = args.slice(1).flatMap((arg) => {
          const patch = unwrap(arg);
          if (!ts.isObjectLiteralExpression(patch)) {
            refuse(
              arg,
              "A stored row patch requires a statically known object literal.",
              "Object.assign",
            );
          }
          return patch.properties.map((property) => {
            if (
              !ts.isPropertyAssignment(property) &&
              !ts.isShorthandPropertyAssignment(property)
            ) {
              refuse(
                property,
                "A row patch requires explicit field and value pairs.",
                "Object.assign",
              );
            }
            const name = nameOf(property.name);
            if (name === undefined) {
              refuse(property, "A patch field needs a static name.");
            }
            const write = this.#rowWriteTarget(target, name, property);
            return {
              write,
              value: ts.isPropertyAssignment(property)
                ? this.expression(property.initializer, write.type)
                : this.#shorthand(property, write.type),
            };
          });
        });
        updates.forEach(({ write, value }) => write.write(value));
        return target;
      }
    }
    if (key.startsWith("Array.")) {
      let array = receiver ?? this.expression(callee.expression);
      const source = this.#def(array.type);
      if (
        source.variant === "Reference" && source.kind.variant === "Members" &&
        this.#kind.variant === "Handler"
      ) {
        if (name !== "includes" || args.length !== 1) {
          refuse(
            node,
            "Check membership with includes on the bound member collection.",
          );
        }
        const input = this.#stateField(callee.expression)?.input;
        if (input === undefined) {
          refuse(node, "A member collection needs a bound input.");
        }
        const rowType = this.#type({
          variant: "Reference",
          kind: { variant: "Instance", interface: source.kind.interface },
        });
        const query = this.#context.addQuery({
          parameters: [],
          nodes: [{
            rowType,
            operator: { variant: "Input", input, arguments: new Map() },
          }],
          output: { node: 0, rowType },
          inputs: new Set([{ variant: "Binding", input }]),
          identity: { variant: "Input", from: 0 },
          rowSetMode: { variant: "Strict" },
          viewerDependent: false,
          evaluation: { variant: "Recompute" },
          guards: [],
        });
        this.#queries.add(query);
        array = this.emit({
          variant: "Query",
          query,
          arguments: [],
          cardinality: { variant: "Many" },
        }, this.#arrayType(rowType));
      }
      const element = this.#arrayElement(array.type, node);
      if (name === "push") {
        let length: Value | undefined;
        for (const argument of args) {
          length = this.#push(array, this.expression(argument, element));
        }
        return this.#numberFromInt(
          length ??
            this.emit(
              { variant: "ArrayLen", array: this.slot(array) },
              this.#int(),
            ),
        );
      }
      if (name === "at" && args.length === 1) {
        const number = this.expression(args[0], this.#number());
        if (this.#data(element)) {
          return this.#lib(
            profile.arrayAt,
            [array, number],
            this.#optional(element),
          );
        }
        const zero = this.literal({ variant: "Number", value: 0 });
        const position = this.#if(
          this.#lib(46, [number], this.#bool()),
          this.#number(),
          () => zero,
          () => this.#lib(52, [number], this.#number()),
        )!;
        const index = this.#if(
          this.compare(position, zero, "Less", node),
          this.#number(),
          () =>
            this.#arithmetic(
              this.#numberFromInt(
                this.emit(
                  { variant: "ArrayLen", array: this.slot(array) },
                  this.#int(),
                ),
              ),
              position,
              ts.SyntaxKind.PlusToken,
              node,
            ),
          () => position,
        )!;
        return this.arrayIndex(array, index, this.#optional(element), true);
      }
      if (
        name === "includes" && args.length === 1 &&
        this.#def(element).variant === "Reference"
      ) {
        const value = this.expression(args[0], element);
        const found = this.#local(
          this.#bool(),
          this.literal({ variant: "Bool", value: false }),
        );
        this.#iterate(array, element, (item, _, loop) => {
          this.#if(this.compare(item, value, "Equal", node), undefined, () => {
            this.#store(found, this.literal({ variant: "Bool", value: true }));
            this.#leave(loop, "Leave");
          }, () => {});
        });
        return this.#load(found);
      }
      if (name === "pop" && !args.length) {
        return this.emit(
          { variant: "ArrayPop", array: this.slot(array) },
          this.#optional(element),
        );
      }
      if (name === "toReversed" && !args.length) {
        const copy = this.emit({
          variant: "ArraySlice",
          array: this.slot(array),
          start: this.slot(this.literal({ variant: "Number", value: 0 })),
          end: undefined,
        }, array.type);
        return this.emit(
          { variant: "ArrayReverse", array: this.slot(copy) },
          array.type,
        );
      }
      if (name === "slice" && args.length <= 2) {
        return this.emit({
          variant: "ArraySlice",
          array: this.slot(array),
          start: this.slot(
            args[0]
              ? this.expression(args[0], this.#number())
              : this.literal({ variant: "Number", value: 0 }),
          ),
          end: args[1]
            ? this.slot(this.expression(args[1], this.#number()))
            : undefined,
        }, array.type);
      }
      if (name === "concat") {
        return this.emit({
          variant: "ArrayConcat",
          arrays: [
            this.slot(array),
            ...args.map((arg) => {
              const def = this.#def(this.#authored(arg));
              return this.slot(
                def.variant === "Array"
                  ? this.expression(arg, array.type)
                  : this.emit({
                    variant: "ArrayNew",
                    elements: [this.slot(this.expression(arg, element))],
                  }, array.type),
              );
            }),
          ],
        }, array.type);
      }
      if (name === "sort" || name === "toSorted") {
        if (args.length === 1) {
          const compare = bodyOf(this.#context.checker, args[0]);
          if (!compare || compare.parameters.length !== 2) {
            refuse(
              node,
              "A sort comparator needs two statically typed row parameters.",
              name,
            );
          }
          const captures = this.#captures(compare);
          const fn = buildFunction(
            this.#context,
            compare,
            { parameters: [element, element], result: this.#number() },
            captures,
            this.#active,
          );
          const id = this.#context.addFunction(fn);
          this.#cover(id, fn.effects, [
            ...Array<Value | undefined>(2),
            ...captures.map(({ value }) => value),
          ], element);
          const copy = name === "sort" ? array : this.emit({
            variant: "ArraySlice",
            array: this.slot(array),
            start: this.slot(this.literal({ variant: "Number", value: 0 })),
            end: undefined,
          }, array.type);
          return this.emit({
            variant: "ArraySort",
            array: this.slot(copy),
            compare: id,
            captures: captures.map(({ value }) => this.slot(value)),
          }, array.type);
        }
      }
      if (name === "reduce" && args.length === 2) {
        const callback = bodyOf(this.#context.checker, args[0]);
        if (!callback || callback.parameters.length > 4) {
          refuse(node, "Expected a static reduction callback.", name);
        }
        const type = this.#authored(node);
        const accumulator = this.#local(type, this.expression(args[1], type));
        this.#iterate(array, element, (item, index) => {
          const inputs = [
            this.#load(accumulator),
            item,
            this.#numberFromInt(index),
            array,
          ]
            .slice(0, callback.parameters.length);
          this.#store(accumulator, this.#inline(callback, inputs, type));
        });
        return this.#load(accumulator);
      }
      if (
        name &&
        [
          "map",
          "flatMap",
          "filter",
          "some",
          "every",
          "find",
          "findLast",
          "findIndex",
        ]
          .includes(name)
      ) {
        const callback = args.length === 1 &&
          bodyOf(this.#context.checker, args[0]);
        if (!callback || callback.parameters.length > 3) {
          refuse(node, "Expected a static array callback.", name);
        }
        const result = name === "filter"
          ? array.type
          : (name === "find" || name === "findLast")
          ? this.#optional(element)
          : name === "some" || name === "every"
          ? this.#bool()
          : this.#authored(node);
        return this.arrayTransform(array, name, callback, result);
      }
      receiver = array;
    }
    if (key === "ObjectConstructor.keys") {
      refuse(
        node,
        "The profile exposes encoded field IDs. Listing authored property names requires a source layout.",
        name,
      );
    }
    const operation = library.get(key);
    if (!operation) {
      refuse(
        node,
        "The execution profile has no operation for this method.",
        name,
      );
    }
    const regex = operation.regex ? this.#regex(callee.expression) : undefined;
    const values = staticMember || operation.regex
      ? []
      : [receiver ?? this.expression(callee.expression)];
    const count = values.length + args.length;
    const required = operation.required.length;
    if (
      count < required ||
      (!operation.rest && count > required + (operation.optional?.length ?? 0))
    ) {
      refuse(node, "The arguments do not match the execution profile.", name);
    }
    const shape = (index: number) =>
      operation.required[index] ?? operation.optional?.[index - required] ??
        operation.rest!;
    args.forEach((argument) => {
      const hint = shape(values.length);
      const expected = ["Bool", "Int", "Number", "String"].includes(hint)
        ? this.#type({ variant: hint as "Bool" | "Int" | "Number" | "String" })
        : undefined;
      values.push(this.expression(argument, expected));
    });
    for (const [index, value] of values.entries()) {
      if (!this.#matches(value.type, shape(index))) {
        refuse(node, "An operand has no compatible profile type.", name);
      }
    }
    if (key === "ObjectConstructor.assign") {
      return this.#assignRecord(node, values);
    }
    if (
      (key === "Array.includes" || key === "Array.indexOf" ||
        key === "Array.lastIndexOf") &&
      this.#arrayElement(values[0].type, node) !== values[1].type
    ) refuse(node, "The search value must match the array's item type.", name);
    return this.#lib(
      operation.id,
      values,
      this.#shapeResult(operation.result, values[0]?.type, node),
      regex,
    );
  }

  #assignRecord(node: ts.CallExpression, values: readonly Value[]): Value {
    const [target, ...sources] = values;
    const layout = this.#def(target.type);
    if (
      layout.variant !== "Record" ||
      !ts.isObjectLiteralExpression(unwrap(node.arguments[0]))
    ) {
      refuse(node, "Object.assign requires a fresh record target.", "assign");
    }
    const fields = new Map<number, Value>();
    for (const source of sources) {
      const record = this.#def(source.type);
      if (record.variant !== "Record") {
        refuse(node, "Expected a record source.", "assign");
      }
      for (const [field, definition] of record.fields) {
        const targetField = layout.fields.get(field);
        if (
          definition.optional || !targetField ||
          definition.ty !== targetField.ty
        ) {
          refuse(
            node,
            "The patch must supply required fields of the target layout.",
            "assign",
          );
        }
        fields.set(
          field,
          this.emit(
            { variant: "RecordGet", record: this.slot(source), field },
            definition.ty,
          ),
        );
      }
    }
    return this.emit({
      variant: "RecordWith",
      record: this.slot(target),
      fields: [...fields].map(([field, value]) => ({
        field,
        value: this.slot(value),
      })),
    }, target.type);
  }

  #matches(id: TypeId, shape: Shape): boolean {
    const def = this.#def(id);
    if (shape === "OptionalNumber") {
      return def.variant === "Number" ||
        (def.variant === "Optional" &&
          this.#def(def.value).variant === "Number");
    }
    if (shape === "Scalar") {
      return ["Bool", "Number", "Int", "String", "Unit"].includes(def.variant);
    }
    if (shape === "Array" || shape === "ScalarArray") {
      return def.variant === "Array" &&
        (shape === "Array"
          ? this.#data(def.element)
          : this.#matches(def.element, "Scalar"));
    }
    if (shape === "Record") return def.variant === "Record" && this.#data(id);
    return def.variant === shape;
  }

  #data(id: TypeId): boolean {
    const def = this.#def(id);
    switch (def.variant) {
      case "Array":
        return this.#data(def.element);
      case "Optional":
        return this.#data(def.value);
      case "Record":
        return [...def.fields.values()].every((field) => this.#data(field.ty));
      default:
        return ["Bool", "Number", "Int", "String", "FunctionLocal"].includes(
          def.variant,
        );
    }
  }

  #shapeResult(
    shape: Shape,
    receiver: TypeId | undefined,
    node: ts.Node,
  ): TypeId {
    switch (shape) {
      case "Bool":
      case "Number":
      case "Int":
      case "String":
        return this.#type({ variant: shape });
      case "OptionalString":
        return this.#optional(this.#text());
      case "OptionalNumber":
        return this.#optional(this.#number());
      case "Strings":
        return this.#arrayType(this.#text());
      case "Array":
      case "Record":
        if (receiver !== undefined) return receiver;
        break;
      case "OptionalItem":
        if (receiver !== undefined) {
          return this.#optional(this.#arrayElement(receiver, node));
        }
        break;
    }
    return refuse(node, "The library result has no concrete type.");
  }

  #regex(node: ts.Expression): number {
    const expression = unwrap(initializer(this.#context, node) ?? node);
    if (!ts.isRegularExpressionLiteral(expression)) {
      refuse(node, "A regex operation requires a regex literal.");
    }
    const text = expression.text;
    const slash = text.lastIndexOf("/");
    const flags = text.slice(slash + 1);
    if (
      /[^gimsuv]/u.test(flags) || (flags.includes("u") && flags.includes("v"))
    ) {
      refuse(
        expression,
        "The regex uses a flag outside the bootstrap profile.",
      );
    }
    const common = {
      source: text.slice(1, slash),
      global: flags.includes("g"),
      ignoreCase: flags.includes("i"),
      multiline: flags.includes("m"),
      dotAll: flags.includes("s"),
    };
    const constant: Constant = flags.includes("v")
      ? { variant: "RegexSets", ...common }
      : { variant: "Regex", ...common, unicode: flags.includes("u") };
    return this.#context.internConstant(constant);
  }

  #lib(
    op: number,
    args: readonly Value[],
    result: TypeId,
    regex?: number,
  ): Value {
    return this.emit({
      variant: "Library",
      op,
      arguments: args.map((arg) => this.slot(arg)),
      regex,
    }, result);
  }

  #push(array: Value, value: Value): Value {
    return this.emit({
      variant: "ArrayPush",
      array: this.slot(array),
      value: this.slot(value),
    }, this.#int());
  }

  /** Captures scalar state at parameter binding time. Collections remain live. */
  #bindState(parameter: ts.ParameterDeclaration): void {
    if (ts.isIdentifier(parameter.name)) return;
    if (!ts.isObjectBindingPattern(parameter.name)) {
      refuse(parameter, "Expected named state members.");
    }
    for (const element of parameter.name.elements) {
      const key = element.propertyName ?? element.name;
      const name = ts.isIdentifier(key) || ts.isStringLiteralLike(key)
        ? key.text
        : undefined;
      const field = name && this.#handler!.fields.get(name);
      if (!field || element.dotDotDotToken || element.initializer) {
        refuse(element, "Expected a fixed state member without a default.");
      }
      if (field.collection === undefined) {
        this.#bindName(element.name, this.#readState(field, element), true);
      }
    }
  }

  #bindParameters(body: Body, args: readonly (Value | undefined)[]): void {
    body.parameters.forEach((parameter, index) => {
      if (this.#collectionAliases.has(parameter)) return;
      if (this.#stateAliases.has(parameter)) {
        this.#bindState(parameter);
        return;
      }
      const value = args[index];
      if (parameter.initializer || parameter.dotDotDotToken || !value) {
        refuse(parameter, "Expected a fixed parameter without a default.");
      }
      this.#bindName(parameter.name, value, true);
    });
  }

  #bindName(name: ts.BindingName, value: Value, mutable: boolean): void {
    if (ts.isIdentifier(name)) {
      const symbol = symbolAt(this.#context.checker, name);
      if (!symbol) refuse(name, "The local declaration has no checked symbol.");
      this.#bindings.set(
        symbol,
        mutable && this.#isAssigned(symbol, name)
          ? this.#local(value.type, value)
          : value,
      );
      return;
    }
    name.elements.forEach((element, index) => {
      if (ts.isOmittedExpression(element)) return;
      if (element.dotDotDotToken) {
        refuse(element, "Rest destructuring has no fixed field layout.");
      }
      let entry: Value;
      if (ts.isArrayBindingPattern(name)) {
        const item = this.#arrayElement(value.type, element);
        entry = this.arrayIndex(
          value,
          this.literal({ variant: "Int", value: BigInt(index) }),
          this.#optional(item),
          true,
        );
      } else {
        const property = element.propertyName ??
          (ts.isIdentifier(element.name) ? element.name : undefined);
        const key = property && nameOf(property);
        if (key === undefined) {
          refuse(element, "Destructuring requires a static property name.");
        }
        entry = this.member(value, key, element);
      }
      const def = this.#def(entry.type);
      if (element.initializer && def.variant === "Optional") {
        const fallback = element.initializer;
        const original = entry;
        entry = this.#if(
          this.#present(original),
          def.value,
          () => this.#get(original, def.value),
          () => this.expression(fallback, def.value),
        )!;
      }
      this.#bindName(element.name, entry, mutable);
    });
  }

  #isAssigned(symbol: ts.Symbol, declaration: ts.Node): boolean {
    let scope: ts.Node = declaration;
    while (
      scope.parent && !ts.isFunctionLike(scope) && !ts.isSourceFile(scope)
    ) scope = scope.parent;
    let assigned = false;
    const visit = (node: ts.Node): void => {
      if (assigned) return;
      const target = ts.isBinaryExpression(node) &&
          (node.operatorToken.kind === ts.SyntaxKind.EqualsToken ||
            compound.has(node.operatorToken.kind))
        ? unwrap(node.left)
        : (ts.isPrefixUnaryExpression(node) ||
            ts.isPostfixUnaryExpression(node)) &&
            (node.operator === ts.SyntaxKind.PlusPlusToken ||
              node.operator === ts.SyntaxKind.MinusMinusToken)
        ? node.operand
        : undefined;
      if (
        target && ts.isIdentifier(target) &&
        symbolAt(this.#context.checker, target) === symbol
      ) assigned = true;
      else ts.forEachChild(node, visit);
    };
    visit(scope);
    return assigned;
  }

  #capturesState(node: ts.Node): boolean {
    if (!this.#handler?.state) return false;
    return ts.isExpression(node) && this.#stateParameter(node) !== undefined ||
      (ts.forEachChild(
        node,
        (child) => this.#capturesState(child) || undefined,
      ) ?? false);
  }

  #stateParameter(node: ts.Expression): ts.ParameterDeclaration | undefined {
    const state = this.#handler?.state;
    if (!state) return;
    const checker = this.#context.checker;
    if (parameterPath(checker, node, state)?.length === 0) return state;
    for (const [alias, target] of this.#stateAliases) {
      if (parameterPath(checker, node, alias)?.length === 0) return target;
    }
  }

  #stateField(node: ts.Expression): HandlerParameter | undefined {
    const handler = this.#handler;
    if (!handler) return;
    const checker = this.#context.checker;
    for (const [parameter, collection] of this.#collectionAliases) {
      if (parameterPath(checker, node, parameter)?.length === 0) {
        return collection;
      }
    }
    const path = parameterPath(checker, node, handler.state) ??
      [...this.#stateAliases.keys()].map((alias) =>
        parameterPath(checker, node, alias)
      ).find((path) => path !== undefined);
    return path?.length === 1 ? handler.fields.get(path[0]) : undefined;
  }

  #readState(state: HandlerParameter, node: ts.Node): Value {
    if (state.collection !== undefined) {
      const relation = state.collection;
      const def = this.#context.relationDef?.(relation);
      if (def?.source.variant !== "Stored") {
        refuse(node, "Expected a stored relation.");
      }
      this.#relations.add(relation);
      const site = this.#context.resolveSiteId(node, "scan");
      this.#context.recordCollectionRead(site, { variant: "Set" });
      this.#context.recordWork(site, {
        rowsReturned: true,
        changesSinceRead: false,
        relationsScanned: new Set([relation]),
        referenceHops: 0,
        otherSpaces: 0,
        firstResultRoundTrips: 1,
      });
      return this.emit(
        { variant: "RowScan", relation },
        this.#arrayType(
          this.#type({
            variant: "Reference",
            kind: { variant: "RowRef", rowType: def.rowType },
          }),
        ),
      );
    }
    if (state.parameter === undefined) {
      refuse(node, "Missing handler state binding.");
    }
    const value = this.parameters()[state.parameter];
    if (state.input !== undefined) this.#readsInputs.add(state.input);
    if (!state.writable) return value;
    const ref = this.#def(value.type);
    if (ref.variant !== "Reference" || ref.kind.variant !== "Writable") {
      throw new TypeError("Invalid writable state argument.");
    }
    const { rowType, field } = ref.kind;
    const row = this.#def(rowType);
    if (row.variant !== "Row") throw new TypeError("Invalid writable row.");
    const definition = row.fields.get(field)!;
    const type = definition.optional
      ? this.#optional(definition.ty)
      : definition.ty;
    this.#referenceEffect(this.#through, state.parameter, field);
    const read = this.emit(
      { variant: "FieldGet", reference: this.slot(value) },
      type,
    );
    return definition.requiresIntegrity === undefined
      ? read
      : this.requireIntegrity(read, definition.requiresIntegrity);
  }

  #referenceEffect(
    summary: Map<number, Set<number>>,
    parameter: number,
    field: number,
  ): void {
    const fields = summary.get(parameter) ?? new Set();
    fields.add(field);
    summary.set(parameter, fields);
  }

  #writeTarget(node: ts.Expression) {
    const target = unwrap(node);
    if (isMember(target)) {
      if (this.#kind.variant !== "Handler") {
        refuse(node, "Only a handler can write stored fields.");
      }
      const state = this.#stateField(target);
      if (state) {
        if (!state.writable || state.parameter === undefined) {
          refuse(node, "This state member has no writable field reference.");
        }
        const parameter = state.parameter;
        const reference = this.parameters()[parameter];
        const ref = this.#def(reference.type);
        if (ref.variant !== "Reference" || ref.kind.variant !== "Writable") {
          throw new TypeError("Invalid writable state argument.");
        }
        const { rowType, field } = ref.kind;
        const row = this.#def(rowType);
        if (row.variant !== "Row") throw new TypeError("Invalid writable row.");
        const declared = row.fields.get(field)!;
        return {
          type: declared.optional ? this.#optional(declared.ty) : declared.ty,
          read: () => this.#readState(state, node),
          write: (value: Value) => {
            this.#referenceEffect(this.#writesThrough, parameter, field);
            this.#effect(() => ({
              variant: "FieldSet",
              reference: this.slot(reference),
              value: this.slot(value),
            }));
          },
        };
      }
      const name = memberKey(target, this.#context.checker);
      if (name === undefined) {
        refuse(node, "A written field needs a static name.");
      }
      return this.#rowWriteTarget(
        this.expression(target.expression),
        name,
        node,
      );
    }
    const binding = this.#assignmentTarget(node);
    return {
      type: binding.type,
      read: () => this.#load(binding),
      write: (value: Value) => this.#store(binding, value),
    };
  }

  #rowWriteTarget(reference: Value, name: string, node: ts.Node) {
    const type = this.#def(reference.type);
    if (type.variant !== "Reference" || type.kind.variant !== "RowRef") {
      refuse(node, "This assignment requires a writable row reference.");
    }
    const row = type.kind.rowType;
    const field = fieldAt(this.#context, row, name);
    if (!field) refuse(node, `No declared row field named ${name}.`);
    const direct = reference.frame === this.#root &&
      reference.id < this.#root.parameters.length && !this.#loopDepth;
    if (!direct) {
      const targets = this.#context.relationsForType?.(row) ?? [];
      if (targets.length !== 1) {
        refuse(node, "A computed row write needs one stored relation.");
      }
      const relation = targets[0].relation;
      reference = this.#resolveRow(reference, relation);
      this.#writtenFields.set(`${relation}:${field.fieldId}`, {
        relation,
        field: field.fieldId,
      });
    }
    return {
      type: field.optional ? this.#optional(field.typeId) : field.typeId,
      read: () => this.member(reference, name, node),
      write: (value: Value) => {
        if (direct) {
          this.#referenceEffect(
            this.#writesThrough,
            reference.id,
            field.fieldId,
          );
        }
        this.#effect(() => ({
          variant: "RowSet",
          row: this.slot(reference),
          field: field.fieldId,
          value: this.slot(value),
        }));
      },
    };
  }

  #effect(operation: () => Operation): void {
    // Keep the resultless instruction last so both slot readers agree.
    const type = this.#unit();
    const { arm } = this.#arm(type, () => {
      const unit = this.literal({ variant: "Unit" });
      const op = operation();
      this.#context.origins?.set(op, this.#origin ?? this.#node);
      this.#frame.instructions.push({
        result: undefined,
        operation: op,
      });
      return unit;
    });
    this.emit({ variant: "Block", arm }, type);
  }

  #insertRows(node: ts.CallExpression, relation: RelationId): Value {
    if (this.#kind.variant !== "Handler") {
      refuse(node, "Only a handler can allocate a stored row.");
    }
    const definition = this.#context.relationDef?.(relation);
    if (!definition || definition.source.variant !== "Stored") {
      refuse(node, "This collection has no stored allocation target.", "push");
    }
    if (
      !ts.isExpressionStatement(node.parent) && !ts.isArrowFunction(node.parent)
    ) {
      refuse(
        node,
        "Using the length returned by stored push requires a read of the updated collection.",
        "push",
      );
    }
    // Evaluate every argument before applying the first insertion.
    const rows = node.arguments.map((argument) => {
      const value = unwrap(argument);
      if (!ts.isObjectLiteralExpression(value)) {
        refuse(argument, "Stored push requires a new row literal.", "push");
      }
      return {
        value,
        record: this.#record(
          value,
          definition.rowType,
          definition.kind.variant === "Statement",
        ),
      };
    });
    for (const { value, record } of rows) {
      const site = this.#context.resolveSiteId(value, "row-create");
      this.#createdRows.add(relation);
      this.emit(
        {
          variant: "RowCreate",
          relation,
          site,
          record: this.slot(record),
        },
        this.#type({
          variant: "Reference",
          kind: { variant: "RowRef", rowType: definition.rowType },
        }),
      );
    }
    return this.literal({ variant: "Unit" });
  }

  #editRow(
    node: ts.CallExpression,
    relation: RelationId,
    argument: ts.Expression,
    anchor?: ts.Expression,
  ): Value {
    if (this.#kind.variant !== "Handler") {
      refuse(node, "Only a handler can edit a stored collection.");
    }
    const row = (arg: ts.Expression) => {
      const value = this.expression(arg);
      const type = this.#def(value.type);
      if (
        type.variant !== "Reference" || type.kind.variant !== "RowRef" ||
        this.#context.relationDef?.(relation)?.rowType !== type.kind.rowType ||
        this.#context.relationsForType?.(type.kind.rowType).length !== 1
      ) {
        refuse(arg, "Expected a row reference to the stored collection.");
      }
      return this.#resolveRow(value, relation);
    };
    const reference = row(argument);
    // Reordering removes a membership and restores it at the new position.
    this.#removedRows.add(relation);
    if (anchor) {
      const previous = row(anchor);
      this.#effect(() => ({
        variant: "RowMoveAfter",
        row: this.slot(reference),
        previous: this.slot(previous),
      }));
    } else {
      this.#effect(() => ({ variant: "RowRemove", row: this.slot(reference) }));
    }
    return this.literal({ variant: "Unit" });
  }

  #assignmentTarget(node: ts.Expression): Extract<Binding, { local: number }> {
    const name = unwrap(node);
    const symbol = ts.isIdentifier(name)
      ? symbolAt(this.#context.checker, name)
      : undefined;
    if (
      symbol?.valueDeclaration && ts.isBindingElement(symbol.valueDeclaration)
    ) {
      refuse(
        node,
        "Assign to the field through its row and keep the destructured binding read-only.",
      );
    }
    const binding = symbol && this.#bindings.get(symbol);
    if (!binding || !("local" in binding)) {
      refuse(node, "This assignment requires a mutable local slot.");
    }
    return binding;
  }

  #local(type: TypeId, initial?: Value): Extract<Binding, { local: number }> {
    const binding = { local: this.#locals.length, type };
    this.#locals.push(type);
    if (initial) this.#store(binding, initial);
    return binding;
  }

  #store(binding: Extract<Binding, { local: number }>, value: Value): void {
    if (binding.type !== value.type) {
      refuse(this.#node, "A local assignment changed its slot type.");
    }
    this.#effect(() => ({
      variant: "LocalSet",
      local: binding.local,
      value: this.slot(value),
    }));
  }

  #load(binding: Binding): Value {
    if ("local" in binding) {
      return this.emit(
        { variant: "LocalGet", local: binding.local },
        binding.type,
      );
    }
    return binding;
  }

  #captures(body: Body): { symbol: ts.Symbol; type: TypeId; value: Value }[] {
    const bindings = new Map<ts.Symbol, Binding>();
    const visit = (node: ts.Node): void => {
      if (ts.isIdentifier(node)) {
        const symbol = symbolAt(this.#context.checker, node);
        const binding = symbol && this.#bindings.get(symbol);
        if (symbol && binding) bindings.set(symbol, binding);
      }
      ts.forEachChild(node, visit);
    };
    visit(body.body);
    return [...bindings].map(([symbol, binding]) => ({
      symbol,
      type: binding.type,
      value: this.#load(binding),
    }));
  }

  #cover(
    id: FunctionId,
    effects: EffectSummary,
    args?: readonly (Value | undefined)[],
    element?: TypeId,
  ): void {
    this.#calls.add(id);
    effects.reads.queries.forEach((query) => this.#queries.add(query));
    effects.reads.relations.forEach((relation) =>
      this.#relations.add(relation)
    );
    effects.reads.fields.forEach((field) =>
      this.#fields.set(`${field.relation}:${field.field}`, field)
    );
    for (
      const [declared, uses] of [
        [this.#through, effects.reads.throughParameters],
        [this.#writesThrough, effects.writesThroughParameters],
      ] as const
    ) {
      for (const [parameter, fields] of uses) {
        const arg = args?.[parameter];
        if (
          arg && arg.frame === this.#root &&
          arg.id < this.#root.parameters.length
        ) {
          for (const field of fields) {
            this.#referenceEffect(declared, arg.id, field);
          }
        } else if (fields.size) {
          const targetType = arg?.type ?? element;
          const type = targetType === undefined
            ? undefined
            : this.#def(targetType);
          const targets =
            type?.variant === "Reference" && type.kind.variant === "RowRef"
              ? this.#context.relationsForType?.(type.kind.rowType)
              : undefined;
          if (targets?.length !== 1) {
            refuse(
              this.#node,
              "A computed helper argument needs one stored relation.",
            );
          }
          const { relation } = targets[0];
          const uses = declared === this.#through
            ? this.#fields
            : this.#writtenFields;
          if (declared === this.#through) this.#relations.add(relation);
          for (const field of fields) {
            uses.set(`${relation}:${field}`, { relation, field });
          }
        }
      }
    }
    effects.reads.inputs.forEach((input) => this.#readsInputs.add(input));
    effects.writes.forEach((field) =>
      this.#writtenFields.set(`${field.relation}:${field.field}`, field)
    );
    effects.creates.forEach((relation) => this.#createdRows.add(relation));
    effects.removes.forEach((relation) => this.#removedRows.add(relation));
    for (const target of effects.sends) {
      if (target.variant === "Handler") this.#sends.set(target.handler, target);
      if (target.variant === "Member") {
        this.#sends.set(`${target.interface}:${target.verb}`, target);
      }
    }
    effects.createsInstances.forEach((site) => this.#created.add(site));
    effects.context.forEach((context) =>
      this.#contextUses.set(context.variant, context)
    );
  }

  #frameValue(frame: Frame, id: number): Value | undefined {
    const type = id < frame.parameters.length
      ? frame.parameters[id]
      : frame.instructions[id - frame.parameters.length]?.result;
    return type === undefined ? undefined : { frame, id, type };
  }

  #child(result?: TypeId): Frame {
    const parent = this.#frame;
    if (this.#depth(this.#root) >= 12) {
      refuse(this.#node, "The function exceeds the core block nesting limit.");
    }
    const frame: Frame = {
      parent,
      parameters: [],
      instructions: [],
      arguments: [],
      result,
    };
    // Keep enclosing values as typed block arguments. A verifier refinement
    // applies to the exact argument slot passed by an if or switch.
    for (
      let id = 0;
      id < parent.parameters.length + parent.instructions.length;
      id++
    ) {
      const value = this.#frameValue(parent, id);
      if (!value) continue;
      frame.arguments.push(id);
      frame.parameters.push(value.type);
    }
    return frame;
  }

  #import(frame: Frame, value: Value): Value {
    if (value.frame === frame) return value;
    if (!frame.parent) {
      refuse(this.#node, "An SSA value escaped its lexical block.");
    }
    const parent = this.#import(frame.parent, value);
    const index = frame.arguments.indexOf(parent.id);
    if (index < 0) {
      refuse(this.#node, "The block uses a value defined after its entry.");
    }
    return { frame, id: index, type: value.type };
  }

  #block(frame: Frame, fallback: Exit): Block {
    if (
      frame.parameters.length + frame.instructions.length > 4096 ||
      this.#locals.length > 256
    ) {
      refuse(
        this.#node,
        "The function exceeds the core block or local-slot limit.",
      );
    }
    return {
      parameters: frame.parameters,
      instructions: frame.instructions,
      result: frame.result,
      exit: frame.exit ?? fallback,
    };
  }

  #arm(
    result: TypeId | undefined,
    run: () => Value | void,
  ): { arm: Arm; terminates: boolean } {
    const frame = this.#child(result ?? this.#unit());
    this.#frame = frame;
    try {
      let value = run();
      if (!frame.exit && !value) {
        if (result !== undefined) {
          refuse(this.#node, "A value-producing branch reached its end.");
        }
        value = this.literal({ variant: "Unit" });
      }
      const exit: Exit = {
        variant: "Yield",
        value: value ? this.slot(value) : undefined,
      };
      return {
        arm: { arguments: frame.arguments, body: this.#block(frame, exit) },
        terminates: frame.exit !== undefined,
      };
    } finally {
      this.#frame = frame.parent!;
    }
  }

  #emitOptional(
    operation: Operation,
    type: TypeId | undefined,
  ): Value | undefined {
    const value = this.emit(operation, type ?? this.#unit());
    if (type !== undefined) return value;
  }

  #if(
    condition: Value,
    result: TypeId | undefined,
    yes: () => Value | void,
    no: () => Value | void,
  ): Value | undefined {
    const left = this.#arm(result, yes);
    const right = this.#arm(result, no);
    const value = this.#emitOptional({
      variant: "If",
      condition: this.slot(condition),
      yes: left.arm,
      no: right.arm,
    }, result);
    if (left.terminates && right.terminates) {
      this.#fault("Unreachable after terminating branches.");
    }
    return value;
  }

  #switch(
    value: Value,
    type: TypeId | undefined,
    cases: ReadonlyMap<number, () => Value | void>,
    fallback?: () => Value | void,
  ): Value | undefined {
    const arms = new Map<number, Arm>();
    let terminates = true;
    for (const [tag, run] of cases) {
      const result = this.#arm(type, run);
      arms.set(tag, result.arm);
      terminates &&= result.terminates;
    }
    const otherwise = fallback && this.#arm(type, fallback);
    terminates &&= otherwise?.terminates ?? true;
    const result = this.#emitOptional({
      variant: "Switch",
      value: this.slot(value),
      arms,
      default: otherwise?.arm,
    }, type);
    if (terminates) this.#fault("Unreachable after terminating switch arms.");
    return result;
  }

  #inline(
    body: Body,
    args: readonly (Value | undefined)[],
    type: TypeId,
  ): Value {
    signature(this.#context, body, {
      parameters: args.flatMap((arg) => arg ? [arg.type] : []),
      result: type,
    });
    if (!ts.isBlock(body.body)) {
      this.#bindParameters(body, args);
      return this.expression(body.body, type);
    }
    const previous = this.#inlineReturn;
    const block = body.body;
    const { arm } = this.#arm(type, () => {
      this.#inlineReturn = this.#frame;
      try {
        this.#bindParameters(body, args);
        this.#statements(block.statements);
        if (!this.#frame.exit && this.#def(type).variant === "Unit") {
          return this.literal({ variant: "Unit" });
        }
      } finally {
        this.#inlineReturn = previous;
      }
    });
    return this.emit({ variant: "Block", arm }, type);
  }

  #depth(target: Frame): number {
    let depth = 0;
    for (
      let frame: Frame | undefined = this.#frame;
      frame;
      frame = frame.parent, depth++
    ) {
      if (frame === target) return depth;
    }
    return refuse(
      this.#node,
      "The branch target does not enclose the current block.",
    );
  }

  #target(
    target: Frame,
    kind: Branch["kind"]["variant"],
    value?: Value,
  ): Branch {
    const args = kind === "Continue"
      ? target.parameters.map((type, id) =>
        this.slot({ frame: target, id, type })
      )
      : value
      ? [this.slot(value)]
      : [];
    return {
      depth: this.#depth(target),
      kind: { variant: kind },
      arguments: args,
    };
  }

  #leave(target: Frame, kind: Branch["kind"]["variant"], value?: Value): void {
    if (kind === "Leave" && !value && target.result === this.#unit()) {
      value = this.literal({ variant: "Unit" });
    }
    this.#frame.exit = {
      variant: "Branch",
      target: this.#target(target, kind, value),
    };
  }

  #fault(reason: string | Value): void {
    this.#frame.exit = {
      variant: "Fault",
      reason: this.slot(
        typeof reason === "string" ? this.#string(reason) : reason,
      ),
    };
  }

  #loop(run: (loop: Frame) => void): void {
    const loop = this.#child(this.#unit());
    this.#frame = loop;
    this.#loopDepth++;
    try {
      run(loop);
      if (!loop.exit) this.#leave(loop, "Continue");
    } finally {
      this.#loopDepth--;
      this.#frame = loop.parent!;
    }
    this.#emitOptional({
      variant: "Loop",
      initial: loop.arguments,
      body: this.#block(loop, loop.exit!),
    }, undefined);
  }

  #iterate(
    array: Value,
    element: TypeId,
    run: (item: Value, index: Value, loop: Frame) => void,
    liveLength = false,
    reverse = false,
  ): void {
    const length = () =>
      this.emit(
        { variant: "ArrayLen", array: this.slot(array) },
        this.#int(),
      );
    const initialLength = liveLength ? undefined : length();
    const cursor = this.#local(
      this.#int(),
      this.literal({ variant: "Int", value: 0n }),
    );
    this.#loop((loop) => {
      const index = this.#load(cursor);
      const proceed = this.compare(
        index,
        initialLength ?? length(),
        "Less",
        this.#node,
      );
      this.#if(proceed, undefined, () => {
        const position = reverse
          ? this.#arithmetic(
            this.#arithmetic(
              initialLength!,
              this.literal({ variant: "Int", value: 1n }),
              ts.SyntaxKind.MinusToken,
              this.#node,
            ),
            index,
            ts.SyntaxKind.MinusToken,
            this.#node,
          )
          : index;
        const item = this.arrayIndex(array, position, element);
        this.#store(
          cursor,
          this.#arithmetic(
            index,
            this.literal({ variant: "Int", value: 1n }),
            ts.SyntaxKind.PlusToken,
            this.#node,
          ),
        );
        run(item, position, loop);
      }, () => this.#leave(loop, "Leave"));
    });
  }

  /** Executes local collection folds in declaration order. */
  statements(nodes: readonly ts.Statement[]): void {
    this.#statements(nodes);
  }

  #statements(nodes: readonly ts.Statement[]): void {
    for (const node of nodes) {
      if (this.#frame.exit) break;
      this.#statement(node);
    }
  }

  #variable(node: ts.VariableDeclaration, mutable: boolean): void {
    if (!node.initializer) {
      const name = node.name;
      const symbol = ts.isIdentifier(name) &&
        symbolAt(this.#context.checker, name);
      if (!mutable || !symbol || !node.type) {
        refuse(node, "An uninitialized local needs a declared mutable type.");
      }
      // Initializing a slot here would assign on paths where the source did
      // not. Leave its definite assignment to checked TS and the core.
      this.#bindings.set(symbol, this.#local(this.#authored(node)));
      return;
    }
    if (isFunctionValue(node.initializer)) {
      if (mutable || !ts.isIdentifier(node.name)) {
        refuse(node, "A helper must have a static name.");
      }
      return;
    }
    if (
      !mutable && ts.isIdentifier(node.name) &&
      this.#kind.variant === "Handler" &&
      this.#context.resolveSend?.(node.initializer)
    ) return;
    const desired = node.type ? this.#authored(node) : undefined;
    const value = this.expression(node.initializer, desired);
    this.#bindName(node.name, value, mutable);
  }

  #statement(node: ts.Statement): void {
    if (ts.isBlock(node)) this.#statements(node.statements);
    else if (ts.isVariableStatement(node)) {
      const flags = node.declarationList.flags;
      if (!(flags & ts.NodeFlags.BlockScoped) || flags & ts.NodeFlags.Using) {
        refuse(node, "Expected a const or let declaration.");
      }
      node.declarationList.declarations.forEach((decl) =>
        this.#variable(decl, !(flags & ts.NodeFlags.Const))
      );
    } else if (ts.isExpressionStatement(node)) this.expression(node.expression);
    else if (ts.isReturnStatement(node)) {
      const target = this.#inlineReturn;
      const type = target?.result ?? this.#returnType;
      const value = node.expression
        ? this.expression(node.expression, type)
        : this.#def(type).variant === "Unit"
        ? target ? this.literal({ variant: "Unit" }) : undefined
        : refuse(node, "The return must supply the declared result.");
      if (target) this.#leave(target, "Leave", value);
      else {this.#frame.exit = {
          variant: "Return",
          value: value && this.slot(value),
        };}
    } else if (ts.isThrowStatement(node)) {
      const thrown = unwrap(node.expression);
      let reason = node.expression;
      if (
        ts.isNewExpression(thrown) && thrown.arguments?.length === 1 &&
        symbolAt(this.#context.checker, thrown.expression)?.name === "Error" &&
        this.#context.symbols.librarySymbol(
          symbolAt(this.#context.checker, thrown.expression),
        )
      ) reason = thrown.arguments[0];
      this.#fault(this.expression(reason, this.#text()));
    } else if (ts.isIfStatement(node)) {
      this.#if(
        this.#truth(this.expression(node.expression), node.expression),
        undefined,
        () => this.#statement(node.thenStatement),
        () => {
          if (node.elseStatement) this.#statement(node.elseStatement);
        },
      );
    } else if (ts.isForStatement(node) || ts.isWhileStatement(node)) {
      this.#for(node);
    } else if (ts.isForOfStatement(node)) this.#forOf(node);
    else if (ts.isSwitchStatement(node)) this.#switchStatement(node);
    else if (ts.isBreakStatement(node) || ts.isContinueStatement(node)) {
      const breaking = ts.isBreakStatement(node);
      const target = breaking
        ? this.#controls.at(-1)?.break
        : this.#controls.findLast((control) => control.continue)?.continue;
      if (node.label || !target) {
        refuse(
          node,
          "The branch requires an enclosing unlabeled loop or switch.",
        );
      }
      this.#leave(target, "Leave");
    } else if (ts.isFunctionDeclaration(node)) {
      if (!node.body) refuse(node, "Expected a helper implementation.");
    } else if (!ts.isEmptyStatement(node)) {
      refuse(node, "This statement has no compiled-row lowering.");
    }
  }

  #for(node: ts.ForStatement | ts.WhileStatement): void {
    const initializer = ts.isForStatement(node) ? node.initializer : undefined;
    if (initializer) {
      if (ts.isVariableDeclarationList(initializer)) {
        if (
          !(initializer.flags & ts.NodeFlags.BlockScoped) ||
          initializer.flags & ts.NodeFlags.Using
        ) {
          refuse(initializer, "The loop needs const or let declarations.");
        }
        initializer.declarations.forEach((declaration) =>
          this.#variable(declaration, !(initializer.flags & ts.NodeFlags.Const))
        );
      } else this.expression(initializer);
    }
    const condition = ts.isForStatement(node)
      ? node.condition
      : node.expression;
    this.#loop((loop) => {
      const iteration = () => {
        const { arm } = this.#arm(undefined, () => {
          this.#withControl(
            { break: loop, continue: this.#frame },
            () => this.#statement(node.statement),
          );
        });
        this.#emitOptional({ variant: "Block", arm }, undefined);
        if (ts.isForStatement(node) && node.incrementor) {
          this.expression(node.incrementor);
        }
      };
      if (condition) {
        this.#if(
          this.#truth(this.expression(condition), condition),
          undefined,
          iteration,
          () => this.#leave(loop, "Leave"),
        );
      } else iteration();
    });
  }

  #forOf(node: ts.ForOfStatement): void {
    if (node.awaitModifier) {
      refuse(node.awaitModifier, "A loop cannot suspend.");
    }
    const array = this.expression(node.expression);
    const element = this.#arrayElement(array.type, node.expression);
    this.#iterate(array, element, (item, _, loop) => {
      const { arm } = this.#arm(undefined, () => {
        if (ts.isVariableDeclarationList(node.initializer)) {
          const [declaration] = node.initializer.declarations;
          this.#bindName(
            declaration.name,
            item,
            !(node.initializer.flags & ts.NodeFlags.Const),
          );
        } else this.#store(this.#assignmentTarget(node.initializer), item);
        this.#withControl(
          { break: loop, continue: this.#frame },
          () => this.#statement(node.statement),
        );
      });
      this.#emitOptional({ variant: "Block", arm }, undefined);
    }, true);
  }

  #withControl(control: Control, run: () => void): void {
    this.#controls.push(control);
    try {
      run();
    } finally {
      this.#controls.pop();
    }
  }

  #switchStatement(node: ts.SwitchStatement): void {
    const selector = this.expression(node.expression);
    const layout = this.#def(selector.type);
    const clauses = node.caseBlock.clauses;
    if (layout.variant === "Enum") {
      const cases = new Map<number, () => void>();
      let fallback: (() => void) | undefined;
      let breaks = false;
      const result = this.#arm(undefined, () => {
        const target = this.#frame;
        const run = (index: number) => () =>
          this.#withControl(
            { break: target },
            () =>
              this.#statements(
                clauses.slice(index).flatMap((
                  clause,
                ) => [...clause.statements]),
              ),
          );
        clauses.forEach((clause, index) => {
          if (ts.isDefaultClause(clause)) fallback = run(index);
          else {
            const value = unwrap(clause.expression);
            const tag = ts.isStringLiteralLike(value)
              ? [...layout.cases].find(([, name]) => name === value.text)?.[0]
              : undefined;
            if (tag === undefined || cases.has(tag)) {
              refuse(clause, "The case must name a distinct enum arm.");
            }
            cases.set(tag, run(index));
          }
        });
        if (!fallback && cases.size !== layout.cases.size) fallback = () => {};
        for (const clause of clauses) {
          const visit = (child: ts.Node): void => {
            if (ts.isBreakStatement(child)) breaks = true;
            if (
              !ts.isIterationStatement(child, false) &&
              !ts.isSwitchStatement(child) && !ts.isFunctionLike(child)
            ) ts.forEachChild(child, visit);
          };
          clause.statements.forEach(visit);
        }
        this.#switch(selector, undefined, cases, fallback);
      });
      this.#emitOptional({ variant: "Block", arm: result.arm }, undefined);
      if (result.terminates && !breaks) {
        this.#fault("Unreachable after a terminating switch.");
      }
      return;
    }
    // The tests run in source order. After matching, subsequent case bodies
    // run without re-evaluating their tests, including a default in the middle.
    const { arm } = this.#arm(undefined, () => {
      const target = this.#frame;
      const matched = this.#local(
        this.#int(),
        this.literal({ variant: "Int", value: -1n }),
      );
      const none = this.literal({ variant: "Int", value: -1n });
      clauses.forEach((clause, index) => {
        if (!ts.isCaseClause(clause)) return;
        this.#if(
          this.compare(this.#load(matched), none, "Equal", clause),
          undefined,
          () => {
            const test = this.compare(
              selector,
              this.expression(clause.expression, selector.type),
              "Equal",
              clause,
            );
            this.#if(test, undefined, () =>
              this.#store(
                matched,
                this.literal({ variant: "Int", value: BigInt(index) }),
              ), () => {});
          },
          () => {},
        );
      });
      const fallback = clauses.findIndex(ts.isDefaultClause);
      if (fallback >= 0) {
        this.#if(
          this.compare(this.#load(matched), none, "Equal", node),
          undefined,
          () =>
            this.#store(
              matched,
              this.literal({ variant: "Int", value: BigInt(fallback) }),
            ),
          () => {},
        );
      }
      clauses.forEach((clause, index) => {
        const candidate = this.#load(matched);
        this.#if(
          this.compare(candidate, none, "NotEqual", clause),
          undefined,
          () => {
            this.#if(
              this.compare(
                candidate,
                this.literal({ variant: "Int", value: BigInt(index) }),
                "LessEqual",
                clause,
              ),
              undefined,
              () =>
                this.#withControl(
                  { break: target },
                  () => this.#statements(clause.statements),
                ),
              () => {},
            );
          },
          () => {},
        );
      });
    });
    this.#emitOptional({ variant: "Block", arm }, undefined);
  }
}

/** Recognizes a callable initializer that is compiled at each static use. */
function isFunctionValue(node: ts.Expression): boolean {
  const value = unwrap(node);
  return ts.isArrowFunction(value) || ts.isFunctionExpression(value);
}
