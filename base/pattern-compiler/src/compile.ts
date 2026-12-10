/** Lowers a checked append-only authoring subset into the local row IR. */

import { fromFileUrl } from "@std/path";
import ts from "typescript";

const authoring = fromFileUrl(
  new URL("../../pattern-language/src/authoring.ts", import.meta.url),
);
const authoringImport = "@commonfabric/pattern-language";
const prototypeImport = `${authoringImport}/prototype`;
const prototype = fromFileUrl(
  new URL("../../pattern-language/src/prototype.ts", import.meta.url),
);
const permitted = new Map([
  [authoringImport, authoring],
  [prototypeImport, prototype],
  ["./authoring.ts", authoring],
]);

type Scalar = string | number | boolean | null;
type Expr = Scalar | Expr[] | { [field: string]: Expr };
type ScalarField = "string" | "boolean" | "integer";
type Fields = Record<string, ScalarField>;
type Table = { fields: Fields; write: "issuer"; read: "issuer" | "all" };
type Put = {
  op: "put";
  table: string;
  key: Expr;
  fields: Record<string, Expr>;
};
type Instruction = Put | { op: "require"; test: Expr } | {
  op: "if";
  test: Expr;
  then: Instruction[];
  else: Instruction[];
};
type Plan = {
  tables: Record<string, Table>;
  initial: Record<string, never>;
  events: Record<string, Instruction[]>;
  view: Record<string, Expr>;
};

export interface Diagnostic {
  file: string;
  line: number;
  column: number;
  code: string;
  message: string;
}

export type CompileResult =
  | { ok: true; plan: Plan }
  | { ok: false; diagnostics: Diagnostic[] };

class Refusal extends Error {
  constructor(readonly node: ts.Node, code: string, message: string) {
    super(message);
    this.name = code;
  }
}

function refuse(node: ts.Node, message: string): never {
  throw new Refusal(node, "Unsupported", message);
}

function position(
  file: ts.SourceFile | undefined,
  start: number,
  code: string,
  message: string,
): Diagnostic {
  const location = file?.getLineAndCharacterOfPosition(start);
  return {
    file: file?.fileName ?? "<compiler>",
    line: (location?.line ?? 0) + 1,
    column: (location?.character ?? 0) + 1,
    code,
    message,
  };
}

/** Checks the source with TypeScript and emits no plan on any diagnostic. */
export function compilePattern(path: string): CompileResult {
  const options: ts.CompilerOptions = {
    strict: true,
    noEmit: true,
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    jsx: ts.JsxEmit.Preserve,
    types: [],
  };
  const host = ts.createCompilerHost(options);
  const sourcePath = ts.sys.resolvePath(path);
  host.resolveModuleNames = (names, containingFile) =>
    names.map((name) => {
      const target = permitted.get(name);
      return target &&
          (name !== "./authoring.ts" || containingFile === prototype)
        ? { resolvedFileName: target, extension: ts.Extension.Ts }
        : undefined;
    });
  const program = ts.createProgram([sourcePath], options, host);
  const errors = ts.getPreEmitDiagnostics(program).filter(
    (item) => item.category === ts.DiagnosticCategory.Error,
  );
  if (errors.length) {
    return {
      ok: false,
      diagnostics: errors.map((item) =>
        position(
          item.file,
          item.start ?? 0,
          `TS${item.code}`,
          ts.flattenDiagnosticMessageText(item.messageText, "\n"),
        )
      ),
    };
  }
  const source = program.getSourceFile(sourcePath);
  if (!source) {
    return {
      ok: false,
      diagnostics: [position(undefined, 0, "Source", `Cannot read ${path}`)],
    };
  }
  try {
    return {
      ok: true,
      plan: new Lowering(program).module(source),
    };
  } catch (error) {
    if (!(error instanceof Refusal)) throw error;
    return {
      ok: false,
      diagnostics: [
        position(
          error.node.getSourceFile(),
          error.node.getStart(),
          error.name,
          error.message,
        ),
      ],
    };
  }
}

type Bindings = Map<
  ts.Symbol,
  { kind: "table"; name: string } | { kind: "actor" } | {
    kind: "expression";
    node: ts.Expression;
  }
>;

function propertyName(node: ts.PropertyName | ts.BindingName): string {
  if (ts.isIdentifier(node) || ts.isStringLiteral(node)) {
    if (node.text === "__proto__") {
      return refuse(node, "Choose a property other than __proto__");
    }
    return node.text;
  }
  return refuse(node, "Use a static named property");
}

