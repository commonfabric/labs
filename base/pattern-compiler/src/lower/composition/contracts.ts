/** Interns minimum interfaces for values passed between compiled patterns. */
import ts from "typescript";
import type { Symbols } from "../../check/symbols.ts";
import type { ContractField, MinimumInterface } from "../../plan/schema.ts";
import { properties, typeArguments } from "../declarations/source.ts";
import { canonicalKey } from "../declarations/policies.ts";

/** Builds contracts using the same type table as their local references. */
export function contracts(
  symbols: Symbols,
  intern: (type: ts.Type, node: ts.Node) => number,
) {
  const { checker } = symbols;
  const ids = new Map<string, number>();
  const types = new Map<ts.Type, number>();
  const table = new Map<number, MinimumInterface>();
  const fields = (type: ts.Type | undefined, node: ts.Node) => {
    const result = new Map<number, ContractField>();
    if (type) {
      for (const field of properties({ type, node }, symbols)) {
        if (field.type.getCallSignatures().length) continue;
        result.set(result.size, {
          name: { current: field.name, former: new Set() },
          ty: {
            ty: intern(checker.getNonNullableType(field.type), field.node),
            optional: field.optional,
            requiresIntegrity: undefined,
          },
        });
      }
    }
    return result;
  };
  function resolve(type: ts.Type, node: ts.Node) {
    const prior = types.get(type);
    if (prior !== undefined) return { id: prior };
    const args = typeArguments(type, checker);
    const signature = type.getCallSignatures()[0];
    const input = signature && args[0];
    const output = signature ? args[1] : args[0];
    const contract: MinimumInterface = {
      inputs: fields(input, node),
      outputs: fields(output, node),
      verbs: new Map(),
      queries: new Map(),
      allowSkip: false,
    };
    const key = canonicalKey(contract);
    const id = ids.get(key) ?? ids.size;
    types.set(type, id);
    ids.set(key, id);
    table.set(id, contract);
    return { id };
  }
  return {
    table,
    resolve,
    register: (type: ts.Type, id: number) => types.set(type, id),
  };
}
