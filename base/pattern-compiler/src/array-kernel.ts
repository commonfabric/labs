/** Lowers detached array functions to the verified portable array-kernel ABI. */

import ts from "typescript";

type Operator =
  | "add"
  | "subtract"
  | "multiply"
  | "divide"
  | "remainder"
  | "equal"
  | "not_equal"
  | "less"
  | "less_equal"
  | "greater"
  | "greater_equal";

type Expr =
  | { kind: "number"; bits: string }
  | { kind: "arg"; index: number }
  | { kind: "binary"; op: Operator; left: Expr; right: Expr };

type ArrayExpr =
  | { kind: "literal"; values: Expr[] }
  | { kind: "if"; test: Expr; yes: ArrayExpr; no: ArrayExpr };

export type ArrayKernel =
  | { kind: "fold"; initial: Expr; step: Expr }
  | { kind: "flat_map"; body: ArrayExpr };

const arithmetic = new Map<ts.SyntaxKind, Operator>([
  [ts.SyntaxKind.PlusToken, "add"],
  [ts.SyntaxKind.MinusToken, "subtract"],
  [ts.SyntaxKind.AsteriskToken, "multiply"],
  [ts.SyntaxKind.SlashToken, "divide"],
  [ts.SyntaxKind.PercentToken, "remainder"],
  [ts.SyntaxKind.EqualsEqualsEqualsToken, "equal"],
  [ts.SyntaxKind.ExclamationEqualsEqualsToken, "not_equal"],
  [ts.SyntaxKind.LessThanToken, "less"],
  [ts.SyntaxKind.LessThanEqualsToken, "less_equal"],
  [ts.SyntaxKind.GreaterThanToken, "greater"],
  [ts.SyntaxKind.GreaterThanEqualsToken, "greater_equal"],
]);

const assignment = new Map<ts.SyntaxKind, Operator>([
  [ts.SyntaxKind.PlusEqualsToken, "add"],
  [ts.SyntaxKind.MinusEqualsToken, "subtract"],
  [ts.SyntaxKind.AsteriskEqualsToken, "multiply"],
  [ts.SyntaxKind.SlashEqualsToken, "divide"],
  [ts.SyntaxKind.PercentEqualsToken, "remainder"],
]);

function refuse(message: string): never {
  throw new Error(message);
}

function unwrap(node: ts.Expression): ts.Expression {
  while (ts.isParenthesizedExpression(node)) node = node.expression;
  return node;
}

function number(value: number): Expr {
  if (!Number.isFinite(value)) refuse("Use a finite numeric literal");
  const bits = new DataView(new ArrayBuffer(8));
  bits.setFloat64(0, value);
  return {
    kind: "number",
    bits: bits.getBigUint64(0).toString(16).padStart(16, "0"),
  };
}

function expr(node: ts.Expression, scope: readonly string[], depth = 0): Expr {
  if (depth >= 16) refuse("Array expression nesting exceeds 16");
  node = unwrap(node);
  if (ts.isNumericLiteral(node)) return number(Number(node.text));
  if (
    ts.isPrefixUnaryExpression(node) &&
    node.operator === ts.SyntaxKind.MinusToken &&
    ts.isNumericLiteral(node.operand)
  ) return number(-Number(node.operand.text));
  if (ts.isIdentifier(node)) {
    const index = scope.indexOf(node.text);
    if (index >= 0) return { kind: "arg", index };
    refuse("Array kernel cannot capture an outer value");
  }
  if (ts.isBinaryExpression(node)) {
    const op = arithmetic.get(node.operatorToken.kind);
    if (op) {
      return {
        kind: "binary",
        op,
        left: expr(node.left, scope, depth + 1),
        right: expr(node.right, scope, depth + 1),
      };
    }
  }
  return refuse("Unsupported scalar expression in array kernel");
}

function array(
  node: ts.Expression,
  scope: readonly string[],
  depth = 0,
): ArrayExpr {
  if (depth >= 16) refuse("Array expression nesting exceeds 16");
  node = unwrap(node);
  if (ts.isArrayLiteralExpression(node)) {
    return {
      kind: "literal",
      values: node.elements.map((item) => expr(item, scope)),
    };
  }
  if (ts.isConditionalExpression(node)) {
    return {
      kind: "if",
      test: expr(node.condition, scope),
      yes: array(node.whenTrue, scope, depth + 1),
      no: array(node.whenFalse, scope, depth + 1),
    };
  }
  return refuse("flatMap must return a local numeric array literal");
}

function named(node: ts.Node | undefined, name: string): boolean {
  return Boolean(node && ts.isIdentifier(node) && node.text === name);
}

function returned(node: ts.Statement | undefined): ts.Expression {
  if (node && ts.isReturnStatement(node) && node.expression) {
    return node.expression;
  }
  return refuse("Expected a return expression");
}

function callback(node: ts.Expression | undefined): ts.ArrowFunction {
  if (
    !node || !ts.isArrowFunction(node) || node.modifiers?.length ||
    node.typeParameters?.length || node.parameters.length < 1 ||
    node.parameters.length > 2
  ) {
    return refuse(
      "Expected a local scalar callback with one or two parameters",
    );
  }
  return node;
}

function callbackNames(node: ts.ArrowFunction): string[] {
  const names = node.parameters.map((param) => {
    if (
      !ts.isIdentifier(param.name) || param.dotDotDotToken ||
      param.initializer ||
      param.questionToken ||
      (param.type && param.type.kind !== ts.SyntaxKind.NumberKeyword)
    ) return refuse("Callback parameters must be local numbers");
    return param.name.text;
  });
  if (new Set(names).size !== names.length) {
    refuse("Duplicate callback parameter");
  }
  return names;
}