function object(node: ts.Expression): ts.ObjectLiteralExpression {
  if (ts.isObjectLiteralExpression(node)) return node;
  return ts.isParenthesizedExpression(node)
    ? object(node.expression)
    : refuse(node, "Use an object literal for this row, binding, or view");
}

function callback(node: ts.Expression): ts.ArrowFunction {
  if (
    ts.isArrowFunction(node) &&
    !node.modifiers?.some((modifier) =>
      modifier.kind === ts.SyntaxKind.AsyncKeyword
    ) &&
    node.parameters.every((parameter) =>
      !parameter.initializer && !parameter.dotDotDotToken
    )
  ) return node;
  return refuse(node, "Use an inline arrow function");
}

class Lowering {
  #checker: ts.TypeChecker;
  #program: ts.Program;
  #tables: Record<string, Table> = {};

  constructor(program: ts.Program) {
    this.#program = program;
    this.#checker = program.getTypeChecker();
  }

  #symbol(node: ts.Node): ts.Symbol {
    return this.#checker.getSymbolAtLocation(node) ??
      refuse(node, "Resolve this name in the module");
  }

  #intrinsic(node: ts.Node, name: string, file = authoring): boolean {
    let symbol = this.#symbol(node);
    if (symbol.flags & ts.SymbolFlags.Alias) {
      symbol = this.#checker.getAliasedSymbol(symbol);
    }
    return symbol.name === name &&
      (symbol.declarations ?? []).some((declaration) =>
        declaration.getSourceFile().fileName === file
      );
  }

  #call(node: ts.Expression, name: string): ts.CallExpression {
    if (
      !ts.isCallExpression(node) || !ts.isIdentifier(node.expression) ||
      !this.#intrinsic(node.expression, name) || node.arguments.length !== 1
    ) {
      return refuse(
        node,
        `Use the authoring ${name} declaration with one callback`,
      );
    }
    return node;
  }

  module(source: ts.SourceFile): Plan {
    let root: ts.ExportAssignment | undefined;
    const handlers = new Map<ts.Symbol, ts.ArrowFunction>();
    for (const statement of source.statements) {
      if (ts.isImportDeclaration(statement)) {
        if (
          !ts.isStringLiteral(statement.moduleSpecifier) ||
          ![authoringImport, prototypeImport].includes(
            statement.moduleSpecifier.text,
          ) ||
          !statement.importClause
        ) {
          refuse(statement, "Use named imports from the row authoring module");
        }
      } else if (
        ts.isInterfaceDeclaration(statement) ||
        ts.isTypeAliasDeclaration(statement)
      ) {
        continue;
      } else if (
        ts.isExportAssignment(statement) && !statement.isExportEquals && !root
      ) {
        root = statement;
      } else if (
        ts.isVariableStatement(statement) &&
        statement.declarationList.flags & ts.NodeFlags.Const
      ) {
        for (const declaration of statement.declarationList.declarations) {
          if (!declaration.initializer) {
            refuse(declaration, "Initialize the handler");
          }
          const call = this.#call(declaration.initializer, "handler");
          handlers.set(
            this.#symbol(declaration.name),
            callback(call.arguments[0]),
          );
        }
      } else {
        refuse(
          statement,
          "The public row subset accepts types, handlers, and one default pattern",
        );
      }
    }
    if (!root) return refuse(source, "Export a default pattern");
    const call = this.#call(root.expression, "pattern");
    const body = callback(call.arguments[0]);
    if (!call.typeArguments?.length) {
      return refuse(call, "Declare the pattern input type");
    }
    this.#declarations(call.typeArguments[0]);
    const bindings = this.#state(body.parameters[0]);
    const viewer = body.parameters[1];
    if (viewer) {
      if (!ts.isObjectBindingPattern(viewer.name)) {
        refuse(viewer, "Destructure the viewer from pattern context");
      }
      for (const item of viewer.name.elements) {
        if (
          propertyName(item.propertyName ?? item.name) !== "viewer" ||
          item.initializer || item.dotDotDotToken || !ts.isIdentifier(item.name)
        ) {
          refuse(item, "Only the declared viewer is available");
        }
        bindings.set(this.#symbol(item.name), { kind: "actor" });
      }
    }
    const view: [string, Expr][] = [];
    const events: [string, Instruction[]][] = [];
    const used = new Set<ts.Symbol>();
    for (const property of object(this.#result(body, bindings)).properties) {
      if (
        !ts.isPropertyAssignment(property) &&
        !ts.isShorthandPropertyAssignment(property)
      ) {
        refuse(property, "Use named view values or bound verbs");
      }
      const name = propertyName(property.name);
      if (name === "$") refuse(property, "Choose a view name other than $");
      const value = ts.isPropertyAssignment(property)
        ? property.initializer
        : property.name;
      if (
        ts.isCallExpression(value) && ts.isIdentifier(value.expression) &&
        handlers.has(this.#symbol(value.expression))
      ) {
        const symbol = this.#symbol(value.expression);
        const handler = handlers.get(symbol)!;
        if (used.has(symbol)) {
          refuse(value, "Bind each handler once in this subset");
        }
        used.add(symbol);
        events.push([name, this.#handler(handler, value, bindings)]);
      } else {
        view.push([name, this.#expr(value, bindings)]);
      }
    }
    for (const [symbol, handler] of handlers) {
      if (!used.has(symbol)) {
        refuse(handler, "Export each declared handler as a bound verb");
      }
    }
    return {
      tables: this.#tables,
      initial: {},
      events: Object.fromEntries(events),
      view: Object.fromEntries(view),
    };
  }

  #declarations(input: ts.TypeNode) {
    const type = this.#checker.getTypeFromTypeNode(input);
    if (
      type.isUnionOrIntersection() || !(type.flags & ts.TypeFlags.Object) ||
      this.#checker.getIndexInfosOfType(type).length
    ) {
      return refuse(input, "Declare a fixed record of scoped row arrays");
    }
    const tables: [string, Table][] = [];
    for (const symbol of this.#checker.getPropertiesOfType(type)) {
      const member = symbol.valueDeclaration;
      if (
        !member || !ts.isPropertySignature(member) || member.questionToken ||
        !member.type || !ts.isTypeReferenceNode(member.type) ||
        !(this.#intrinsic(member.type.typeName, "PerSpace") ||
          this.#intrinsic(member.type.typeName, "PerUser"))
      ) {
        return refuse(
          member ?? input,
          "Declare a required PerSpace<Row[]> or PerUser<Row[]> table",
        );
      }
      const array = member.type.typeArguments?.[0];
      if (!array || !ts.isArrayTypeNode(array)) {
        return refuse(member, "Use PerSpace<Row[]> or PerUser<Row[]>");
      }
      const row = this.#checker.getTypeFromTypeNode(array.elementType);
      if (
        row.isUnionOrIntersection() || !(row.flags & ts.TypeFlags.Object) ||
        this.#checker.getIndexInfosOfType(row).length
      ) {
        return refuse(array.elementType, "Declare a fixed row record");
      }
      const statement = row.getProperties().find((field) =>
        field.name === "issuer"
      );
      if (
        !statement?.declarations?.some((field) =>
          field.getSourceFile().fileName === authoring &&
          ts.isInterfaceDeclaration(field.parent) &&
          this.#intrinsic(field.parent.name, "Statement")
        )
      ) {
        return refuse(
          array.elementType,
          "Extend Statement for engine-attested rows",
        );
      }
      const fields: [string, ScalarField][] = [["issuer", "string"]];
      for (const field of row.getProperties()) {
        if (
          field === statement ||
          field.declarations?.every((node) =>
            node.getSourceFile().fileName === authoring
          )
        ) continue;
        const declaration = field.valueDeclaration;
        if (
          !declaration || !ts.isPropertySignature(declaration) ||
          declaration.questionToken ||
          !declaration.type
        ) {
          return refuse(
            declaration ?? array.elementType,
            "Declare required scalar fields",
          );
        }
        const kind = declaration.type.kind;
        const integer = ts.isTypeReferenceNode(declaration.type) &&
          this.#intrinsic(declaration.type.typeName, "Integer", prototype);
        if (
          kind !== ts.SyntaxKind.StringKeyword &&
          kind !== ts.SyntaxKind.BooleanKeyword && !integer
        ) {
          return refuse(
            declaration.type,
            "Only required string and boolean fields lower to this IR",
          );
        }
        fields.push([
          propertyName(declaration.name),
          integer
            ? "integer"
            : kind === ts.SyntaxKind.StringKeyword
            ? "string"
            : "boolean",
        ]);
      }
      tables.push([propertyName(member.name), {
        fields: Object.fromEntries(fields.sort(byName)),
        write: "issuer",
        read: this.#intrinsic(member.type.typeName, "PerUser")
          ? "issuer"
          : "all",
      }]);
    }
    this.#tables = Object.fromEntries(tables.sort(byName));
  }

  #state(parameter: ts.ParameterDeclaration | undefined): Bindings {
    const bindings: Bindings = new Map();
    if (!parameter) return bindings;
    if (!ts.isObjectBindingPattern(parameter.name)) {
      return refuse(parameter, "Destructure named tables from state");
    }
    for (const item of parameter.name.elements) {
      if (
        item.initializer || item.dotDotDotToken || !ts.isIdentifier(item.name)
      ) {
        return refuse(item, "Use a simple destructured table binding");
      }
      const name = propertyName(item.propertyName ?? item.name);
      if (!Object.hasOwn(this.#tables, name)) {
        return refuse(item, "Bind a declared table");
      }
      bindings.set(this.#symbol(item.name), { kind: "table", name });
    }
    return bindings;
  }

  #result(body: ts.ArrowFunction, bindings: Bindings): ts.Expression {
    if (!ts.isBlock(body.body)) return body.body;
    const statements = [...body.body.statements];
    const last = statements.pop();
    if (!last || !ts.isReturnStatement(last) || !last.expression) {
      return refuse(body, "Return the view object explicitly");
    }
    for (const statement of statements) {
      if (
        !ts.isVariableStatement(statement) ||
        !(statement.declarationList.flags & ts.NodeFlags.Const)
      ) {
        refuse(statement, "Use immutable local bindings in derived values");
      }
      for (const declaration of statement.declarationList.declarations) {
        if (!declaration.initializer || !ts.isIdentifier(declaration.name)) {
          refuse(declaration, "Initialize a named immutable binding");
        }
        this.#expr(declaration.initializer, bindings, undefined, {
          allowRows: true,
        });
        bindings.set(this.#symbol(declaration.name), {
          kind: "expression",
          node: declaration.initializer,
        });
      }
    }
    return last.expression;
  }

  #binding(node: ts.Identifier, bindings: Bindings) {
    const shorthand = ts.isShorthandPropertyAssignment(node.parent)
      ? this.#checker.getShorthandAssignmentValueSymbol(node.parent)
      : undefined;
    return bindings.get(shorthand ?? this.#symbol(node));
  }

  #rows(node: ts.Expression, bindings: Bindings): Expr | undefined {
    if (ts.isIdentifier(node)) {
      const binding = this.#binding(node, bindings);
      if (binding?.kind === "table") return { $: "rows", table: binding.name };
      if (binding?.kind === "expression") {
        return this.#rows(binding.node, bindings);
      }
    }
    if (
      ts.isCallExpression(node) &&
      ts.isPropertyAccessExpression(node.expression) &&
      this.#libraryMethod(node, "filter") && node.arguments.length === 1 &&
      ts.isIdentifier(node.expression.expression)
    ) {
      const table = this.#binding(node.expression.expression, bindings);
      if (table?.kind !== "table") return undefined;
      const predicate = callback(node.arguments[0]);
      const parameter = predicate.parameters[0]?.name;
      const condition = predicate.body;
      if (
        !parameter || !ts.isIdentifier(parameter) ||
        !ts.isBinaryExpression(condition) ||
        condition.operatorToken.kind !==
          ts.SyntaxKind.EqualsEqualsEqualsToken ||
        !ts.isPropertyAccessExpression(condition.left) ||
        this.#symbol(condition.left.expression) !== this.#symbol(parameter)
      ) {
        return refuse(
          predicate,
          "Filter with a strict equality on one row field",
        );
      }
      return {
        $: "rows",
        table: table.name,
        where: {
          [condition.left.name.text]: this.#expr(
            condition.right,
            bindings,
            undefined,
            {
              allowActor: condition.left.name.text === "issuer",
            },
          ),
        },
      };
    }
    return undefined;
  }

  #isCall(
    node: ts.Expression,
    name: string,
    file: string,
    arity = 1,
  ): node is ts.CallExpression {
    return ts.isCallExpression(node) && !node.questionDotToken &&
      ts.isIdentifier(node.expression) && node.arguments.length === arity &&
      this.#intrinsic(node.expression, name, file);
  }

  #find(
    node: ts.Expression,
    bindings: Bindings,
    event: ts.Symbol | undefined,
  ): { table: string; key: Expr } | undefined {
    if (ts.isIdentifier(node)) {
      const binding = this.#binding(node, bindings);
      if (binding?.kind === "expression") {
        return this.#find(binding.node, bindings, event);
      }
    }
    if (
      !ts.isCallExpression(node) || !this.#libraryMethod(node, "find") ||
      node.arguments.length !== 1 ||
      !ts.isPropertyAccessExpression(node.expression) ||
      !ts.isIdentifier(node.expression.expression)
    ) return undefined;
    const table = this.#binding(node.expression.expression, bindings);
    if (table?.kind !== "table") return undefined;
    const find = callback(node.arguments[0]);
    const parameter = find.parameters[0]?.name;
    if (
      !parameter || !ts.isIdentifier(parameter) ||
      !ts.isBinaryExpression(find.body) ||
      find.body.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken ||
      !this.#isCall(find.body.left, "rowKey", prototype) ||
      this.#symbol(find.body.left.arguments[0]) !== this.#symbol(parameter)
    ) {
      return refuse(find, "Find an existing statement by its opaque row key");
    }
    return {
      table: table.name,
      key: this.#expr(find.body.right, bindings, event),
    };
  }

  #max(node: ts.CallExpression, bindings: Bindings): Expr | undefined {
    if (
      !this.#libraryMethod(node, "reduce") ||
      !ts.isPropertyAccessExpression(node.expression) ||
      !ts.isIdentifier(node.expression.expression) ||
      node.arguments.length !== 2
    ) {
      return undefined;
    }
    const table = this.#binding(node.expression.expression, bindings);
    if (table?.kind !== "table") return undefined;
    const fold = callback(node.arguments[0]);
    const [max, row] = fold.parameters;
    if (
      !max || !row || !ts.isIdentifier(max.name) ||
      !ts.isIdentifier(row.name) ||
      !ts.isCallExpression(fold.body) ||
      !this.#libraryMethod(fold.body, "max") ||
      fold.body.arguments.length !== 2 ||
      !ts.isPropertyAccessExpression(fold.body.expression) ||
      !ts.isIdentifier(fold.body.expression.expression) ||
      fold.body.expression.expression.text !== "Math" ||
      !this.#program.isSourceFileDefaultLibrary(
        this.#symbol(fold.body.expression.expression).declarations![0]
          .getSourceFile(),
      )
    ) return refuse(fold, "Reduce integer rows with the standard Math.max");
    const [left, right] = fold.body.arguments;
    if (
      !ts.isIdentifier(left) || this.#symbol(left) !== this.#symbol(max.name) ||
      !ts.isPropertyAccessExpression(right) ||
      !ts.isIdentifier(right.expression) ||
      this.#symbol(right.expression) !== this.#symbol(row.name) ||
      this.#tables[table.name].fields[right.name.text] !== "integer"
    ) {
      return refuse(fold, "Reduce the maximum of one Integer field");
    }
    const seed = node.arguments[1];
    if (
      !ts.isBinaryExpression(seed) ||
      seed.operatorToken.kind !== ts.SyntaxKind.QuestionQuestionToken ||
      !ts.isNumericLiteral(seed.right) || Number(seed.right.text) !== 0 ||
      !ts.isPropertyAccessExpression(seed.left) ||
      !seed.left.questionDotToken ||
      seed.left.name.text !== right.name.text ||
      !ts.isElementAccessExpression(seed.left.expression) ||
      !ts.isIdentifier(seed.left.expression.expression) ||
      this.#symbol(seed.left.expression.expression) !==
        this.#symbol(node.expression.expression) ||
      !ts.isNumericLiteral(seed.left.expression.argumentExpression) ||
      Number(seed.left.expression.argumentExpression.text) !== 0
    ) {
      return refuse(
        seed,
        "Seed with the first row's field or zero for an empty table",
      );
    }
    return {
      $: "max",
      rows: { $: "rows", table: table.name },
      field: right.name.text,
    };
  }

  #orderedProjection(
    node: ts.CallExpression,
    bindings: Bindings,
  ): Expr | undefined {
    if (
      !this.#libraryMethod(node, "map") || node.arguments.length !== 1 ||
      !ts.isPropertyAccessExpression(node.expression)
    ) return undefined;
    const sorted = node.expression.expression;
    if (
      !ts.isCallExpression(sorted) ||
      !this.#libraryMethod(sorted, "toSorted") ||
      sorted.arguments.length !== 1 ||
      !ts.isPropertyAccessExpression(sorted.expression) ||
      !ts.isIdentifier(sorted.expression.expression)
    ) return undefined;
    const table = this.#binding(sorted.expression.expression, bindings);
    if (table?.kind !== "table") return undefined;
    const compare = callback(sorted.arguments[0]);
    const [a, b] = compare.parameters;
    const composition = compare.body;
    if (
      !a || !b || !ts.isIdentifier(a.name) || !ts.isIdentifier(b.name) ||
      !ts.isBinaryExpression(composition) ||
      composition.operatorToken.kind !== ts.SyntaxKind.BarBarToken ||
      !ts.isParenthesizedExpression(composition.left) ||
      !ts.isBinaryExpression(composition.left.expression) ||
      !this.#isCall(composition.right, "compareRowKeys", prototype, 2) ||
      this.#symbol(composition.right.arguments[0]) !== this.#symbol(a.name) ||
      this.#symbol(composition.right.arguments[1]) !== this.#symbol(b.name)
    ) {
      return refuse(compare, "Compare an Integer column, then stable row keys");
    }
    const order = composition.left.expression;
    if (
      order.operatorToken.kind !== ts.SyntaxKind.MinusToken ||
      !ts.isPropertyAccessExpression(order.left) ||
      !ts.isPropertyAccessExpression(order.right) ||
      this.#symbol(order.left.expression) !== this.#symbol(a.name) ||
      this.#symbol(order.right.expression) !== this.#symbol(b.name) ||
      order.left.name.text !== order.right.name.text ||
      this.#tables[table.name].fields[order.left.name.text] !== "integer"
    ) {
      return refuse(compare, "Sort on one Integer field");
    }
    const map = callback(node.arguments[0]);
    const parameter = map.parameters[0]?.name;
    if (!parameter || !ts.isIdentifier(parameter) || ts.isBlock(map.body)) {
      return refuse(map, "Project named fields of the sorted row");
    }
    const project = object(map.body).properties.map((property) => {
      if (!ts.isPropertyAssignment(property)) {
        return refuse(property, "Name each projected field");
      }
      const field = propertyName(property.name);
      if (
        field === "$key" &&
        this.#isCall(property.initializer, "rowKey", prototype) &&
        this.#symbol(property.initializer.arguments[0]) ===
          this.#symbol(parameter)
      ) return field;
      if (
        !ts.isPropertyAccessExpression(property.initializer) ||
        this.#symbol(property.initializer.expression) !==
          this.#symbol(parameter) ||
        property.initializer.name.text !== field ||
        !Object.hasOwn(this.#tables[table.name].fields, field)
      ) {
        return refuse(property, "Project a named field from the sorted row");
      }
      return field;
    });
    return {
      $: "rows",
      table: table.name,
      project,
      sort: [{ field: order.left.name.text }],
    };
  }

  #libraryMethod(call: ts.CallExpression, name: string): boolean {
    if (
      !ts.isPropertyAccessExpression(call.expression) ||
      call.expression.name.text !== name
    ) {
      return false;
    }
    const declaration = this.#checker.getResolvedSignature(call)?.declaration;
    return declaration !== undefined &&
      this.#program.isSourceFileDefaultLibrary(declaration.getSourceFile());
  }

  #expr(
    node: ts.Expression,
    bindings: Bindings,
    event?: ts.Symbol,
    { allowRows = false, allowActor = false } = {},
  ): Expr {
    if (
      this.#checker.getTypeAtLocation(node).flags &
      (ts.TypeFlags.Any | ts.TypeFlags.Unknown)
    ) {
      return refuse(node, "Use a statically known value");
    }
    if (allowRows) {
      const rows = this.#rows(node, bindings);
      if (rows) return rows;
    }
    if (ts.isParenthesizedExpression(node)) {
      return this.#expr(node.expression, bindings, event, {
        allowRows,
        allowActor,
      });
    }
    if (ts.isStringLiteral(node)) return node.text;
    if (ts.isNumericLiteral(node) && Number.isSafeInteger(Number(node.text))) {
      return Number(node.text);
    }
    if (node.kind === ts.SyntaxKind.TrueKeyword) return true;
    if (node.kind === ts.SyntaxKind.FalseKeyword) return false;
    if (node.kind === ts.SyntaxKind.NullKeyword) return null;
    if (ts.isIdentifier(node)) {
      const binding = this.#binding(node, bindings);
      if (binding?.kind === "actor") {
        if (!allowActor) {
          return refuse(node, "Compare viewer identity to a row issuer");
        }
        return { $: "actor" };
      }
      if (binding?.kind === "expression") {
        return this.#expr(binding.node, bindings, event, {
          allowRows,
          allowActor,
        });
      }
    }
    if (ts.isCallExpression(node)) {
      const projection = this.#orderedProjection(node, bindings);
      if (projection) return projection;
      const maximum = this.#max(node, bindings);
      if (maximum) return maximum;
      if (
        this.#libraryMethod(node, "trim") && !node.arguments.length &&
        ts.isPropertyAccessExpression(node.expression)
      ) {
        return {
          $: "trim",
          value: this.#expr(node.expression.expression, bindings, event),
        };
      }
    }
    if (ts.isPropertyAccessExpression(node) && !node.questionDotToken) {
      if (
        event && ts.isIdentifier(node.expression) &&
        this.#symbol(node.expression) === event
      ) return { $: "arg", name: node.name.text };
      const row = this.#find(node.expression, bindings, event);
      if (row) return { $: "get", ...row, field: node.name.text };
      if (node.name.text === "length") {
        const rows = this.#rows(node.expression, bindings);
        if (rows) return { $: "count", rows };
      }
    }
    if (
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.PlusToken &&
      ts.isCallExpression(node.left) && ts.isNumericLiteral(node.right) &&
      Number(node.right.text) === 1
    ) {
      const max = this.#max(node.left, bindings);
      if (max) return { $: "add", left: max, right: 1 };
    }
    if (
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.ExclamationEqualsEqualsToken &&
      ts.isIdentifier(node.right) && node.right.text === "undefined" &&
      !this.#symbol(node.right).declarations?.length
    ) {
      const row = this.#find(node.left, bindings, event);
      if (row) return { $: "exists", ...row };
    }
    if (
      ts.isBinaryExpression(node) &&
      (node.operatorToken.kind === ts.SyntaxKind.EqualsEqualsEqualsToken ||
        node.operatorToken.kind === ts.SyntaxKind.ExclamationEqualsEqualsToken)
    ) {
      const comparison = {
        $: "eq",
        left: this.#expr(node.left, bindings, event),
        right: this.#expr(node.right, bindings, event),
      };
      return node.operatorToken.kind === ts.SyntaxKind.EqualsEqualsEqualsToken
        ? comparison
        : { $: "eq", left: comparison, right: false };
    }
    if (
      ts.isConditionalExpression(node) &&
      this.#checker.getTypeAtLocation(node.condition).flags &
        ts.TypeFlags.BooleanLike
    ) {
      return {
        $: "if",
        test: this.#expr(node.condition, bindings, event),
        then: this.#expr(node.whenTrue, bindings, event),
        else: this.#expr(node.whenFalse, bindings, event),
      };
    }
    return refuse(
      node,
      `Cannot lower ${ts.SyntaxKind[node.kind]} in the public row subset`,
    );
  }

  #handler(
    body: ts.ArrowFunction,
    bound: ts.CallExpression,
    bindings: Bindings,
  ): Instruction[] {
    if (
      bound.arguments.length !== 1 || !ts.isBlock(body.body) ||
      body.parameters.length !== 2 ||
      !ts.isIdentifier(body.parameters[0].name)
    ) {
      return refuse(
        body,
        "Bind one append handler with named event and destructured state",
      );
    }
    const state = this.#state(body.parameters[1]);
    const argument = object(bound.arguments[0]);
    for (const [symbol, table] of state) {
      if (table.kind !== "table") return refuse(body, "Bind a declared table");
      const property = argument.properties.find((item) =>
        item.name && propertyName(item.name) === table.name
      );
      const value = property &&
        (ts.isPropertyAssignment(property)
          ? property.initializer
          : ts.isShorthandPropertyAssignment(property)
          ? property.name
          : undefined);
      if (!value || !ts.isIdentifier(value)) {
        return refuse(argument, "Bind this handler's table");
      }
      const provided = this.#binding(value, bindings);
      if (provided?.kind !== "table" || provided.name !== table.name) {
        return refuse(value, "Bind this handler to the same declared table");
      }
      state.set(symbol, provided);
    }
    if (argument.properties.length !== state.size) {
      return refuse(
        argument,
        "Bind exactly the handler's declared table fields",
      );
    }
    return this.#steps(body.body, state, this.#symbol(body.parameters[0].name));
  }

  #steps(step: ts.Statement, state: Bindings, event: ts.Symbol): Instruction[] {
    if (ts.isBlock(step)) {
      const block = new Map(state);
      const output: Instruction[] = [];
      for (let i = 0; i < step.statements.length; ++i) {
        const statement = step.statements[i];
        if (
          ts.isVariableStatement(statement) &&
          statement.declarationList.flags & ts.NodeFlags.Const
        ) {
          for (const local of statement.declarationList.declarations) {
            if (!local.initializer || !ts.isIdentifier(local.name)) {
              return refuse(local, "Initialize a named immutable binding");
            }
            if (!this.#find(local.initializer, block, event)) {
              this.#expr(local.initializer, block, event);
            }
            block.set(this.#symbol(local.name), {
              kind: "expression",
              node: local.initializer,
            });
          }
        } else if (
          ts.isExpressionStatement(statement) &&
          this.#isCall(statement.expression, "require", prototype)
        ) {
          output.push({
            op: "require",
            test: this.#expr(statement.expression.arguments[0], block, event),
          });
        } else {
          if (i !== step.statements.length - 1) {
            return refuse(
              statement,
              "Put the single append or branch after the validations",
            );
          }
          for (const instruction of this.#steps(statement, block, event)) {
            output.push(instruction);
          }
        }
      }
      return output;
    }
    if (ts.isIfStatement(step)) {
      if (
        !(this.#checker.getTypeAtLocation(step.expression).flags &
          ts.TypeFlags.BooleanLike)
      ) {
        return refuse(step.expression, "Give the condition a Boolean value");
      }
      return [{
        op: "if",
        test: this.#expr(step.expression, state, event),
        then: this.#steps(step.thenStatement, state, event),
        else: step.elseStatement
          ? this.#steps(step.elseStatement, state, event)
          : [],
      }];
    }
    if (ts.isReturnStatement(step) && !step.expression) return [];
    if (
      !ts.isExpressionStatement(step) ||
      !ts.isCallExpression(step.expression) ||
      !ts.isPropertyAccessExpression(step.expression.expression) ||
      !ts.isIdentifier(step.expression.expression.expression) ||
      step.expression.arguments.length !== 1
    ) return refuse(step, "Append one new Statement using collection.push");
    const append = step.expression;
    const access = append.expression as ts.PropertyAccessExpression;
    const collection = this.#binding(access.expression as ts.Identifier, state);
    const declaration = this.#checker.getResolvedSignature(append)?.declaration;
    if (
      access.name.text !== "push" || collection?.kind !== "table" ||
      declaration?.getSourceFile().fileName !== authoring
    ) {
      return refuse(step, "Use the authoring collection's push method");
    }
    const values = object(append.arguments[0]);
    const fields: [string, Expr][] = [];
    for (const field of values.properties) {
      if (!ts.isPropertyAssignment(field)) {
        return refuse(field, "Specify each new row field");
      }
      const name = propertyName(field.name);
      if (
        name === "issuer" ||
        !Object.hasOwn(this.#tables[collection.name].fields, name)
      ) {
        return refuse(
          field,
          "Only write declared fields. The engine assigns issuer",
        );
      }
      fields.push([name, this.#expr(field.initializer, state, event)]);
    }
    if (
      Object.keys(this.#tables[collection.name].fields).length !==
        fields.length + 1 ||
      new Set(fields.map(([name]) => name)).size !== fields.length
    ) {
      return refuse(values, "Initialize each declared field once");
    }
    const key = { $: "key", parts: [{ $: "actor" }, { $: "eventId" }] };
    return [{
      op: "require",
      test: {
        $: "eq",
        left: { $: "exists", table: collection.name, key },
        right: false,
      },
    }, {
      op: "put",
      table: collection.name,
      key,
      fields: Object.fromEntries(fields.sort(byName)),
    }];
  }
}

function byName(
  left: readonly [string, unknown],
  right: readonly [string, unknown],
): number {
  return left[0] < right[0] ? -1 : left[0] > right[0] ? 1 : 0;
}
