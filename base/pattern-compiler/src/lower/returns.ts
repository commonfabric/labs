/** Resolves complete pattern return records before lowering any handlers or views. */

import ts from "typescript";

import {
  type Body,
  resolveValue,
  symbolAt,
  unwrap,
  walk,
} from "../check/symbols.ts";
import type { LoweredDeclarations } from "./declarations/mod.ts";
import { childPath } from "./declarations/types.ts";
import { refuse } from "./expressions/context.ts";
import { nameOf, singleResult } from "./expressions/syntax.ts";

/** Pairs each export's expressions, leaving an absent arm undefined. */
export function patternReturns(
  declarations: LoweredDeclarations,
  path: string,
  body: Body,
) {
  const pattern = declarations.symbols.patterns.get(path)!;
  const checker = declarations.symbols.authoring.checker;
  const readRecord = (record: ts.ObjectLiteralExpression) => {
    const exports = new Map<string, ts.Expression>();
    let ui: ts.Expression | undefined;
    for (const property of record.properties) {
      if (
        !ts.isPropertyAssignment(property) &&
        !ts.isShorthandPropertyAssignment(property)
      ) {
        refuse(
          property,
          "Pattern exports require statically named properties.",
        );
      }
      const value = ts.isPropertyAssignment(property)
        ? property.initializer
        : property.name;
      const key = property.name;
      if (
        ts.isComputedPropertyName(key) &&
        declarations.symbols.authoring.isNamed(
          symbolAt(checker, key.expression),
          "UI",
        )
      ) {
        if (ui) refuse(key, "The pattern declares more than one UI export.");
        ui = value;
        continue;
      }
      const name = nameOf(key);
      if (name === undefined || exports.has(name)) {
        refuse(key, "A pattern export needs a unique static name.");
      }
      exports.set(name, value);
    }
    return { exports, ui };
  };
  const last = ts.isBlock(body.body) ? body.body.statements.at(-1) : undefined;
  const expression = singleResult(body.body) ??
    (last && ts.isReturnStatement(last) ? last.expression : undefined);
  if (!expression) refuse(body.body, "A pattern body must return a record.");
  let early: {
    condition: ts.Expression;
    fallback: ReturnType<typeof readRecord>;
  } | undefined;
  const absent = (expr: ts.Expression) =>
    ts.isIdentifier(expr) && expr.text === "undefined" &&
    !!(checker.getTypeAtLocation(expr).flags & ts.TypeFlags.Undefined);
  if (ts.isBlock(body.body)) {
    checkInitializers(checker, body.body, expression);
    for (const statement of body.body.statements.slice(0, -1)) {
      if (
        !early && ts.isIfStatement(statement) && !statement.elseStatement &&
        ts.isReturnStatement(statement.thenStatement) &&
        statement.thenStatement.expression
      ) {
        const fallback = unwrap(statement.thenStatement.expression);
        const test = statement.expression;
        if (
          ts.isObjectLiteralExpression(fallback) &&
          ts.isBinaryExpression(test) &&
          test.operatorToken.kind === ts.SyntaxKind.EqualsEqualsEqualsToken &&
          absent(test.right)
        ) {
          const guarded = resolveValue(checker, test.left);
          if (
            ts.isConditionalExpression(guarded) && absent(guarded.whenFalse) &&
            ts.isObjectLiteralExpression(guarded.whenTrue)
          ) {
            early = {
              condition: guarded.condition,
              fallback: readRecord(fallback),
            };
            continue;
          }
        }
      }
      if (
        !ts.isVariableStatement(statement) &&
        !ts.isFunctionDeclaration(statement) &&
        !ts.isEmptyStatement(statement) && !ts.isForOfStatement(statement)
      ) {
        refuse(
          statement,
          "Use declarations followed by a single pattern result.",
        );
      }
      if (
        ts.isVariableStatement(statement) &&
        !(statement.declarationList.flags & ts.NodeFlags.Const)
      ) {
        refuse(statement, "Use immutable bindings in a pattern body.");
      }
    }
  }
  const record = resolveValue(checker, expression);
  if (!ts.isObjectLiteralExpression(record)) {
    refuse(record, "A pattern result must resolve to a record literal.");
  }
  const { exports, ui } = readRecord(record);
  const fallback = early?.fallback.exports;
  if (early && !!early.fallback.ui !== !!ui) {
    refuse(record, "Both branches must supply a view when one does.");
  }
  const gate = early?.fallback.ui &&
    { condition: early.condition, fallback: early.fallback.ui };
  const present = (value: ts.Expression | undefined, yes: boolean) => {
    if (!value) return;
    const actual = resolveValue(checker, value);
    const arm = early && ts.isConditionalExpression(actual) &&
        actual.condition === early.condition
      ? yes ? actual.whenTrue : actual.whenFalse
      : value;
    return checker.getTypeAtLocation(arm).flags & ts.TypeFlags.Undefined
      ? undefined
      : arm;
  };
  const members = new Map<string, Set<number>>();
  const arms = new Map<string, { yes?: ts.Expression; no?: ts.Expression }>();
  const names = new Set([...exports.keys(), ...fallback?.keys() ?? []]);
  for (const name of names) {
    const yes = present(exports.get(name), true);
    const no = present(fallback?.get(name), false);
    arms.set(name, { yes, no });
    const value = yes ?? no;
    if (!value) {
      refuse(
        record,
        "An always absent export needs a representable value type.",
      );
    }
    const resolved = resolveValue(checker, value);
    if (
      !ts.isObjectLiteralExpression(resolved) ||
      !resolved.properties.some((p) =>
        p.name && nameOf(p.name) !== undefined &&
        declarations.symbols.verbByPath.has(
          childPath(path, name + "." + nameOf(p.name)),
        )
      )
    ) continue;
    const fields = new Set<number>();
    for (const [key, expr] of readRecord(resolved).exports) {
      const qualified = name + "." + key;
      const verb = declarations.symbols.verbByPath.get(
        childPath(pattern.path, qualified),
      );
      if (verb === undefined) continue;
      if (names.has(qualified) || exports.has(qualified)) {
        refuse(expr, "Ambiguous nested verb name.");
      }
      exports.set(qualified, expr);
      fields.add(verb);
    }
    if (fields.size) {
      if (
        fields.size !== resolved.properties.length ||
        yes && no && resolveValue(checker, no) !== resolved
      ) {
        refuse(
          resolved,
          "A callable record needs one statically bound set of verbs.",
        );
      }
      members.set(name, fields);
    }
  }
  for (const [key, kind] of pattern.outputs) {
    const yes = exports.get(key);
    const no = fallback?.get(key);
    if (!yes && !no) refuse(record, "Missing declared export " + key + ".");
    if (
      early && kind !== "output" &&
      (!yes || !no || resolveValue(checker, yes) !== resolveValue(checker, no))
    ) {
      refuse(
        record,
        "A conditional callable needs the same binding on both branches.",
      );
    }
  }

  return {
    record,
    arms,
    ui,
    condition: early?.condition,
    gate,
    exports,
    members,
  };
}

