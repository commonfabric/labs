/** Turns a typed value into text, in the pattern language and in JavaScript. */

import ts from "typescript";

/**
 * Text that distinguishes the zeros, which `String` does not. The compiled
 * case and the expected text both use it.
 */
export const numberText =
  `function numberText(n: number): string { return n === 0 && 1 / n < 0 ? "-0" : String(n); }`;

const flags = ts.TypeFlags;

/** Raised where no expression of the language can show a type's values. */
export class UnobservableType extends Error {}

/**
 * Writes an expression of type `string` that shows the value of `value`, which
 * has type `type`. An array states its length so that an empty one differs
 * from one holding an empty string.
 */
export function textExpression(
  checker: ts.TypeChecker,
  type: ts.Type,
  value: string,
  depth = 0,
): string {
  const part = (type: ts.Type, value: string) =>
    textExpression(checker, type, value, depth + 1);
  if (type.isUnion() && !(type.flags & flags.Boolean)) {
    for (
      const [flag, name] of [
        [flags.Undefined, "undefined"],
        [flags.Null, "null"],
      ] as const
    ) {
      const rest = type.types.filter((member) => !(member.flags & flag));
      if (rest.length === type.types.length) continue;
      if (rest.some((member) => member.flags & flags.Null)) {
        throw new UnobservableType(checker.typeToString(type));
      }
      const shown = part(checker.getNonNullableType(type), value);
      return `(${value} === ${name} ? "${name}" : ${shown})`;
    }
    const kinds = new Map<string, ts.Type>();
    for (const member of type.types) {
      const kind = scalarKind(member);
      if (!kind) {
        throw new UnobservableType(checker.typeToString(type));
      }
      kinds.set(kind, member);
    }
    const [[, last], ...others] = [...kinds].reverse();
    return others.reduce(
      (rest, [kind, member]) =>
        `(typeof ${value} === "${kind}" ? ${part(member, value)} : ${rest})`,
      part(last, value),
    );
  }
  switch (scalarKind(type)) {
    case "string":
      return value;
    case "number":
      return `numberText(${value})`;
    case "boolean":
    case "bigint":
      return `String(${value})`;
  }
  if (type.flags & flags.Undefined) return `"undefined"`;
  if (checker.isTupleType(type)) {
    return checker.getTypeArguments(type as ts.TypeReference)
      .map((item, i) => part(item, `${value}[${i}]`)).join(` + "&" + `);
  }
  if (checker.isArrayType(type)) {
    const item = `item${depth}`;
    const element = checker.getTypeArguments(type as ts.TypeReference)[0];
    return `(String(${value}.length) + ":" + ${value}.map((${item}) => ${
      part(element, item)
    }).join("|"))`;
  }
  const fields = type.getProperties();
  if (type.flags & (flags.Object | flags.Intersection) && fields.length) {
    return `(${
      fields.map((field) =>
        part(checker.getTypeOfSymbol(field), `${value}.${field.name}`)
      ).join(` + "&" + `)
    })`;
  }
  throw new UnobservableType(checker.typeToString(type));
}

function scalarKind(type: ts.Type) {
  if (type.flags & flags.StringLike) return "string";
  if (type.flags & flags.NumberLike) return "number";
  if (type.flags & flags.BooleanLike) return "boolean";
  if (type.flags & flags.BigIntLike) return "bigint";
}

/** Evaluates TypeScript source as a script body and answers its result. */
export function evaluateScript(
  source: string,
  inputs: Readonly<Record<string, unknown>> = {},
): unknown {
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ESNext },
  });
  return new Function(...Object.keys(inputs), outputText)(
    ...Object.values(inputs),
  );
}
