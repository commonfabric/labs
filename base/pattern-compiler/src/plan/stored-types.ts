/** Stored-type reachability checks for canonical executable frames. */

import type {
  ExecutablePlan,
  FieldType,
  MinimumInterface,
  Operator,
  Parameter,
  TemplateNode,
  TypeDef,
  TypeId,
} from "./schema.ts";

/**
 * Returns a function-local type reachable from a stored schema or a query
 * edge. The whole-plan verifier owns checks for dangling references.
 */
export function findFunctionLocalType(
  plan: ExecutablePlan,
): TypeId | undefined {
  if (!plan.types.some((type) => type.variant === "FunctionLocal")) {
    return undefined;
  }

  const pending: TypeId[] = [];
  const visited = new Uint8Array(plan.types.length);
  const visit = (id: TypeId) => {
    if (id < plan.types.length && !visited[id]) {
      visited[id] = 1;
      pending.push(id);
    }
  };
  const visitFields = (fields: ReadonlyMap<number, FieldType>) => {
    for (const field of fields.values()) visit(field.ty);
  };
  const visitParameters = (parameters: readonly Parameter[]) => {
    for (const parameter of parameters) visit(parameter.ty);
  };
  const visitOperator = (operator: Operator) => {
    if ("from" in operator) visit(operator.from.rowType);
    if (operator.variant === "Join") {
      visit(operator.left.rowType);
      visit(operator.right.rowType);
    }
    if (
      operator.variant === "Union" || operator.variant === "Apply" ||
      operator.variant === "ApplyWithArguments"
    ) {
      for (const source of operator.sources) visit(source.rowType);
    }
    if (operator.variant === "IndexedSearch") {
      visit(operator.rows);
      for (const source of operator.sources) visit(source.from.rowType);
    }
  };
  const visitContract = (contract: MinimumInterface) => {
    for (const field of contract.inputs.values()) visit(field.ty.ty);
    for (const field of contract.outputs.values()) visit(field.ty.ty);
    for (const query of contract.queries.values()) {
      visit(query.rowType);
      visitParameters(query.parameters);
    }
    for (const verb of contract.verbs.values()) {
      visit(verb.argumentRowType);
      visit(verb.result);
    }
  };

  plan.types.forEach((type, id) => {
    if (type.variant === "Row" || type.variant === "Reference") visit(id);
  });
  for (const relation of plan.relations.values()) {
    visit(relation.rowType);
    for (const field of relation.fields.values()) visit(field.ty.ty);
  }
  for (const input of plan.inputs.values()) {
    visit(input.ty);
    if (input.kind.variant === "Query") visitParameters(input.kind.parameters);
  }
  for (const query of plan.queries.values()) {
    visitParameters(query.parameters);
    for (const node of query.nodes) {
      visit(node.rowType);
      visitOperator(node.operator);
    }
    visit(query.output.rowType);
  }
  for (const view of plan.views.values()) visit(view.rowType);
  for (const constant of plan.constants) {
    if (constant.variant === "Value") visit(constant.ty);
  }
  for (const handler of plan.handlers.values()) {
    visit(handler.argumentRowType);
    visit(handler.result);
  }
  for (const effect of plan.effects.values()) visit(effect.response);
  for (const template of plan.templates.values()) {
    for (const hole of template.holes.values()) visit(hole.ty);
    const nodes: TemplateNode[] = [template.root];
    while (nodes.length !== 0) {
      const node = nodes.pop()!;
      if (node.variant === "Element" || node.variant === "Component") {
        for (const event of node.events.values()) visit(event.argumentRowType);
      }
      if ("children" in node) {
        for (const child of node.children) nodes.push(child);
      }
    }
  }
  for (const output of plan.interface.outputs.values()) {
    visit(output.rowType);
    for (const field of output.fields.values()) visit(field.ty.ty);
  }
  for (const query of plan.interface.queries.values()) {
    visit(query.rowType);
    visitParameters(query.parameters);
  }
  for (const verb of plan.interface.verbs.values()) {
    visit(verb.argumentRowType);
    visit(verb.result);
  }
  for (const contract of plan.interface.provides.values()) {
    visitContract(contract);
  }
  for (const contract of plan.interface.requires.values()) {
    visitContract(contract);
  }

  while (pending.length !== 0) {
    const id = pending.pop()!;
    const type: TypeDef = plan.types[id];
    switch (type.variant) {
      case "FunctionLocal":
        return id;
      case "Record":
      case "Row":
        visitFields(type.fields);
        break;
      case "Union":
        for (const member of type.cases.values()) visit(member);
        break;
      case "Array":
      case "Set":
        visit(type.element);
        break;
      case "Optional":
      case "Available":
        visit(type.value);
        break;
      case "Map":
        visit(type.key);
        visit(type.value);
        break;
      case "Signature":
        for (const parameter of type.parameters) visit(parameter);
        visit(type.result);
        break;
      case "Reference": {
        const kind = type.kind;
        if ("rowType" in kind) visit(kind.rowType);
        else if ("signature" in kind) visit(kind.signature);
        else if (kind.variant === "PerRowRef") visit(kind.owner);
        break;
      }
    }
  }
  return undefined;
}
