/** Selects the state and handler bindings belonging to one pattern in a module. */
import ts from "typescript";
import { bodyOf, resolveValue, symbolAt, walk } from "../../check/symbols.ts";
import type { LoweredDeclarations } from "../declarations/mod.ts";
import type { Binding, ContractField } from "../../plan/schema.ts";
import type { assembly } from "../assembly.ts";
import { parameterPath } from "../bindings.ts";
import { childPath } from "../declarations/types.ts";
import type {
  LoweredSubPatternBinding,
  ViewLowerContext,
} from "../views/context.ts";
import { lowerQuery } from "../expressions/mod.ts";
import { refuse } from "../expressions/context.ts";

/** Share the provider's row layout when a child consumes a projected array.
 * The consumer reads the binding instead of scanning an unrelated local table.
 */
export function bindProviderTypes(declarations: LoweredDeclarations) {
  const { symbols, types, inputs } = declarations;
  const { checker } = symbols.authoring;
  const patterns = [...symbols.patterns.values()];
  const supplied = new Map<number, number>();
  for (const parent of patterns) {
    const owner = bodyOf(checker, parent.call.arguments[0])!;
    walk(owner.body, (node) => {
      if (!ts.isJsxSelfClosingElement(node) && !ts.isJsxOpeningElement(node)) {
        return;
      }
      if (ts.isJsxNamespacedName(node.tagName)) return;
      const factory = resolveValue(checker, node.tagName);
      const child = patterns.find((p) => p.call === factory);
      if (!child) return;
      for (const attr of node.attributes.properties) {
        if (
          !ts.isJsxAttribute(attr) || !attr.initializer ||
          !ts.isJsxExpression(attr.initializer)
        ) continue;
        const expr = attr.initializer.expression;
        const id = symbols.inputByPath.get(
          childPath(child.path, attr.name.getText()),
        );
        if (!expr || id === undefined) continue;
        const input = inputs.get(id)!;
        const ref = types[input.ty];
        if (
          ref.variant !== "Reference" ||
          (ref.kind.variant !== "Collection" && ref.kind.variant !== "Writable")
        ) {
          continue;
        }
        const path = parameterPath(checker, expr, owner.parameters[0])?.reduce(
          childPath,
          parent.path,
        );
        const source = path && symbols.inputByPath.get(path);
        const actual = typeof source === "number"
          ? inputs.get(source)!.ty
          : declarations.internType(
            checker.getTypeAtLocation(expr),
            expr,
            parent.path + "/expression",
          );
        const target = types[actual];
        if (ref.kind.variant === "Collection" && target.variant !== "Array") {
          continue;
        }
        if (
          ref.kind.variant === "Writable" &&
          (target.variant !== "Reference" || target.kind.variant !== "Writable")
        ) refuse(attr, "A writable input needs a field reference.");
        if (supplied.has(id) && supplied.get(id) !== actual) {
          refuse(
            attr,
            "The child input has incompatible provider row layouts.",
          );
        }
        supplied.set(id, actual);
      }
    });
  }
  for (const [id, ty] of supplied) {
    const input = inputs.get(id)!;
    inputs.set(id, {
      ...input,
      ty,
      kind: types[ty].variant === "Array" ? { variant: "Value" } : input.kind,
    });
  }
}

/** Optional references have a separate presence bit. The core only accepts
 * authenticated reference parameters for FieldGet and FieldSet.
 */
export function addPresenceInputs(declarations: LoweredDeclarations) {
  const { symbols, inputs, types } = declarations;
  for (const pattern of symbols.patterns.values()) {
    for (const prop of pattern.state.type.getProperties()) {
      if (!(prop.flags & ts.SymbolFlags.Optional)) {
        continue;
      }
      const path = childPath(pattern.path, prop.name);
      const id = symbols.inputByPath.get(path);
      const presence = symbols.handlerStateByPath.get(path);
      if (id === undefined || presence === undefined) continue;
      const ref = types[inputs.get(id)!.ty];
      if (
        ref.variant !== "Reference" || ref.kind.variant !== "Writable"
      ) continue;
      const ty = declarations.internTypeDef({ variant: "Bool" });
      inputs.set(presence, {
        ty,
        kind: { variant: "Value" },
        default: declarations.internConstant({
          variant: "Value",
          ty,
          value: { variant: "Bool", value: false },
        }),
        requiresIntegrity: undefined,
      });
    }
  }
}