/** Refuses dead initializers whose evaluation the demand-driven plan would omit. */
function checkInitializers(
  checker: ts.TypeChecker,
  body: ts.Block,
  result: ts.Expression,
) {
  const bindings = new Map<
    ts.Symbol,
    ts.VariableDeclaration | ts.FunctionDeclaration
  >();
  const declarations: ts.VariableDeclaration[] = [];
  const collect = (
    name: ts.BindingName,
    declaration: ts.VariableDeclaration | ts.FunctionDeclaration,
  ) => {
    if (ts.isIdentifier(name)) {
      const symbol = symbolAt(checker, name);
      if (symbol) bindings.set(symbol, declaration);
    } else {
      for (const part of name.elements) {
        if (ts.isBindingElement(part)) collect(part.name, declaration);
      }
    }
  };
  for (const statement of body.statements) {
    if (ts.isVariableStatement(statement)) {
      for (const declaration of statement.declarationList.declarations) {
        declarations.push(declaration);
        collect(declaration.name, declaration);
      }
    } else if (ts.isFunctionDeclaration(statement) && statement.name) {
      collect(statement.name, statement);
    }
  }
  const used = new Set<ts.Node>();
  const trace = (root: ts.Node) =>
    walk(root, (node) => {
      if (!ts.isIdentifier(node)) return;
      const symbol = symbolAt(checker, node);
      const declaration = symbol && bindings.get(symbol);
      if (declaration && !used.has(declaration)) {
        used.add(declaration);
        trace(declaration);
      }
    });
  trace(result);
  for (const statement of body.statements) {
    if (ts.isForOfStatement(statement) || ts.isIfStatement(statement)) {
      trace(statement);
    }
  }
  for (const declaration of declarations) {
    if (used.has(declaration) || !declaration.initializer) continue;
    const value = unwrap(declaration.initializer);
    if (
      ts.isLiteralExpression(value) || ts.isArrowFunction(value) ||
      ts.isFunctionExpression(value) ||
      value.kind === ts.SyntaxKind.TrueKeyword ||
      value.kind === ts.SyntaxKind.FalseKeyword
    ) continue;
    refuse(
      value,
      "An unused pattern initializer may fault. Remove it or use its result.",
    );
  }
}