function call(
  node: ts.Expression,
  input: string,
  method: string,
): ts.ArrowFunction {
  if (
    ts.isCallExpression(node) && !node.questionDotToken &&
    !node.typeArguments?.length && node.arguments.length === 1 &&
    ts.isPropertyAccessExpression(node.expression) &&
    !node.expression.questionDotToken && node.expression.name.text === method &&
    named(node.expression.expression, input)
  ) return callback(node.arguments[0]);
  return refuse(`Expected ${input}.${method}(callback)`);
}

function update(
  statement: ts.Statement,
  state: string,
  values: readonly string[],
): Expr {
  if (ts.isBlock(statement) && statement.statements.length === 1) {
    statement = statement.statements[0];
  }
  if (!ts.isExpressionStatement(statement)) {
    return refuse("Expected one local accumulator update");
  }
  return assignmentExpression(statement.expression, state, values);
}

function assignmentExpression(
  node: ts.Expression,
  state: string,
  values: readonly string[],
): Expr {
  if (!ts.isBinaryExpression(node) || !named(node.left, state)) {
    return refuse("Only the local accumulator may be updated");
  }
  if (values.includes(state)) refuse("Callback shadows the accumulator");
  const scope = [state, ...values];
  const op = assignment.get(node.operatorToken.kind);
  if (node.operatorToken.kind === ts.SyntaxKind.EqualsToken) {
    return expr(node.right, scope);
  }
  if (!op) return refuse("Unsupported accumulator update");
  return {
    kind: "binary",
    op,
    left: { kind: "arg", index: 0 },
    right: expr(node.right, scope),
  };
}

function lowerFold(
  statements: ts.NodeArray<ts.Statement>,
  input: string,
): ArrayKernel {
  const [declare, iteration, exit] = statements;
  if (
    statements.length !== 3 || !ts.isVariableStatement(declare) ||
    declare.modifiers?.length ||
    (declare.declarationList.flags & ts.NodeFlags.BlockScoped) !==
      ts.NodeFlags.Let ||
    declare.declarationList.declarations.length !== 1
  ) return refuse("Expected one local let, one iteration, and one return");
  const state = declare.declarationList.declarations[0];
  if (
    !ts.isIdentifier(state.name) || !state.initializer ||
    (state.type && state.type.kind !== ts.SyntaxKind.NumberKeyword) ||
    state.name.text === input || !named(returned(exit), state.name.text)
  ) return refuse("Expected a returned numeric accumulator");
  const initial = expr(state.initializer, []);
  let step: Expr;
  if (ts.isForOfStatement(iteration)) {
    if (
      iteration.awaitModifier || !named(iteration.expression, input) ||
      !ts.isVariableDeclarationList(iteration.initializer) ||
      (iteration.initializer.flags & ts.NodeFlags.BlockScoped) !==
        ts.NodeFlags.Const ||
      iteration.initializer.declarations.length !== 1
    ) return refuse("Expected for (const value of input)");
    const item = iteration.initializer.declarations[0];
    if (
      !ts.isIdentifier(item.name) || item.name.text === input ||
      item.initializer || item.type
    ) {
      return refuse("Expected one scalar loop binding");
    }
    step = update(iteration.statement, state.name.text, [item.name.text]);
  } else {
    if (!ts.isExpressionStatement(iteration)) {
      return refuse("Expected a for-of or a forEach iteration");
    }
    const arrow = call(iteration.expression, input, "forEach");
    const names = callbackNames(arrow);
    step = ts.isBlock(arrow.body)
      ? update(arrow.body, state.name.text, names)
      : assignmentExpression(arrow.body, state.name.text, names);
  }
  return { kind: "fold", initial, step };
}

/** Compiles one exported numeric array function without executing its source. */
export function compileArrayKernel(source: string): ArrayKernel {
  if (source.length > 8192) refuse("Array kernel source exceeds 8192 units");
  const parsed = ts.transpileModule(source, {
    fileName: "array-kernel.ts",
    compilerOptions: { target: ts.ScriptTarget.ESNext },
    reportDiagnostics: true,
  });
  if (parsed.diagnostics?.length) refuse("Invalid TypeScript array kernel");
  const file = ts.createSourceFile(
    "array-kernel.ts",
    source,
    ts.ScriptTarget.ESNext,
    true,
  );
  const [fn] = file.statements;
  if (
    !fn || !ts.isFunctionDeclaration(fn) || !fn.body || fn.asteriskToken ||
    file.statements.length !== 1 || fn.typeParameters?.length ||
    fn.modifiers?.length !== 2 ||
    fn.modifiers[0].kind !== ts.SyntaxKind.ExportKeyword ||
    fn.modifiers[1].kind !== ts.SyntaxKind.DefaultKeyword ||
    fn.parameters.length !== 1 || fn.type
  ) return refuse("Expected one default-exported numeric array function");
  const param = fn.parameters[0];
  if (
    !ts.isIdentifier(param.name) || param.initializer || param.questionToken ||
    param.dotDotDotToken || !param.type || !ts.isArrayTypeNode(param.type) ||
    param.type.elementType.kind !== ts.SyntaxKind.NumberKeyword
  ) return refuse("Expected a numeric array parameter");
  const input = param.name.text;
  if (fn.body.statements.length !== 1) {
    return lowerFold(fn.body.statements, input);
  }
  const arrow = call(returned(fn.body.statements[0]), input, "flatMap");
  const output = ts.isBlock(arrow.body) && arrow.body.statements.length === 1
    ? returned(arrow.body.statements[0])
    : arrow.body;
  if (ts.isBlock(output)) return refuse("Expected a single flatMap return");
  return { kind: "flat_map", body: array(output, callbackNames(arrow)) };
}