/** Resolves handlers reachable through immutable bindings, including sends. */
export function specialize(declarations: LoweredDeclarations, path: string) {
  const { symbols } = declarations;
  const { checker } = symbols.authoring;
  const pattern = symbols.patterns.get(path)!;
  const root = bodyOf(checker, pattern.call.arguments[0])!;
  const handlers = new Map<number, ts.CallExpression>();
  const selected = new Map<number, ReadonlyMap<string, string>>();
  const seen = new Set<ts.Node>();
  function visit(node: ts.Node) {
    if (seen.has(node)) return;
    seen.add(node);
    walk(node, (part) => {
      if (!ts.isCallExpression(part)) return;
      const factory = resolveValue(checker, part.expression);
      const id = [...symbols.handlerCalls].find(([, call]) => call === factory)
        ?.[0];
      if (id !== undefined) {
        const call = symbols.handlerCalls.get(id)!;
        handlers.set(id, call);
        const state = part.arguments[0];
        if (state && ts.isObjectLiteralExpression(state)) {
          const fields = new Map<string, string>();
          for (const property of state.properties) {
            if (
              !ts.isPropertyAssignment(property) &&
              !ts.isShorthandPropertyAssignment(property)
            ) refuse(property, "Use named state bindings.");
            const value = ts.isPropertyAssignment(property)
              ? property.initializer
              : property.name;
            const binding = parameterPath(checker, value, root.parameters[0]);
            if (binding?.length !== 1) {
              refuse(value, "Expected a direct input reference.");
            }
            fields.set(property.name.getText(), binding[0]);
          }
          const previous = selected.get(id);
          if (
            previous &&
            (previous.size !== fields.size ||
              [...fields].some(([key, field]) => previous.get(key) !== field))
          ) refuse(state, "A handler cannot have conflicting state bindings.");
          selected.set(id, fields);
        }
        visit(call);
      } else if (
        ts.isFunctionDeclaration(factory) || ts.isArrowFunction(factory) ||
        ts.isFunctionExpression(factory)
      ) visit(factory);
    });
  }
  visit(root);
  if (symbols.patterns.size === 1) {
    return { ...declarations, symbols: { ...symbols, selected } };
  }
  const inputs = new Map(declarations.inputs);
  for (const [key, id] of symbols.inputByPath) {
    if (!key.startsWith(path + ".")) {
      inputs.delete(id);
      const internal = symbols.handlerStateByPath.get(key);
      if (internal !== undefined) inputs.delete(internal);
    }
  }
  const layouts = new Map<number, number>();
  for (const [key, id] of symbols.inputByPath) {
    const input = inputs.get(id);
    const relation = symbols.relationByPath.get(key);
    if (!input || input.default !== undefined || relation === undefined) {
      continue;
    }
    const shape = declarations.types[input.ty];
    if (shape.variant === "Array") {
      const old = declarations.internTypeDef({
        variant: "Reference",
        kind: { variant: "RowRef", rowType: symbols.rowTypes.get(relation)! },
      });
      layouts.set(old, shape.element);
      layouts.set(
        declarations.internTypeDef({ variant: "Array", element: old }),
        input.ty,
      );
    }
  }
  return {
    ...declarations,
    internType: (type: ts.Type, node?: ts.Node) => {
      const id = declarations.internType(type, node, path + "/expression");
      return layouts.get(id) ?? id;
    },
    inputs,
    relations: new Map(declarations.relations),
    symbols: { ...symbols, handlerCalls: handlers, selected },
  };
}

type Application = Parameters<ViewLowerContext["bindSubPattern"]>;

