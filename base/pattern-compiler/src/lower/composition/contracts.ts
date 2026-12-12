/** Interns minimum interfaces for values passed between compiled patterns. */
import ts from "typescript";
import type { Symbols } from "../../check/symbols.ts";
import type {
  ContractField,
  ContractQuery,
  ContractVerb,
  MinimumInterface,
  TypeDef,
} from "../../plan/schema.ts";
import { brand, properties, typeArguments } from "../declarations/source.ts";
import { canonicalKey } from "../declarations/policies.ts";

/** Builds contracts using the same type table as their local references. */
export function contracts(
  symbols: Symbols,
  intern: (type: ts.Type, node: ts.Node) => number,
  types: readonly TypeDef[],
  add: (type: TypeDef) => number,
) {
  const { checker } = symbols;
  const ids = new Map<string, number>();
  const typeIds = new Map<ts.Type, number>();
  const table = new Map<number, MinimumInterface>();
  const fields = (
    type: ts.Type | undefined,
    node: ts.Node,
    callables?: {
      verbs: Map<number, ContractVerb>;
      queries: Map<number, ContractQuery>;
    },
  ) => {
    const result = new Map<number, ContractField>();
    if (type) {
      for (const field of properties({ type, node }, symbols)) {
        const actual = checker.getNonNullableType(field.type);
        const signatures = actual.getCallSignatures();
        if (signatures.length && !symbols.isType(actual, "PatternRef")) {
          const [signature] = signatures;
          const name = { current: field.name, former: new Set<string>() };
          if (
            !callables || field.optional || signatures.length !== 1 ||
            signature.typeParameters || signature.thisParameter ||
            signature.parameters.some((p) =>
              p.valueDeclaration && ts.isParameter(p.valueDeclaration) &&
              p.valueDeclaration.dotDotDotToken
            )
          ) {
            throw new Error(
              "Unsupported minimum interface callable " + field.name + ".",
            );
          }
          const result = signature.getReturnType();
          if (brand(actual, "verb", symbols)) {
            if (
              signature.parameters.length !== 1 ||
              !(result.flags & ts.TypeFlags.Void)
            ) throw new Error("A verb needs one event and a void result.");
            const event = checker.getTypeOfSymbol(signature.parameters[0]);
            const layout = event.flags & ts.TypeFlags.Void
              ? undefined
              : types[intern(event, field.node)];
            if (layout && layout.variant !== "Record") {
              throw new Error("A verb event needs a record.");
            }
            callables.verbs.set(callables.verbs.size, {
              name,
              argumentRowType: add({
                variant: "Row",
                fields: layout?.fields ?? new Map(),
              }),
              result: add({ variant: "Unit" }),
              callerRequirements: undefined,
            });
          } else {
            const output = types[intern(result, field.node)];
            if (output.variant !== "Array") {
              throw new Error(
                "A minimum interface query must return a collection.",
              );
            }
            callables.queries.set(callables.queries.size, {
              name,
              rowType: output.element,
              parameters: signature.parameters.map((param, id) => ({
                id,
                ty: intern(checker.getTypeOfSymbol(param), field.node),
                optional: !!(param.flags & ts.SymbolFlags.Optional) ||
                  !!(param.valueDeclaration &&
                    ts.isParameter(param.valueDeclaration) &&
                    param.valueDeclaration.questionToken),
                source: { variant: "Caller" },
              })),
            });
          }
          continue;
        }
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
    const prior = typeIds.get(type);
    if (prior !== undefined) return { id: prior };
    const args = typeArguments(type, checker);
    const signature = type.getCallSignatures()[0];
    const input = signature && args[0];
    const output = signature ? args[1] : args[0];
    const verbs = new Map<number, ContractVerb>();
    const queries = new Map<number, ContractQuery>();
    const contract: MinimumInterface = {
      inputs: fields(input, node),
      outputs: fields(output, node, { verbs, queries }),
      verbs,
      queries,
      allowSkip: false,
    };
    const key = canonicalKey(contract);
    const id = ids.get(key) ?? ids.size;
    typeIds.set(type, id);
    ids.set(key, id);
    table.set(id, contract);
    return { id };
  }
  return {
    table,
    resolve,
    register: (type: ts.Type, id: number) => typeIds.set(type, id),
  };
}