/** Collects column captures on the template that owns the application. */
export function bindApplication(
  state: ReturnType<typeof assembly>,
  declarations: LoweredDeclarations,
  tag: Application[0],
  attributes: Application[1],
  scope: Application[2],
  column: (
    value: ts.Expression,
    type: number,
    bind: (binding: Binding) => void,
  ) => void,
): LoweredSubPatternBinding | undefined {
  const { context, subPlans, requires, links } = state;
  const patterns = [...declarations.symbols.patterns.values()];
  if (ts.isJsxNamespacedName(tag)) return;
  const target = resolveValue(context.checker, tag);
  const index = patterns.findIndex(({ call }) => call === target);
  const child = patterns[index];
  if (!child) {
    if (!scope.item || !ts.isPropertyAccessExpression(tag)) return;
    const { query, callback } = scope.item;
    const map = callback.parent;
    if (
      !ts.isCallExpression(map) ||
      !ts.isPropertyAccessExpression(map.expression)
    ) return;
    const source = map.expression.expression;
    const relation = context.resolveRelation(source);
    if (!relation) return;
    const row = context.typeDef(relation.rowType);
    if (row.variant !== "Reference" || row.kind.variant !== "RowRef") return;
    const rowType = row.kind.rowType;
    let application: LoweredSubPatternBinding | undefined;
    const lowered = lowerQuery({
      ...context,
      resolveRelation(node) {
        const binding = context.resolveRelation(node);
        return binding?.relation === relation.relation
          ? { ...binding, rowType }
          : binding;
      },
      addPerRowRef(_element, owner, site, field) {
        const ref = context.typeDef(field.typeId);
        if (
          ref.variant !== "Reference" || ref.kind.variant !== "PatternRef"
        ) refuse(tag, "Expected a row pattern reference.");
        const id = ref.kind.interface;
        const contract = requires.get(id)!;
        const bindings = new Map<number, Binding>();
        for (const attr of attributes) {
          const input = [...contract.inputs].find(([, f]) =>
            f.name.current === attr.name.getText()
          );
          const expr = attr.initializer &&
            ts.isJsxExpression(attr.initializer) && attr.initializer.expression;
          if (
            !input || !expr || !ts.isPropertyAccessExpression(expr) ||
            symbolAt(context.checker, expr.expression) !==
              symbolAt(context.checker, tag.expression)
          ) refuse(attr, "Expected an input from the owning row.");
          const field = context.resolveField?.(rowType, expr.name.text);
          if (!field) refuse(expr, "Missing owner field.");
          bindings.set(input[0], { variant: "Column", field: field.fieldId });
        }
        const subPlan = subPlans.size;
        state.queries.set(query, owner);
        subPlans.set(subPlan, {
          site,
          target: { variant: "Reference", interface: id },
          bindings,
          mode: { variant: "PerRow", query },
        });
        application = { variant: "PerRowRef", subPlan, bindings: new Map() };
        return {
          subPlan,
          rowType: context.internTypeDef({
            variant: "Reference",
            kind: {
              variant: "PerRowRef",
              interface: id,
              owner: relation.rowType,
            },
          }),
        };
      },
    }, map);
    if (!lowered.value) refuse(tag, lowered.diagnostics[0].message);
    return application;
  }
  if (scope.item) {
    const owner = context.typeDef(
      context.internType(
        context.checker.getTypeAtLocation(scope.item.callback.parameters[0]),
      ),
    );
    if (owner.variant !== "Reference" || owner.kind.variant !== "RowRef") {
      refuse(tag, "A per-row child needs a stored owner row.");
    }
  }
  const inputs = new Map<number, ContractField>();
  const bindings = new Map<number, Binding>();
  for (const attribute of attributes) {
    const name = attribute.name.getText();
    const id = declarations.symbols.inputByPath.get(
      childPath(child.path, name),
    );
    if (id === undefined) refuse(attribute, "Unknown child input.");
    const init = attribute.initializer;
    const value = init && ts.isJsxExpression(init) ? init.expression : init;
    if (!value || !ts.isExpression(value)) {
      refuse(attribute, "Expected a child input expression.");
    }
    const input = context.resolveInput?.(value);
    const ty = input
      ? declarations.inputs.get(input.input)!.ty
      : context.internType(context.checker.getTypeAtLocation(value));
    inputs.set(id, {
      name: { current: name, former: new Set() },
      ty: {
        ty,
        optional: !input && scope.guards.length > 0,
        requiresIntegrity: undefined,
      },
    });
    const presence = declarations.symbols.handlerStateByPath.get(
      childPath(child.path, name),
    );
    const bit = presence !== undefined &&
      declarations.symbols.contracts.table.get(
        state.installed.get(child.call)!.id,
      )?.inputs.get(presence);
    if (bit && presence !== undefined) {
      inputs.set(presence, bit);
      bindings.set(presence, {
        variant: "Constant",
        constant: context.internConstant({
          variant: "Value",
          ty: bit.ty.ty,
          value: { variant: "Bool", value: true },
        }),
      });
    }
    if (input) bindings.set(id, { variant: "Input", input: input.input });
    else column(value, ty, (binding) => bindings.set(id, binding));
  }
  const subPlan = subPlans.size;
  const contract = state.installed.get(child.call)!.id;
  const provided = declarations.symbols.contracts.table.get(contract)!;
  for (const [id, field] of inputs) {
    if (provided.inputs.get(id)?.ty.ty !== field.ty.ty) {
      refuse(
        tag,
        "Incompatible child input layout for " + field.name.current + ".",
      );
    }
  }
  for (const [id, field] of provided.inputs) {
    if (!field.ty.optional && !inputs.has(id)) {
      refuse(tag, "Missing child input " + field.name.current + ".");
    }
  }
  for (const [id, prior] of requires.get(contract)?.inputs ?? []) {
    if (!inputs.has(id) || prior.ty.optional) inputs.set(id, prior);
  }
  requires.set(contract, {
    inputs,
    outputs: new Map(),
    queries: new Map(),
    verbs: new Map(),
    allowSkip: false,
  });
  const mode = scope.item
    ? { variant: "PerRow" as const, query: scope.item.query }
    : { variant: "Once" as const };
  subPlans.set(subPlan, {
    target: { variant: "Plan", hash: state.installed.get(child.call)!.hash },
    mode,
    site: context.resolveSiteId(tag.parent, "application"),
    bindings: scope.item ? bindings : new Map(),
  });
  links.set(subPlan, child.path);
  return { variant: mode.variant, subPlan, bindings };
}
