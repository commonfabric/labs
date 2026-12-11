/** Lowers verified source constructs into the local row engine plan format. */

import ts from "typescript";
import {
  eventDiscriminator,
  type EventFields,
  eventFields,
  isEventRecord,
} from "./event-inputs.ts";
import { isStringOperand, templateParts } from "./string-template.ts";
import { lowerTemplate, type TemplateNode } from "./template.ts";
import {
  authoring,
  authoringImport,
  childImport,
  helperImport,
  prototype,
  prototypeImport,
  search,
} from "./authoring-modules.ts";

import { type FieldPolicy, fieldPolicy } from "./flow/policies.ts";

export type Scalar = string | number | boolean | null;
export type Expr = Scalar | Expr[] | { [field: string]: Expr };
type RowQuery = {
  $: "rows";
  table: string;
  where?: Record<string, Expr>;
  requireKey?: { table: string; field: string };
};
type ScalarField = "string" | "boolean" | "integer";
type Fields = Record<string, ScalarField>;
export type Table = {
  fields: Fields;
  write: "owner" | "writer" | "self" | "issuer";
  read: "issuer" | "self" | "all";
  appendOrder?: true;
};
type Put = {
  op: "put";
  caseSite?: string;
  allocationSite?: string;
  table: string;
  key: Expr;
  fields: Record<string, Expr>;
  when?: Expr;
};
export type Instruction =
  | Put
  | { op: "delete"; table: string; key: Expr; when?: Expr }
  | { op: "require"; test: Expr; reason?: string }
  | { op: "capture"; value: Expr }
  | { op: "each"; table: string; steps: Instruction[] }
  | { op: "eachInput"; source: Expr; steps: Instruction[] }
  | {
    op: "schedule";
    sink:
      | "loopback"
      | "loopback-record"
      | "loopback-typed-record"
      | "loopback-tool"
      | "loopback-embedding";
    site: string;
    payload: Expr;
    response?: Record<string, "string" | "number" | "boolean">;
  }
  | {
    op: "if";
    test: Expr;
    then: Instruction[];
    else: Instruction[];
  };
export type Plan = {
  tables: Record<string, Table>;
  initial: Record<string, Record<string, Record<string, Scalar>>>;
  events: Record<string, Instruction[]>;
  eventInputs?: Record<string, EventFields>;
  view: Record<string, Expr>;
};

export interface PublicReferenceLookup {
  window: string;
  links: string;
  sourceKey: string;
  targetKey: string;
  output: string;
  fields: string[];
}

const stringMatchMethods = new Set([
  "includes",
  "startsWith",
  "endsWith",
  "indexOf",
  "lastIndexOf",
]);

const scalarProjectionOps = new Set([
  "textJoin",
  "stringLength",
  "stringMatch",
  "stringSlice",
  "stringSubstring",
  "stringAccess",
  "numberMath",
  "numberBits",
  "trimStart",
  "trimEnd",
  "item",
  "add",
  "sub",
  "mul",
  "rem",
  "lt",
  "eq",
  "if",
  "not",
  "trim",
  "key",
  "actor",
  "time",
  "utcDay",
]);

const integerOperators = new Map<ts.SyntaxKind, string>([
  [ts.SyntaxKind.PlusToken, "add"],
  [ts.SyntaxKind.MinusToken, "sub"],
  [ts.SyntaxKind.AsteriskToken, "mul"],
  [ts.SyntaxKind.PercentToken, "rem"],
]);

const numericComparisons = new Map<ts.SyntaxKind, string>([
  [ts.SyntaxKind.EqualsEqualsEqualsToken, "eq"],
  [ts.SyntaxKind.ExclamationEqualsEqualsToken, "ne"],
  [ts.SyntaxKind.LessThanToken, "lt"],
  [ts.SyntaxKind.LessThanEqualsToken, "le"],
  [ts.SyntaxKind.GreaterThanToken, "gt"],
  [ts.SyntaxKind.GreaterThanEqualsToken, "ge"],
]);

const numericPredicates = new Set([
  ...numericComparisons.values(),
  "isNaN",
  "isFinite",
  "isSafeInteger",
]);

const compoundAssignments = new Map<ts.SyntaxKind, string>([
  [ts.SyntaxKind.PlusEqualsToken, "add"],
  [ts.SyntaxKind.MinusEqualsToken, "sub"],
  [ts.SyntaxKind.AsteriskEqualsToken, "mul"],
  [ts.SyntaxKind.PercentEqualsToken, "rem"],
]);

function numericLiteral(value: number): Expr {
  const bytes = new DataView(new ArrayBuffer(8));
  bytes.setFloat64(0, value, false);
  return {
    $: "numberBits",
    bits: bytes.getBigUint64(0, false).toString(16).padStart(16, "0"),
  };
}

function numericOperation(method: string, args: Expr[]): Expr {
  return { $: "numberMath", method, args };
}

function isHandlerScalar(type: ts.Type): boolean {
  return type.isUnion()
    ? type.types.every(isHandlerScalar)
    : !!(type.flags & (ts.TypeFlags.StringLike | ts.TypeFlags.NumberLike |
      ts.TypeFlags.BooleanLike | ts.TypeFlags.Null));
}

function includesType(type: ts.Type, flags: ts.TypeFlags): boolean {
  return type.isUnion()
    ? type.types.some((part) => (part.flags & flags) !== 0)
    : (type.flags & flags) !== 0;
}

// Request paths survive aliases and reordering. Literal payload text is not
// an identity, but a literal row address identifies a different destination.
function writeRoles(write: Put): (string | string[])[] {
  const roles = new Set<string>();
  const read = (expr: Expr, part: string) => {
    if (!expr || typeof expr !== "object") return;
    if (!Array.isArray(expr)) {
      if (expr.$ === "arg" && typeof expr.name === "string") {
        roles.add(JSON.stringify([part, expr.name]));
        return;
      }
      if (expr.$ === "input" && Array.isArray(expr.path)) {
        roles.add(JSON.stringify([part, expr.arg ?? null, expr.path]));
        return;
      }
    }
    for (const value of Object.values(expr)) read(value, part);
  };
  read(write.key, "key");
  for (const value of Object.values(write.fields)) read(value, "value");
  return [
    typeof write.key === "string" ? write.key : [],
    [...roles].sort(),
  ];
}

export class Refusal extends Error {
  constructor(readonly node: ts.Node, code: string, message: string) {
    super(message);
    this.name = code;
  }
}

// Case labels give a write its durable declaration identity across source reordering.
function nameCaseWrites(
  steps: Instruction[],
  labels: Scalar[] | null,
  clause: ts.CaseOrDefaultClause,
) {
  for (const action of steps) {
    if (action.op === "put") {
      const nested: (Scalar[] | null)[] = action.caseSite
        ? JSON.parse(action.caseSite)
        : [];
      action.caseSite = JSON.stringify([labels, ...nested]);
      if (new TextEncoder().encode(action.caseSite).length > 1024) {
        refuse(clause, "Use shorter switch case labels for this write site");
      }
    } else if (action.op === "if") {
      nameCaseWrites(action.then, labels, clause);
      nameCaseWrites(action.else, labels, clause);
    } else if (action.op === "each" || action.op === "eachInput") {
      nameCaseWrites(action.steps, labels, clause);
    }
  }
}

function refuse(node: ts.Node, message: string): never {
  throw new Refusal(node, "Unsupported", message);
}

interface FoundRow {
  table: string;
  key: Expr;
  natural?: true;
}

interface QueryBinding {
  kind: "query";
  closure: ts.ArrowFunction;
  scope: Bindings;
}

type InputPath = {
  $: "input";
  arg?: string;
  callback?: number;
  path: string[];
};

function usesInput(node: unknown): boolean {
  if (Array.isArray(node)) return node.some(usesInput);
  if (!node || typeof node !== "object") return false;
  const object = node as Record<string, unknown>;
  return object.$ === "input" || object.$ === "inputPresent" ||
    object.$ === "arrayIncludes" || object.$ === "arraySome" ||
    object.$ === "arrayEvery" || object.$ === "arrayMap" ||
    object.$ === "arrayFilter" || object.$ === "arrayJoin" ||
    object.$ === "stringSplit" || object.op === "eachInput" ||
    Object.values(object).some(usesInput);
}

interface ChildField {
  kind: "childField";
  table: string;
  owner: string;
  field: string;
}

const childFieldKey = (reference: ChildField): Expr => ({
  $: "arg",
  name: reference.owner,
});

type Bindings = Map<
  ts.Symbol,
  | { kind: "table"; name: string }
  | ChildField
  | { kind: "actor" }
  | { kind: "random" }
  | { kind: "handlerContext" }
  | { kind: "inputPath"; value: InputPath }
  | { kind: "localArray"; slot: number }
  | {
    kind: "item";
    table: string;
  }
  | {
    kind: "expression";
    node: ts.Expression;
  }
  | { kind: "lowered"; value: Expr; number?: true; mutable?: true }
  | { kind: "foundRow"; row: FoundRow }
  | { kind: "ownedRow"; present: Expr; fields: Map<string, Expr> }
  | QueryBinding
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

function isScalarDefault(value: unknown): value is string | number | boolean {
  return typeof value === "string" || typeof value === "number" ||
    typeof value === "boolean";
}

function stripParens(node: ts.Expression): ts.Expression {
  return ts.isParenthesizedExpression(node)
    ? stripParens(node.expression)
    : node;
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

export interface InputDescriptor {
  type: "string" | "integer" | "boolean" | "json";
  required: boolean;
}

export class Lowering {
  #checker: ts.TypeChecker;
  #program: ts.Program;
  #tables: Record<string, Table> = {};
  #ownedValues = new Set<string>();
  #sessionScalars = new Map<string, Scalar>();

  get sessionRelations(): string[] {
    return [...this.#sessionScalars.keys()].sort();
  }
  #arrayCallbackDepth = 0;
  #capturesArrayCallbacks = false;
  #capturesNumericLocals = false;
  #capturesLocalArrays = false;
  readonly verbInputs: Record<
    string,
    { args: Record<string, InputDescriptor> }
  > = Object.create(null);
  template?: TemplateNode[];
  queryBinding?:
    | {
      kind: "provider";
      relation: string;
      key: string;
      fields: string[];
      limit: number;
    }
    | {
      kind: "consumer";
      relation: string;
      key: string;
      parameterRelation: string;
      parameterField: string;
    }
    | {
      kind: "referenceProvider";
      relation: string;
      key: string;
      fields: string[];
    }
    | { kind: "referenceConsumer"; relation: string; key: string };
  publicReferenceLookup?: PublicReferenceLookup;
  publicItemProseReferences?: {
    window: string;
    number: string;
    title: string;
    body: string;
  };
  publicItemEditedWindow?: {
    entries: Record<string, string>;
    changes: Record<string, string>;
    output: string;
    collection: string;
  };
  publicItemChildWindow?: {
    relation: string;
    parent: string;
    order: string;
    retiredAt: string;
    output: string;
    collection: string;
    fields: string[];
    limit: number;
  };
  publicItemRoute?: "key" | "number";
  publicActivityWindow?: {
    window: string;
    position: string;
    output: string;
    clock?: string;
    clockRelation?: string;
    clockFields?: string[];
  };
  webLinkInput?: {
    verb: string;
    url: string;
    label: string;
    kind: string;
    kinds: string[];
  };
  #webLinkDeclaration?: ts.Node;
  publicItemArchive?: {
    output: string;
    fields: string[];
    summary?: { window: string; fields: string[] };
    protection?: "immutable";
  };
  publicRecordLookup?: {
    window: string;
    fields: string[];
    ownership?: "issuer";
    activity?: string;
  };
  publicSearchLookup?: {
    window: string;
    position: string;
    title: string;
    body: string;
  };
  publicTextIndex?: { relation: string; referenceField: string };
  mixedIssuerStorage?: { relation: string; columns: Record<string, string> };
  readonly sourceModules: Record<string, string> = Object.create(null);
  readonly rowLinks = new Map<string, string>();
  #readPatterns = new Map<ts.Symbol, ts.ArrowFunction>();
  #helpers = new Map<ts.Symbol, {
    parameters: readonly ts.ParameterDeclaration[];
    body: ts.ConciseBody;
  }>();
  #activeHelpers = new Set<ts.Symbol>();
  #remainingWriteCalls = 0;
  #usedHelpers = new Set<ts.Symbol>();
  #siblingHelperSymbols = new Set<ts.Symbol>();
  #remainingSiblingCalls = 1024;
  #capturesRowBindings = false;
  #keyOrderedViewSources = new Map<string, ts.Node>();
  #localRelations = new Set<string>();
  #pushSites = new Map<Instruction, { node: ts.Node; label?: string }>();
  #writeNodes = new Map<Put, ts.Node>();
  #writeLabels = new Map<Put, string>();

  readonly fieldPolicies = new Map<string, Map<string, FieldPolicy>>();
  readonly flowSites = new Map<Instruction, ts.Node>();
  readonly flowReads = new Map<Expr, ts.Node>();
  readonly flowOutputs = new Map<
    string,
    { node: ts.Node; policy: FieldPolicy }
  >();
  readonly flowPredicates = new Map<object, Map<string, ts.Node>>();
  readonly flowOrderKeys = new Map<object, ts.Node>();
  readonly flowReferences = new Map<object, ts.Node>();

  constructor(
    program: ts.Program,
    private readonly reportFlows = false,
    private readonly debug = false,
  ) {
    this.#program = program;
    this.#checker = program.getTypeChecker();
  }

  #symbol(node: ts.Node): ts.Symbol {
    return this.#checker.getSymbolAtLocation(node) ??
      refuse(node, "Resolve this name in the module");
  }

  #definition(node: ts.Node): ts.Symbol {
    const symbol = this.#symbol(node);
    return symbol.flags & ts.SymbolFlags.Alias
      ? this.#checker.getAliasedSymbol(symbol)
      : symbol;
  }

  #siblingHelpers(entry: ts.ImportDeclaration, specifier: string): void {
    const clause = entry.importClause;
    const named = clause?.namedBindings;
    if (
      !named || !ts.isNamedImports(named) || clause?.name ||
      clause?.isTypeOnly ||
      !named.elements.length ||
      named.elements.some((element) => element.isTypeOnly)
    ) {
      return refuse(
        entry,
        "Use named scalar helper imports from a sibling .ts module",
      );
    }
    const module = this.#definition(entry.moduleSpecifier).valueDeclaration;
    if (!module || !ts.isSourceFile(module)) {
      return refuse(entry, "Resolve the sibling helper module");
    }
    const name = specifier.slice(2);
    if (!Object.hasOwn(this.sourceModules, name)) {
      for (const statement of module.statements) {
        if (
          ts.isInterfaceDeclaration(statement) ||
          ts.isTypeAliasDeclaration(statement)
        ) {
          continue;
        }
        if (
          ts.isFunctionDeclaration(statement) && statement.name &&
          statement.body &&
          !statement.asteriskToken &&
          statement.modifiers?.every((modifier) =>
              modifier.kind === ts.SyntaxKind.ExportKeyword
            ) !== false
        ) {
          this.#registerSiblingHelper(
            statement.name,
            statement,
            statement.body,
          );
          continue;
        }
        if (
          ts.isVariableStatement(statement) &&
          statement.declarationList.flags & ts.NodeFlags.Const &&
          statement.modifiers?.every((modifier) =>
              modifier.kind === ts.SyntaxKind.ExportKeyword
            ) !== false
        ) {
          for (const declaration of statement.declarationList.declarations) {
            if (
              !ts.isIdentifier(declaration.name) || !declaration.initializer
            ) {
              return refuse(declaration, "Declare a named scalar helper");
            }
            const arrow = callback(declaration.initializer);
            this.#registerSiblingHelper(declaration.name, arrow, arrow.body);
          }
          continue;
        }
        return refuse(
          statement,
          "Sibling helper modules contain only types and scalar helper functions",
        );
      }
      this.sourceModules[name] = module.text;
    }
    for (const imported of named.elements) {
      if (!this.#siblingHelperSymbols.has(this.#definition(imported.name))) {
        refuse(imported, "Import a declared scalar helper function");
      }
    }
  }

  #registerSiblingHelper(
    name: ts.Identifier,
    declaration: ts.FunctionDeclaration | ts.ArrowFunction,
    body: ts.ConciseBody,
  ): void {
    const signature = this.#checker.getSignatureFromDeclaration(declaration);
    if (
      declaration.typeParameters || !signature ||
      !isHandlerScalar(this.#checker.getReturnTypeOfSignature(signature)) ||
      declaration.parameters.some((parameter) =>
        !ts.isIdentifier(parameter.name) || parameter.name.text === "this" ||
        parameter.questionToken || parameter.initializer ||
        parameter.dotDotDotToken ||
        !isHandlerScalar(this.#checker.getTypeAtLocation(parameter))
      )
    ) {
      return refuse(
        declaration,
        "Accept and return explicitly checked scalar values in a sibling helper",
      );
    }
    const symbol = this.#symbol(name);
    this.#helpers.set(symbol, { parameters: declaration.parameters, body });
    this.#siblingHelperSymbols.add(symbol);
  }

  #childHandlers(
    entry: ts.ImportDeclaration,
    handlers: Map<ts.Symbol, ts.ArrowFunction>,
    children: Map<ts.Symbol, ts.VariableDeclaration>,
  ) {
    const named = entry.importClause?.namedBindings;
    if (!named || !ts.isNamedImports(named) || entry.importClause?.name) {
      return refuse(entry, "Use named imports from one local child module");
    }
    const root = this.#definition(entry.moduleSpecifier).valueDeclaration;
    if (!root || !ts.isSourceFile(root)) {
      return refuse(entry, "Resolve the local child module");
    }
    if (ts.isStringLiteral(entry.moduleSpecifier)) {
      this.sourceModules[entry.moduleSpecifier.text.slice(2)] = root.text;
    }
    const imported = new Set(
      named.elements.map(({ name }) => this.#definition(name)),
    );
    for (const statement of root.statements) {
      if (ts.isImportDeclaration(statement)) {
        if (
          !ts.isStringLiteral(statement.moduleSpecifier) ||
          ![authoringImport, prototypeImport].includes(
            statement.moduleSpecifier.text,
          ) ||
          !statement.importClause
        ) {
          return refuse(
            statement,
            "Child modules import only the row authoring API",
          );
        }
      } else if (
        ts.isInterfaceDeclaration(statement) ||
        ts.isTypeAliasDeclaration(statement)
      ) {
        continue;
      } else if (
        ts.isVariableStatement(statement) &&
        statement.declarationList.flags & ts.NodeFlags.Const
      ) {
        for (const declaration of statement.declarationList.declarations) {
          const value = declaration.initializer;
          if (!value || !ts.isIdentifier(declaration.name)) {
            return refuse(declaration, "Declare a named child or handler");
          }
          const name = this.#symbol(declaration.name);
          if (
            this.#isCall(value, "childPattern", prototype, 3) ||
            this.#isCall(value, "childPattern", prototype, 4) ||
            this.#isCall(value, "forwardChildPattern", prototype, 3)
          ) {
            if (imported.has(name)) children.set(name, declaration);
            continue;
          }
          const handler = callback(this.#call(value, "handler").arguments[0]);
          if (imported.has(name)) handlers.set(name, handler);
        }
      } else {return refuse(
          statement,
          "Child modules contain types, handlers and child components",
        );}
    }
  }

  #intrinsic(node: ts.Node, name: string, file = authoring): boolean {
    let symbol = this.#symbol(node);
    if (symbol.flags & ts.SymbolFlags.Alias) {
      symbol = this.#checker.getAliasedSymbol(symbol);
    }
    return symbol.name === name &&
      (symbol.declarations ?? []).some((declaration) =>
        ts.sys.resolvePath(declaration.getSourceFile().fileName) ===
          ts.sys.resolvePath(file)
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
    let seed: ts.Expression | undefined;
    const handlers = new Map<ts.Symbol, ts.ArrowFunction>();
    const children = new Map<ts.Symbol, ts.VariableDeclaration>();
    for (const statement of source.statements) {
      if (ts.isImportDeclaration(statement)) {
        if (
          ts.isStringLiteral(statement.moduleSpecifier) &&
          childImport.test(statement.moduleSpecifier.text)
        ) {
          this.#childHandlers(statement, handlers, children);
          continue;
        }
        if (
          ts.isStringLiteral(statement.moduleSpecifier) &&
          helperImport.test(statement.moduleSpecifier.text)
        ) {
          this.#siblingHelpers(statement, statement.moduleSpecifier.text);
          continue;
        }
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
      } else if (ts.isFunctionDeclaration(statement)) {
        if (
          !statement.name || !statement.body || statement.asteriskToken ||
          statement.modifiers?.length ||
          statement.parameters.some((parameter) =>
            !ts.isIdentifier(parameter.name) || parameter.initializer ||
            parameter.dotDotDotToken
          )
        ) {
          refuse(
            statement,
            "Declare a pure module-local helper with named parameters",
          );
        }
        this.#helpers.set(this.#symbol(statement.name), {
          parameters: statement.parameters,
          body: statement.body,
        });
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
          if (
            this.#isCall(
              declaration.initializer,
              "exportQuery",
              prototype,
              4,
            ) ||
            this.#isCall(declaration.initializer, "inputQuery", prototype, 4)
          ) {
            const [relation, key, third, fourth] =
              declaration.initializer.arguments;
            if (
              this.queryBinding || !ts.isStringLiteral(relation) ||
              !ts.isStringLiteral(key)
            ) {
              refuse(
                declaration,
                "Declare one query binding with literal relation and key names",
              );
            }
            if (
              this.#isCall(declaration.initializer, "exportQuery", prototype, 4)
            ) {
              if (
                !ts.isArrayLiteralExpression(third) ||
                !ts.isNumericLiteral(fourth) ||
                !Number.isInteger(Number(fourth.text)) ||
                Number(fourth.text) < 1 ||
                Number(fourth.text) > 128
              ) {
                refuse(
                  declaration,
                  "Declare a fixed projection and query limit between 1 and 128",
                );
              }
              this.queryBinding = {
                kind: "provider",
                relation: relation.text,
                key: key.text,
                fields: third.elements.map((field) => {
                  if (!ts.isStringLiteral(field)) {
                    return refuse(field, "Name an exported field");
                  }
                  return field.text;
                }),
                limit: Number(fourth.text),
              };
            } else {
              if (!ts.isStringLiteral(third) || !ts.isStringLiteral(fourth)) {
                refuse(declaration, "Name the selector relation and field");
              }
              this.queryBinding = {
                kind: "consumer",
                relation: relation.text,
                key: key.text,
                parameterRelation: third.text,
                parameterField: fourth.text,
              };
            }
            continue;
          }
          if (
            this.#isCall(
              declaration.initializer,
              "exportReference",
              prototype,
              3,
            ) ||
            this.#isCall(
              declaration.initializer,
              "inputReference",
              prototype,
              2,
            )
          ) {
            const [relation, key, fields] = declaration.initializer.arguments;
            if (
              this.queryBinding || !ts.isStringLiteral(relation) ||
              !ts.isStringLiteral(key)
            ) {
              refuse(
                declaration,
                "Declare one binding with literal relation and key names",
              );
            }
            if (fields) {
              if (!ts.isArrayLiteralExpression(fields)) {
                refuse(
                  fields,
                  "Declare the exported reference fields as an array",
                );
              }
              this.queryBinding = {
                kind: "referenceProvider",
                relation: relation.text,
                key: key.text,
                fields: fields.elements.map((field) => {
                  if (!ts.isStringLiteral(field)) {
                    return refuse(field, "Name an exported field");
                  }
                  return field.text;
                }),
              };
            } else {
              this.queryBinding = {
                kind: "referenceConsumer",
                relation: relation.text,
                key: key.text,
              };
            }
            continue;
          }
          if (
            this.#isCall(
              declaration.initializer,
              "publicReferenceLookup",
              prototype,
              6,
            )
          ) {
            if (this.publicReferenceLookup) {
              refuse(declaration, "Declare one public reference lookup");
            }
            const values = declaration.initializer.arguments;
            const names = values.slice(0, 5).map((value) =>
              this.#referenceName(value)
            );
            const projection = values[5];
            if (
              !ts.isArrayLiteralExpression(projection) ||
              !projection.elements.length ||
              projection.elements.length > 8
            ) {
              refuse(
                projection,
                "Declare one to eight public reference fields",
              );
            }
            const [window, links, sourceKey, targetKey, output] = names;
            const fields = projection.elements.map((value) =>
              this.#referenceName(value)
            );
            if (
              new Set(fields).size !== fields.length || fields.includes("key")
            ) {
              refuse(
                projection,
                "Choose distinct fields apart from the reference key",
              );
            }
            this.publicReferenceLookup = {
              window,
              links,
              sourceKey,
              targetKey,
              output,
              fields,
            };
            continue;
          }
          if (
            this.#isCall(
              declaration.initializer,
              "publicRecordLookup",
              prototype,
              2,
            ) || this.#isCall(
              declaration.initializer,
              "publicRecordLookup",
              prototype,
              3,
            )
          ) {
            if (this.publicRecordLookup) {
              refuse(declaration, "Declare one public record lookup");
            }
            const [window, projection, detail] =
              declaration.initializer.arguments;
            const details: { ownership?: "issuer"; activity?: string } = {};
            if (detail) {
              if (
                !ts.isObjectLiteralExpression(detail) ||
                !detail.properties.length
              ) {
                refuse(detail, "Use literal public record detail options");
              }
              for (const option of detail.properties) {
                if (
                  !ts.isPropertyAssignment(option) ||
                  !ts.isIdentifier(option.name)
                ) {
                  refuse(option, "Use named public record detail options");
                }
                if (
                  option.name.text === "ownership" &&
                  details.ownership === undefined &&
                  ts.isStringLiteral(option.initializer) &&
                  option.initializer.text === "issuer"
                ) {
                  details.ownership = "issuer";
                } else if (
                  option.name.text === "activity" &&
                  details.activity === undefined
                ) {
                  details.activity = this.#referenceName(option.initializer);
                } else {
                  refuse(
                    option,
                    "Use one issuer ownership option and one activity projection",
                  );
                }
              }
            }
            if (
              !ts.isArrayLiteralExpression(projection) ||
              !projection.elements.length || projection.elements.length > 8
            ) {
              refuse(projection, "Declare one to eight public record fields");
            }
            const fields = projection.elements.map((field) =>
              this.#referenceName(field)
            );
            if (
              new Set(fields).size !== fields.length ||
              fields.some((field) => field === "key" || field === "issuer")
            ) {
              refuse(
                projection,
                "Choose distinct record fields apart from key and issuer",
              );
            }
            this.publicRecordLookup = {
              window: this.#referenceName(window),
              fields,
              ...details,
            };
            continue;
          }
          if (
            this.#isCall(
              declaration.initializer,
              "publicItemRoute",
              prototype,
              1,
            )
          ) {
            const key = declaration.initializer.arguments[0];
            if (
              this.publicItemRoute || !ts.isStringLiteral(key) ||
              (key.text !== "key" && key.text !== "number")
            ) {
              refuse(
                declaration,
                "Declare one supported public item key format",
              );
            }
            this.publicItemRoute = key.text;
            continue;
          }
          if (
            this.#isCall(
              declaration.initializer,
              "publicActivityWindow",
              prototype,
              3,
            ) ||
            this.#isCall(
              declaration.initializer,
              "publicActivityWindow",
              prototype,
              4,
            ) || this.#isCall(
              declaration.initializer,
              "publicActivityWindow",
              prototype,
              5,
            ) || this.#isCall(
              declaration.initializer,
              "publicActivityWindow",
              prototype,
              6,
            )
          ) {
            const [
              window,
              position,
              output,
              clock,
              clockRelation,
              clockFields,
            ] = declaration.initializer.arguments;
            if (
              clockFields &&
              (!ts.isArrayLiteralExpression(clockFields) ||
                clockFields.elements.length !== 3)
            ) {
              refuse(
                clockFields,
                "Declare three literal activity metadata fields",
              );
            }
            if (this.publicActivityWindow) {
              refuse(declaration, "Declare one public activity window");
            }
            this.publicActivityWindow = {
              window: this.#referenceName(window),
              position: this.#referenceName(position),
              output: this.#referenceName(output),
              ...(clock && { clock: this.#referenceName(clock) }),
              ...(clockRelation && {
                clockRelation: this.#referenceName(clockRelation),
              }),
              ...(clockFields && ts.isArrayLiteralExpression(clockFields) && {
                clockFields: clockFields.elements.map((field) =>
                  this.#referenceName(field)
                ),
              }),
            };
            continue;
          }
          if (
            this.#isCall(declaration.initializer, "webLinkInput", prototype, 5)
          ) {
            if (this.webLinkInput) {
              refuse(declaration, "Declare one web link input");
            }
            const [event, url, label, kind, allowed] =
              declaration.initializer.arguments;
            if (!ts.isArrayLiteralExpression(allowed)) {
              return refuse(allowed, "Choose a literal list of web link kinds");
            }
            const fields = [url, label, kind].map((field) =>
              this.#referenceName(field)
            );
            const kinds = allowed.elements.map((option) =>
              ts.isStringLiteral(option) &&
                /^(?:[a-z][a-z0-9_-]{0,31})?$/.test(option.text)
                ? option.text
                : refuse(option, "Choose a short web link kind")
            );
            if (
              new Set(fields).size !== 3 || kinds.length < 1 ||
              kinds.length > 16 ||
              new Set(kinds).size !== kinds.length
            ) {
              return refuse(
                declaration,
                "Choose three distinct inputs and one to sixteen distinct web link kinds",
              );
            }
            this.webLinkInput = {
              verb: this.#referenceName(event),
              url: fields[0],
              label: fields[1],
              kind: fields[2],
              kinds,
            };
            this.#webLinkDeclaration = declaration;
            continue;
          }
          if (
            [2, 3, 4, 5].some((length) =>
              this.#isCall(
                declaration.initializer!,
                "publicItemArchive",
                prototype,
                length,
              )
            ) && ts.isCallExpression(declaration.initializer)
          ) {
            const args = declaration.initializer.arguments;
            const [output, projection] = args;
            const window = args.length >= 4 ? args[2] : undefined;
            const summary = args.length >= 4 ? args[3] : undefined;
            const protection = args.length % 2 === 1 ? args.at(-1) : undefined;
            if (
              protection &&
              (!ts.isStringLiteral(protection) ||
                protection.text !== "immutable")
            ) {
              refuse(protection, 'Use the "immutable" archive protection');
            }
            if (this.publicItemArchive) {
              refuse(declaration, "Declare one public item archive");
            }
            const reserved = [
              "actor",
              "authorship",
              "canEdit",
              "issuer",
              "role",
              "key",
              "constructor",
              "prototype",
            ];
            const archiveFields = (list: ts.Expression) => {
              if (
                !ts.isArrayLiteralExpression(list) ||
                list.elements.length < 1 || list.elements.length > 16
              ) {
                return refuse(list, "Declare one to sixteen archive fields");
              }
              const fields = list.elements.map((field) =>
                this.#referenceName(field)
              );
              if (
                new Set(fields).size !== fields.length ||
                fields.some((field) => reserved.includes(field))
              ) {
                return refuse(
                  list,
                  "Choose distinct, nonreserved archive fields",
                );
              }
              return fields;
            };
            const name = this.#referenceName(output);
            if (reserved.includes(name) || (summary && name === "activity")) {
              refuse(output, "Choose a nonreserved archive output name");
            }
            const fields = archiveFields(projection);
            if (summary) {
              const summaryFields = archiveFields(summary);
              if (summaryFields.some((field) => !fields.includes(field))) {
                refuse(
                  summary,
                  "Choose archive summary fields from the detail projection",
                );
              }
              this.publicItemArchive = {
                output: name,
                fields,
                summary: {
                  window: this.#referenceName(window!),
                  fields: summaryFields,
                },
              };
            } else {
              this.publicItemArchive = { output: name, fields };
            }
            if (protection) this.publicItemArchive.protection = "immutable";
            continue;
          }
          if (
            this.#isCall(
              declaration.initializer,
              "publicItemProseReferences",
              prototype,
              4,
            )
          ) {
            if (this.publicItemProseReferences) {
              refuse(declaration, "Declare one public prose reference binding");
            }
            const [window, number, title, body] = declaration.initializer
              .arguments.map(
                (field) => this.#referenceName(field),
              );
            this.publicItemProseReferences = { window, number, title, body };
            continue;
          }
          if (
            this.#isCall(
              declaration.initializer,
              "publicItemEditedWindow",
              prototype,
              1,
            )
          ) {
            if (this.publicItemEditedWindow) {
              refuse(declaration, "Declare one edited item child window");
            }
            const parse = (node: ts.Expression, keys: string[]) => {
              if (
                !ts.isObjectLiteralExpression(node) ||
                node.properties.length !== keys.length
              ) {
                return refuse(
                  node,
                  "Supply the complete literal item overlay binding",
                );
              }
              const result: Record<string, ts.Expression> = Object.create(null);
              for (const property of node.properties) {
                if (
                  !ts.isPropertyAssignment(property) ||
                  !ts.isIdentifier(property.name) ||
                  !keys.includes(property.name.text) ||
                  Object.hasOwn(result, property.name.text)
                ) {
                  return refuse(
                    property,
                    "Choose one of the declared item overlay fields",
                  );
                }
                result[property.name.text] = property.initializer;
              }
              return result;
            };
            const value = parse(declaration.initializer.arguments[0], [
              "entries",
              "changes",
              "output",
              "collection",
            ]);
            const strings = (node: ts.Expression, keys: string[]) =>
              Object.fromEntries(
                Object.entries(parse(node, keys)).map((
                  [name, value],
                ) => [name, this.#referenceName(value)]),
              );
            this.publicItemEditedWindow = {
              entries: strings(value.entries, [
                "relation",
                "parent",
                "order",
                "text",
              ]),
              changes: strings(value.changes, [
                "relation",
                "target",
                "parent",
                "retired",
                "text",
                "edited",
              ]),
              output: this.#referenceName(value.output),
              collection: this.#referenceName(value.collection),
            };
            continue;
          }
          if (
            this.#isCall(
              declaration.initializer,
              "publicItemChildWindow",
              prototype,
              8,
            )
          ) {
            if (this.publicItemChildWindow) {
              refuse(declaration, "Declare one public item child window");
            }
            const args = declaration.initializer.arguments;
            const [relation, parent, order, retiredAt, output, collection] =
              args.slice(0, 6).map((field) => this.#referenceName(field));
            const [fieldsNode, limitNode] = args.slice(6);
            if (
              !ts.isArrayLiteralExpression(fieldsNode) ||
              !ts.isNumericLiteral(limitNode)
            ) {
              return refuse(
                declaration,
                "Declare literal public child fields and a numeric bound",
              );
            }
            const fields = fieldsNode.elements.map((field) =>
              this.#referenceName(field)
            );
            const limit = Number(limitNode.text);
            const identifier = (name: string) =>
              /^[A-Za-z][A-Za-z0-9_]{0,63}$/.test(name) &&
              !["constructor", "prototype"].includes(name);
            if (
              ![
                relation,
                parent,
                order,
                retiredAt,
                output,
                collection,
                ...fields,
              ].every(identifier) ||
              new Set([parent, order, retiredAt]).size !== 3 ||
              !fields.length || fields.length > 12 ||
              new Set(fields).size !== fields.length ||
              fields.includes("id") || collection === "more" ||
              collection === "canAdd" ||
              !Number.isInteger(limit) || limit < 1 || limit > 100
            ) {
              return refuse(
                declaration,
                "Declare distinct public child fields and a limit of 1 to 100",
              );
            }
            this.publicItemChildWindow = {
              relation,
              parent,
              order,
              retiredAt,
              output,
              collection,
              fields,
              limit,
            };
            continue;
          }
          if (
            this.#isCall(
              declaration.initializer,
              "publicSearchLookup",
              prototype,
              4,
            )
          ) {
            if (this.publicSearchLookup) {
              refuse(declaration, "Declare one public search lookup");
            }
            const [window, position, title, body] = declaration.initializer
              .arguments.map(
                (field) => this.#referenceName(field),
              );
            this.publicSearchLookup = { window, position, title, body };
            continue;
          }
          if (
            this.#isCall(
              declaration.initializer,
              "publicTextIndex",
              prototype,
              2,
            )
          ) {
            if (this.publicTextIndex) {
              refuse(declaration, "Declare one public text index");
            }
            const [relation, referenceField] =
              declaration.initializer.arguments;
            this.publicTextIndex = {
              relation: this.#referenceName(relation),
              referenceField: this.#referenceName(referenceField),
            };
            continue;
          }
          if (
            this.#isCall(
              declaration.initializer,
              "mixedIssuerStorage",
              prototype,
              2,
            )
          ) {
            if (this.mixedIssuerStorage) {
              refuse(declaration, "Declare one mixed issuer layout");
            }
            const [relation, record] = declaration.initializer.arguments;
            const columns: Record<string, string> = Object.create(null);
            for (const property of object(record).properties) {
              if (!ts.isPropertyAssignment(property)) {
                refuse(property, "Declare a named physical column");
              }
              const field = propertyName(property.name);
              if (Object.hasOwn(columns, field)) {
                refuse(property, "Repeat no layout fields");
              }
              columns[field] = this.#referenceName(property.initializer);
            }
            this.mixedIssuerStorage = {
              relation: this.#referenceName(relation),
              columns,
            };
            continue;
          }
          if (this.#isCall(declaration.initializer, "seedRows", prototype)) {
            if (seed) refuse(declaration, "Declare a single initial row set");
            seed = declaration.initializer.arguments[0];
            continue;
          }
          if (
            ts.isArrowFunction(declaration.initializer) &&
            ts.isIdentifier(declaration.name)
          ) {
            const helper = callback(declaration.initializer);
            if (
              helper.parameters.some((parameter) =>
                !ts.isIdentifier(parameter.name)
              )
            ) {
              refuse(
                helper,
                "Declare a pure helper with named parameters",
              );
            }
            this.#helpers.set(this.#symbol(declaration.name), helper);
            continue;
          }
          if (
            ts.isCallExpression(declaration.initializer) &&
            (this.#intrinsic(
              declaration.initializer.expression,
              "childPattern",
              prototype,
            ) || this.#intrinsic(
              declaration.initializer.expression,
              "forwardChildPattern",
              prototype,
            ))
          ) {
            children.set(this.#symbol(declaration.name), declaration);
            continue;
          }
          if (
            ts.isIdentifier(declaration.name) &&
            this.#isCall(declaration.initializer, "pattern", authoring)
          ) {
            const body = callback(declaration.initializer.arguments[0]);
            if (
              body.parameters.length !== 1 ||
              !ts.isObjectBindingPattern(body.parameters[0].name) ||
              ts.isBlock(body.body)
            ) {
              refuse(
                body,
                "Use a read pattern with destructured inputs and an expression result",
              );
            }
            this.#readPatterns.set(this.#symbol(declaration.name), body);
            continue;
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
          item.initializer || item.dotDotDotToken || !ts.isIdentifier(item.name)
        ) {
          refuse(item, "Only the declared viewer is available");
        }
        const field = propertyName(item.propertyName ?? item.name);
        if (field === "viewer") {
          bindings.set(this.#symbol(item.name), { kind: "actor" });
        } else if (field === "utcDay") {
          bindings.set(this.#symbol(item.name), {
            kind: "lowered",
            value: { $: "utcDay" },
          });
        } else {
          return refuse(item, "Use the declared viewer or host UTC day");
        }
      }
    }
    const view: [string, Expr][] = [];
    const directViews: [string, ts.Expression][] = [];
    const events: [string, Instruction[]][] = [];
    const used = new Set<ts.Symbol>();
    const typedInputs: Record<string, EventFields> = Object.create(null);
    const eventSymbols = new Map<ts.Symbol, string>();
    const fieldReferences = new Map<string, ChildField>();
    const mountedReferences = new Set<string>();
    let templateSource: ts.Expression | undefined;
    const projectedTypes = new Map<string, ts.Type>();
    const outputType = this.reportFlows && call.typeArguments[1]
      ? this.#checker.getTypeFromTypeNode(call.typeArguments[1])
      : undefined;
    for (const property of object(this.#result(body, bindings)).properties) {
      if (
        !ts.isPropertyAssignment(property) &&
        !ts.isShorthandPropertyAssignment(property)
      ) {
        refuse(property, "Use named view values or bound verbs");
      }
      if (
        ts.isPropertyAssignment(property) &&
        ts.isComputedPropertyName(property.name) &&
        ts.isIdentifier(property.name.expression) &&
        this.#intrinsic(property.name.expression, "UI")
      ) {
        if (templateSource) refuse(property, "Export one authored template");
        templateSource = property.initializer;
        continue;
      }
      const name = propertyName(property.name);
      if (name === "$") refuse(property, "Choose a view name other than $");
      const value = ts.isPropertyAssignment(property)
        ? property.initializer
        : property.name;
      if (
        ts.isCallExpression(value) && ts.isIdentifier(value.expression) &&
        handlers.has(this.#definition(value.expression))
      ) {
        const symbol = this.#definition(value.expression);
        const handler = handlers.get(symbol)!;
        if (used.has(symbol)) {
          refuse(value, "Bind each handler once in this subset");
        }
        used.add(symbol);
        eventSymbols.set(symbol, name);
        const instructions = this.#handler(
          handler,
          value,
          bindings,
          (reference) => {
            if (fieldReferences.has(name)) {
              return refuse(value, "Bind one owning-row field per child verb");
            }
            fieldReferences.set(name, reference);
          },
        );
        const reference = fieldReferences.get(name);
        if (reference) {
          const [write] = instructions;
          if (
            instructions.length !== 1 || write.op !== "put" ||
            write.table !== reference.table || write.when !== undefined ||
            Object.keys(write.fields).length !== 1 ||
            !Object.hasOwn(write.fields, reference.field) ||
            JSON.stringify(write.key) !==
              JSON.stringify(childFieldKey(reference))
          ) {
            return refuse(
              value,
              "Write only the bound field once in this child verb",
            );
          }
        }
        events.push([name, instructions]);
        const input = this.#checker.getTypeAtLocation(handler.parameters[0]);
        const parameter = handler.parameters[0].name;
        const nested = ts.isObjectBindingPattern(parameter) &&
          parameter.elements.some((field) => !ts.isIdentifier(field.name));
        if (nested || usesInput(instructions)) {
          typedInputs[name] = eventFields(
            this.#checker,
            input,
            handler.parameters[0],
            refuse,
          );
        }
        this.verbInputs[name] = {
          args: Object.fromEntries(
            this.#checker.getPropertiesOfType(input).map((field) => {
              const required = !(field.flags & ts.SymbolFlags.Optional);
              const type = this.#checker.getTypeOfSymbolAtLocation(
                field,
                handler.parameters[0],
              );
              const members = (type.isUnion() ? type.types : [type]).filter(
                (member) =>
                  required || !(member.flags & ts.TypeFlags.Undefined),
              );
              const all = (flag: ts.TypeFlags) =>
                members.length > 0 &&
                members.every((member) => (member.flags & flag) !== 0);
              const kind: InputDescriptor["type"] = all(ts.TypeFlags.StringLike)
                ? "string"
                : all(ts.TypeFlags.BooleanLike)
                ? "boolean"
                : all(ts.TypeFlags.NumberLike)
                ? "integer"
                : "json";
              return [field.getName(), {
                type: kind,
                required,
              }];
            }),
          ),
        };
      } else {
        const direct = ts.isIdentifier(value)
          ? this.#binding(value, bindings)
          : undefined;
        if (direct?.kind === "table") {
          directViews.push([direct.name, value]);
          view.push([
            name,
            this.#readAt<Expr>({ $: "rows", table: direct.name }, value),
          ]);
        } else {
          view.push([name, this.#expr(value, bindings)]);
        }
        const output = outputType?.getProperty(name)?.valueDeclaration;
        if (output && ts.isPropertySignature(output) && output.type) {
          const { policy } = fieldPolicy(output.type, this.#checker);
          if (policy) this.flowOutputs.set(name, { node: value, policy });
        }
        projectedTypes.set(name, this.#checker.getTypeAtLocation(value));
      }
    }
    const containsFlatMap = (value: Expr): boolean => {
      if (Array.isArray(value)) return value.some(containsFlatMap);
      return !!value && typeof value === "object" &&
        (value.$ === "flatMapRows" ||
          Object.values(value).some(containsFlatMap));
    };
    const containsJoin = (value: Expr): boolean => {
      if (Array.isArray(value)) return value.some(containsJoin);
      return !!value && typeof value === "object" &&
        (value.$ === "joinRows" || value.$ === "summarizeRows" ||
          Object.values(value).some(containsJoin));
    };
    for (const [, value] of view) {
      if (
        containsJoin(value) &&
        !(value && typeof value === "object" && !Array.isArray(value) &&
          (value.$ === "joinRows" || value.$ === "summarizeRows"))
      ) {
        refuse(
          source,
          "Export the join or grouped summary directly as a view field",
        );
      }
    }
    const direct = view[0]?.[1];
    if (
      view.some(([, value]) => containsFlatMap(value)) &&
      !(view.length === 1 && direct && typeof direct === "object" &&
        !Array.isArray(direct) && direct.$ === "flatMapRows")
    ) {
      refuse(
        source,
        "Export the bounded flatMap directly as the only value projection",
      );
    }
    if (
      view.length !== 1 &&
      view.some(([, value]) =>
        value && typeof value === "object" && !Array.isArray(value) &&
        value.$ === "nearest"
      )
    ) {
      refuse(source, "Export nearest as the only value projection");
    }
    for (const [symbol, handler] of handlers) {
      if (!used.has(symbol)) {
        refuse(handler, "Export each declared handler as a bound verb");
      }
    }
    for (const [symbol, helper] of this.#helpers) {
      if (
        !this.#usedHelpers.has(symbol) &&
        !this.#siblingHelperSymbols.has(symbol)
      ) {
        refuse(
          helper.body,
          "Remove this unused helper or call it from the pattern",
        );
      }
    }
    if (this.webLinkInput && this.#webLinkDeclaration) {
      const { verb, url, label, kind } = this.webLinkInput;
      const args = this.verbInputs[verb]?.args;
      if (
        ![url, label, kind].every((field) =>
          args?.[field]?.type === "string" && args[field].required
        )
      ) {
        refuse(
          this.#webLinkDeclaration,
          "Bind a verb with three required string web link inputs",
        );
      }
    }
    if (templateSource) {
      this.template = lowerTemplate(
        templateSource,
        projectedTypes,
        this.#checker,
        (call, name) => this.#libraryMethod(call, name),
        this.verbInputs,
        typedInputs,
        (node, name) =>
          this.#intrinsic(
            node,
            name,
            name === "Kept" || name === "Principal" ? authoring : prototype,
          ),
        (node) => this.#definition(node),
        refuse,
        eventSymbols,
        (child) => children.delete(child),
        new Set(
          events.filter(([, steps]) => steps.length === 0).map(([name]) =>
            name
          ),
        ),
        new Map(events.flatMap(([verb, steps]) =>
          steps.flatMap((step) => {
            if (step.op !== "schedule" || step.sink !== "loopback") return [];
            const expression = step.payload;
            const field = expression && typeof expression === "object" &&
                !Array.isArray(expression) && expression.$ === "arg" &&
                typeof expression.name === "string"
              ? expression.name
              : undefined;
            return [[verb, field] as const];
          })
        )),
        new Map(
          events.flatMap(([verb, steps]) =>
            steps.flatMap((step) =>
              step.op === "schedule" && step.response
                ? [[verb, step.response] as const]
                : []
            )
          ),
        ),
        this.publicSearchLookup !== undefined,
        this.publicActivityWindow !== undefined,
        this.publicItemRoute !== undefined,
        this.publicItemRoute ? this.publicRecordLookup?.fields : undefined,
        this.publicRecordLookup?.activity,
        this.publicItemArchive &&
          {
            output: this.publicItemArchive.output,
            fields: this.publicItemArchive.fields,
          },
        this.publicItemArchive?.summary
          ? {
            output: this.publicItemArchive.output,
            fields: this.publicItemArchive.summary.fields,
          }
          : undefined,
        this.publicActivityWindow &&
          (!this.publicActivityWindow.clock ||
            this.publicActivityWindow.clockFields)
          ? this.publicActivityWindow.output
          : undefined,
        this.publicReferenceLookup !== undefined,
        (verb, owner, collection, hasState) => {
          const reference = fieldReferences.get(verb);
          if (!reference) return false;
          const projected = view.find(([name]) => name === collection)?.[1];
          if (
            hasState || owner !== reference.owner || !projected ||
            typeof projected !== "object" || Array.isArray(projected) ||
            projected.$ !== "rows" || projected.table !== reference.table
          ) {
            return refuse(
              body,
              "Mount the field reference on its owning relation",
            );
          }
          mountedReferences.add(verb);
          return true;
        },
        this.publicItemChildWindow,
        this.publicItemEditedWindow,
        this.publicItemProseReferences !== undefined,
      );
    }
    if (mountedReferences.size !== fieldReferences.size) {
      return refuse(body, "Mount each owning-row field verb in a keyed child");
    }
    for (const declaration of children.values()) {
      refuse(
        declaration,
        "Remove this unused child or render it in the template",
      );
    }
    const initial = seed ? this.#seed(seed) : {};
    this.#prepareAppends(events, initial);
    for (const [relation, node] of this.#keyOrderedViewSources) {
      if (this.#tables[relation].appendOrder) {
        return refuse(
          node,
          "Use a collection with canonical row-key order",
        );
      }
    }
    for (const [relation, node] of directViews) {
      if (!this.#tables[relation].appendOrder) {
        return refuse(
          node,
          "Expose an ordered append collection or project a declared view",
        );
      }
    }
    return {
      tables: this.#tables,
      initial,
      events: Object.fromEntries(events),
      ...(Object.keys(typedInputs).length ? { eventInputs: typedInputs } : {}),
      view: Object.fromEntries(view),
    };
  }

  /** Resolves permanent keyed write identities after switch and append lowering. */
  identifyKeyedWrites(
    events: Record<string, Instruction[]>,
    prior: readonly { path: string[]; retired?: true }[],
  ) {
    const priorSites = new Map<string, (string | undefined)[]>();
    for (const { path: [kind, verb, relation, site], retired } of prior) {
      if (kind !== "write" || retired) continue;
      const target = JSON.stringify([verb, relation]);
      const names = priorSites.get(target) ?? [];
      names.push(site);
      priorSites.set(target, names);
    }
    const walk = (steps: Instruction[], collect: (step: Put) => void) => {
      for (const step of steps) {
        if (step.op === "if") {
          walk(step.then, collect);
          walk(step.else, collect);
        } else if (step.op === "each" || step.op === "eachInput") {
          walk(step.steps, collect);
        } else if (step.op === "put" && step.allocationSite === undefined) {
          collect(step);
        }
      }
    };
    for (const [verb, steps] of Object.entries(events)) {
      const groups = new Map<string, Put[]>();
      walk(steps, (step) => {
        const target = JSON.stringify([step.table, step.caseSite ?? null]);
        const group = groups.get(target) ?? [];
        group.push(step);
        groups.set(target, group);
      });
      for (const writes of groups.values()) {
        const { table, caseSite } = writes[0];
        const priorNames = priorSites.get(JSON.stringify([verb, table])) ?? [];
        const prefix = `["keyed",${JSON.stringify(caseSite ?? null)},["roles",`;
        const bare = writes.filter((write) => !this.#writeLabels.has(write));
        if (bare.length > 1 && priorNames.includes(caseSite)) {
          return refuse(
            this.#writeNodes.get(bare[1])!,
            `Keep the existing ${table} write unlabelled and label the new sites`,
          );
        }
        const infer = bare.length > 1 ||
          priorNames.some((site) => site?.startsWith(prefix));
        const seen = new Set<string>();
        for (const write of writes) {
          const label = this.#writeLabels.get(write);
          if (!label && !infer) continue;
          const role = label ? ["label", label] : ["roles", writeRoles(write)];
          const site = JSON.stringify(["keyed", caseSite ?? null, role]);
          const node = this.#writeNodes.get(write)!;
          if (seen.has(site)) {
            return refuse(
              node,
              "Label indistinguishable keyed writes with distinct names",
            );
          }
          if (new TextEncoder().encode(site).length > 1024) {
            return refuse(node, "Use a shorter keyed write site label");
          }
          seen.add(site);
          write.caseSite = site;
        }
      }
    }
  }

  #prepareAppends(
    events: [string, Instruction[]][],
    initial: Record<string, unknown>,
  ) {
    const each = (
      instructions: Instruction[],
      visit: (steps: Instruction[], index: number) => void,
    ) => {
      for (let index = 0; index < instructions.length; index++) {
        const step = instructions[index];
        if (step.op === "if") {
          each(step.then, visit);
          each(step.else, visit);
        } else if (step.op === "each" || step.op === "eachInput") {
          each(step.steps, visit);
        } else visit(instructions, index);
      }
    };
    const ordered = new Map<string, ts.Node>();
    for (const [, instructions] of events) {
      const seen = new Set<string>();
      each(instructions, (steps, index) => {
        const step = steps[index];
        const site = this.#pushSites.get(step);
        if (step.op !== "put" || !site) return;
        if (site.label || seen.has(step.table)) {
          ordered.set(step.table, site.node);
        }
        seen.add(step.table);
      });
    }
    if (!ordered.size) return;
    for (const [table, source] of ordered) {
      const schema = this.#tables[table];
      if (Object.hasOwn(schema.fields, "__cf_append_order")) {
        return refuse(source, "The compiler owns the append order field");
      }
      schema.fields.__cf_append_order = "integer";
      schema.appendOrder = true;
    }
    for (const [, instructions] of events) {
      const signatures = new Set<string>();
      const guards = new Set<Instruction>();
      const lists = new Set<Instruction[]>();
      each(instructions, (steps, index) => {
        lists.add(steps);
        const step = steps[index];
        if (step.op !== "put" || !ordered.has(step.table)) return;
        const site = this.#pushSites.get(step);
        if (!site) {
          return refuse(
            this.flowSites.get(step) ?? ordered.get(step.table)!,
            "An ordered append collection cannot mix push with keyed upserts",
          );
        }
        const schema = this.#tables[step.table];
        if (
          schema.read !== "all" || Object.hasOwn(initial, step.table) ||
          this.queryBinding?.relation === step.table
        ) {
          return refuse(
            site.node,
            "Use a public, unseeded collection for multiple pushes",
          );
        }
        const roles = [
          ...new Set(
            Object.values(step.fields).flatMap((value) =>
              value && typeof value === "object" && !Array.isArray(value) &&
                value.$ === "arg" && typeof value.name === "string"
                ? [value.name]
                : []
            ),
          ),
        ].sort();
        const identity = site.label ? ["label", site.label] : ["roles", roles];
        const path = JSON.stringify([
          "append",
          step.caseSite ?? null,
          identity,
        ]);
        const signature = JSON.stringify([step.table, path]);
        if (signatures.has(signature)) {
          return refuse(
            site.node,
            "Label indistinguishable collection.push sites with distinct names",
          );
        }
        signatures.add(signature);
        step.caseSite = path;
        step.key = { $: "eventId" };
        step.allocationSite = "";
        // The append instruction itself checks the minted identity for freshness.
        guards.add(steps[index - 1]);
      });
      for (const list of lists) {
        for (let index = list.length - 1; index >= 0; index--) {
          if (guards.has(list[index])) list.splice(index, 1);
        }
      }
    }
  }

  #responseFields(call: ts.CallExpression) {
    const declaration = call.typeArguments?.[0];
    if (
      !declaration || call.typeArguments?.length !== 1 ||
      call.arguments.length !== 1
    ) {
      return refuse(
        call,
        "Specify one response record type and one explicit prompt",
      );
    }
    const type = this.#checker.getTypeFromTypeNode(declaration);
    const fields = this.#checker.getPropertiesOfType(type);
    if (
      !(type.flags & ts.TypeFlags.Object) ||
      this.#checker.getIndexInfosOfType(type).length ||
      fields.length === 0 || fields.length > 16
    ) {
      return refuse(declaration, "Declare 1 to 16 fixed response fields");
    }
    return Object.fromEntries(fields.map((field) => {
      const name = field.getName();
      const property = field.valueDeclaration;
      if (
        !property || !ts.isPropertySignature(property) ||
        field.flags & ts.SymbolFlags.Optional ||
        !/^[A-Za-z][A-Za-z0-9_]{0,63}$/.test(name) ||
        ["constructor", "prototype"].includes(name)
      ) {
        return refuse(
          property ?? declaration,
          "Declare a required, named response field",
        );
      }
      const flags =
        this.#checker.getTypeOfSymbolAtLocation(field, property).flags;
      const primitive = flags & ts.TypeFlags.String
        ? "string"
        : flags & ts.TypeFlags.Number
        ? "number"
        : flags & ts.TypeFlags.Boolean
        ? "boolean"
        : undefined;
      if (!primitive) {
        return refuse(
          property,
          "Use string, number or boolean for a response field",
        );
      }
      return [name, primitive] as const;
    }));
  }

  #sessionScalar(
    member: ts.PropertySignature,
    scope: ts.TypeReferenceNode,
  ): Table {
    const writable = scope.typeArguments?.[0];
    const defaulted = writable && ts.isTypeReferenceNode(writable) &&
        this.#intrinsic(writable.typeName, "Writable")
      ? writable.typeArguments?.[0]
      : undefined;
    if (
      !defaulted || !ts.isTypeReferenceNode(defaulted) ||
      !this.#intrinsic(defaulted.typeName, "Default") ||
      defaulted.typeArguments?.length !== 2
    ) {
      return refuse(
        member,
        "Declare PerSession<Writable<Default<Scalar, value>>>",
      );
    }
    const [valueType, initializer] = defaulted.typeArguments;
    const scalar = valueType.kind === ts.SyntaxKind.StringKeyword
      ? "string"
      : valueType.kind === ts.SyntaxKind.BooleanKeyword
      ? "boolean"
      : ts.isTypeReferenceNode(valueType) &&
          this.#intrinsic(valueType.typeName, "Integer", prototype)
      ? "integer"
      : undefined;
    if (!scalar || !ts.isLiteralTypeNode(initializer)) {
      return refuse(
        defaulted,
        "Use a required String, Integer, or Boolean literal default",
      );
    }
    const literal = initializer.literal;
    const value = ts.isStringLiteral(literal)
      ? literal.text
      : ts.isNumericLiteral(literal)
      ? Number(literal.text)
      : ts.isPrefixUnaryExpression(literal) &&
          literal.operator === ts.SyntaxKind.MinusToken &&
          ts.isNumericLiteral(literal.operand)
      ? -Number(literal.operand.text)
      : literal.kind === ts.SyntaxKind.TrueKeyword
      ? true
      : literal.kind === ts.SyntaxKind.FalseKeyword
      ? false
      : null;
    if (
      scalar === "integer"
        ? !Number.isSafeInteger(value)
        : scalar === "string"
        ? typeof value !== "string"
        : typeof value !== "boolean"
    ) {
      return refuse(
        initializer,
        "Give the session scalar a default of its declared type",
      );
    }
    if (typeof value === "string" && !value.isWellFormed()) {
      return refuse(
        initializer,
        "The installed row format requires well-formed Unicode literals",
      );
    }
    this.#sessionScalars.set(propertyName(member.name), value as Scalar);
    return { fields: { value: scalar }, write: "self", read: "self" };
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
          this.#intrinsic(member.type.typeName, "PerUser") ||
          this.#intrinsic(member.type.typeName, "PerSession"))
      ) {
        return refuse(
          member ?? input,
          "Declare a required PerSpace<Row[]> or PerUser<Row[]> table",
        );
      }
      if (this.#intrinsic(member.type.typeName, "PerSession")) {
        tables.push([
          propertyName(member.name),
          this.#sessionScalar(member, member.type),
        ]);
        continue;
      }
      const collection = member.type.typeArguments?.[0];
      const value = collection && ts.isTypeReferenceNode(collection) &&
          this.#intrinsic(collection.typeName, "Writable") &&
          this.#intrinsic(member.type.typeName, "PerUser")
        ? collection.typeArguments?.[0]
        : undefined;
      const owned =
        value && ts.isUnionTypeNode(value) && value.types.length === 2 &&
          value.types.some((item) =>
            ts.isLiteralTypeNode(item) &&
            item.literal.kind === ts.SyntaxKind.NullKeyword
          )
          ? value.types.find((item) =>
            !ts.isLiteralTypeNode(item) ||
            item.literal.kind !== ts.SyntaxKind.NullKeyword
          )
          : undefined;
      if (owned) this.#ownedValues.add(propertyName(member.name));
      const explicit = collection && ts.isTypeReferenceNode(collection) &&
          this.#intrinsic(collection.typeName, "LocalRelation", prototype)
        ? collection
        : undefined;
      if (explicit) this.#localRelations.add(propertyName(member.name));
      const element = collection &&
        (ts.isArrayTypeNode(collection)
          ? collection.elementType
          : explicit?.typeArguments?.[0] ?? owned);
      if (!element) {
        return refuse(member, "Use a scoped row array or LocalRelation");
      }
      const writeNode = explicit?.typeArguments?.[1];
      const readNode = explicit?.typeArguments?.[2];
      const write = owned
        ? "self"
        : writeNode
        ? this.#access(writeNode, ["owner", "writer", "self", "issuer"])
        : "issuer";
      const read = owned
        ? "self"
        : readNode
        ? this.#access(readNode, ["all", "self", "issuer"])
        : this.#intrinsic(member.type.typeName, "PerUser")
        ? "issuer"
        : "all";
      if (this.#intrinsic(member.type.typeName, "PerUser") && read === "all") {
        return refuse(member, "Keep PerUser rows in an actor-scoped relation");
      }
      if (read !== "all" && write !== read) {
        return refuse(
          readNode ?? member,
          `Use ${read} writes with ${read} reads`,
        );
      }
      const row = this.#checker.getTypeFromTypeNode(element);
      if (
        row.isUnionOrIntersection() || !(row.flags & ts.TypeFlags.Object) ||
        this.#checker.getIndexInfosOfType(row).length
      ) {
        return refuse(element, "Declare a fixed row record");
      }
      const statement = row.getProperties().find((field) =>
        field.name === "issuer"
      );
      if (
        write === "issuer" &&
        !statement?.declarations?.some((field) =>
          field.getSourceFile().fileName === authoring &&
          ts.isInterfaceDeclaration(field.parent) &&
          this.#intrinsic(field.parent.name, "Statement")
        )
      ) {
        return refuse(
          element,
          "Extend Statement for engine-attested rows",
        );
      }
      if (write !== "issuer" && statement) {
        return refuse(element, "Use issuer access for a Statement");
      }
      const fields: [string, ScalarField][] = write === "issuer"
        ? [["issuer", "string"]]
        : [];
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
            declaration ?? element,
            "Declare required scalar fields",
          );
        }
        const { scalar, policy } = this.reportFlows
          ? fieldPolicy(declaration.type, this.#checker)
          : { scalar: declaration.type, policy: undefined };
        if (policy) {
          const table = propertyName(member.name);
          const fields = this.fieldPolicies.get(table) ?? new Map();
          fields.set(propertyName(declaration.name), policy);
          this.fieldPolicies.set(table, fields);
        }
        const kind = scalar.kind;
        const integer = ts.isTypeReferenceNode(scalar) &&
          this.#intrinsic(scalar.typeName, "Integer", prototype);
        const rowLink = ts.isTypeReferenceNode(scalar) &&
          this.#intrinsic(scalar.typeName, "LocalRowLink", prototype);
        if (rowLink) {
          const table = propertyName(member.name);
          if (this.rowLinks.has(table)) {
            return refuse(
              declaration,
              "This local relation supports one parent edge",
            );
          }
          this.rowLinks.set(table, propertyName(declaration.name));
        }
        if (
          kind !== ts.SyntaxKind.StringKeyword &&
          kind !== ts.SyntaxKind.BooleanKeyword && !integer && !rowLink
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
            : kind === ts.SyntaxKind.StringKeyword || rowLink
            ? "string"
            : "boolean",
        ]);
      }
      tables.push([propertyName(member.name), {
        fields: Object.fromEntries(fields.sort(byName)),
        write,
        read,
      }]);
    }
    this.#tables = Object.fromEntries(tables.sort(byName));
  }

  #access<const Mode extends string>(
    node: ts.TypeNode,
    modes: readonly Mode[],
  ): Mode {
    if (ts.isLiteralTypeNode(node) && ts.isStringLiteral(node.literal)) {
      const mode = modes.find((item) =>
        item === node.literal.getText().slice(1, -1)
      );
      if (mode) return mode;
    }
    return refuse(node, "Declare a supported literal storage access mode");
  }

  #referenceName(node: ts.Node): string {
    if (
      !ts.isStringLiteral(node) ||
      !/^[A-Za-z][A-Za-z0-9_]{0,63}$/.test(node.text)
    ) {
      return refuse(
        node,
        "Use a literal relation, field, or output name",
      );
    }
    return node.text;
  }

  #seed(node: ts.Expression): Plan["initial"] {
    const properties = (expression: ts.Expression) =>
      object(expression).properties.map((item) => {
        if (!ts.isPropertyAssignment(item)) {
          return refuse(item, "Write initial values as named literals");
        }
        return [propertyName(item.name), item.initializer] as const;
      });
    return Object.fromEntries(
      properties(node).map(([table, rows]) => {
        if (
          !Object.hasOwn(this.#tables, table) ||
          this.#tables[table].write === "issuer"
        ) {
          return refuse(rows, "Seed only declared ordinary local rows");
        }
        const schema = this.#tables[table].fields;
        return [
          table,
          Object.fromEntries(
            properties(rows).map(([key, row]) => {
              const fields = properties(row);
              if (fields.length !== Object.keys(schema).length || !key) {
                return refuse(row, "Seed every declared row field");
              }
              return [
                key,
                Object.fromEntries(fields.map(([field, value]) => {
                  const item = this.#expr(value, new Map());
                  if (
                    !Object.hasOwn(schema, field) ||
                    schema[field] === "integer" &&
                      (!ts.isNumericLiteral(value) ||
                        !Number.isSafeInteger(item)) ||
                    schema[field] !== "integer" && typeof item !== schema[field]
                  ) {
                    return refuse(
                      value,
                      "Seed a literal matching its declared field",
                    );
                  }
                  return [field, item as Scalar];
                })),
              ];
            }),
          ),
        ];
      }),
    );
  }

  #ownedMethod(node: ts.Expression, bindings: Bindings, method: "get" | "set") {
    if (
      !ts.isCallExpression(node) ||
      !ts.isPropertyAccessExpression(node.expression) ||
      node.expression.name.text !== method ||
      !ts.isIdentifier(node.expression.expression) ||
      this.#checker.getResolvedSignature(node)?.declaration?.getSourceFile()
          .fileName !== authoring
    ) {
      return undefined;
    }
    const binding = this.#binding(node.expression.expression, bindings);
    return binding?.kind === "table" &&
        (this.#ownedValues.has(binding.name) ||
          this.#sessionScalars.has(binding.name))
      ? binding.name
      : undefined;
  }

  #childFieldMethod(
    node: ts.CallExpression,
    bindings: Bindings,
    method: string,
  ) {
    if (
      !ts.isPropertyAccessExpression(node.expression) ||
      !ts.isIdentifier(node.expression.expression) ||
      node.expression.name.text !== method ||
      this.#checker.getResolvedSignature(node)?.declaration?.getSourceFile()
          .fileName !== authoring
    ) return undefined;
    const binding = this.#binding(node.expression.expression, bindings);
    return binding?.kind === "childField" ? binding : undefined;
  }

  #relationMethod(node: ts.CallExpression, bindings: Bindings) {
    if (
      !ts.isPropertyAccessExpression(node.expression) ||
      !ts.isIdentifier(node.expression.expression) ||
      this.#checker.getResolvedSignature(node)?.declaration?.getSourceFile()
          .fileName !== prototype
    ) return undefined;
    const binding = this.#binding(node.expression.expression, bindings);
    return binding?.kind === "table"
      ? { table: binding.name, method: node.expression.name.text }
      : undefined;
  }

  #state(
    parameter: ts.ParameterDeclaration | undefined,
    references?: (name: string) => ChildField | undefined,
  ): Bindings {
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
      const reference = references?.(name);
      if (!reference && !Object.hasOwn(this.#tables, name)) {
        return refuse(item, "Bind a declared table or owning-row field");
      }
      bindings.set(
        this.#symbol(item.name),
        reference ?? { kind: "table", name },
      );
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
        const initializer = declaration.initializer;
        const query = this.#queryArgument(initializer, bindings);
        if (query) {
          bindings.set(this.#symbol(declaration.name), query);
          continue;
        }
        const row = this.#find(declaration.initializer, bindings, undefined);
        if (row) {
          bindings.set(this.#symbol(declaration.name), {
            kind: "foundRow",
            row,
          });
          continue;
        }
        const value = this.#expr(declaration.initializer, bindings, undefined, {
          allowRows: true,
        });
        const type = declaration.type;
        if (
          type && ts.isTypeReferenceNode(type) &&
          ts.isIdentifier(type.typeName) &&
          this.#intrinsic(type.typeName, "Kept", authoring)
        ) {
          if (
            !value || typeof value !== "object" || Array.isArray(value) ||
            value.$ !== "flatMapRows"
          ) {
            return refuse(
              declaration,
              "Kept requires a supported incremental row collection",
            );
          }
          bindings.set(this.#symbol(declaration.name), {
            kind: "lowered",
            value: { ...value, kept: true },
          });
        } else {
          bindings.set(this.#symbol(declaration.name), {
            kind: "expression",
            node: declaration.initializer,
          });
        }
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

  #readAt<T extends Expr>(expression: T, node: ts.Node): T {
    if (this.reportFlows) this.flowReads.set(expression, node);
    return expression;
  }

  #queryArgument(
    value: ts.Expression,
    bindings: Bindings,
  ): QueryBinding | undefined {
    if (ts.isArrowFunction(value)) {
      return {
        kind: "query",
        closure: callback(value),
        scope: new Map(bindings),
      };
    }
    if (ts.isIdentifier(value)) {
      const existing = this.#binding(value, bindings);
      if (existing?.kind === "query") return existing;
    }
    return undefined;
  }

  #applyReadPattern(
    node: ts.CallExpression,
    symbol: ts.Symbol,
    pattern: ts.ArrowFunction,
    bindings: Bindings,
  ): Expr {
    const inputs = pattern.parameters[0].name;
    if (!ts.isObjectBindingPattern(inputs) || ts.isBlock(pattern.body)) {
      return refuse(pattern, "Use a read pattern with named inputs");
    }
    if (this.#activeHelpers.has(symbol) || node.arguments.length !== 1) {
      return refuse(
        node,
        "Supply one binding object to a non-recursive read pattern",
      );
    }
    const properties = object(node.arguments[0]).properties;
    const values = new Map<string, ts.Expression>();
    for (const property of properties) {
      if (
        !ts.isPropertyAssignment(property) &&
        !ts.isShorthandPropertyAssignment(property)
      ) {
        return refuse(property, "Bind each read pattern input by name");
      }
      const name = propertyName(property.name);
      if (values.has(name)) return refuse(property, "Bind each input once");
      values.set(
        name,
        ts.isShorthandPropertyAssignment(property)
          ? property.name
          : property.initializer,
      );
    }
    const scope: Bindings = new Map();
    for (const input of inputs.elements) {
      if (
        input.dotDotDotToken || input.initializer ||
        !ts.isIdentifier(input.name)
      ) {
        return refuse(
          input,
          "Declare each required read pattern input explicitly",
        );
      }
      const name = propertyName(input.propertyName ?? input.name);
      const value = values.get(name);
      if (!value) return refuse(node, `Bind read pattern input ${name}`);
      values.delete(name);
      const key = this.#symbol(input.name);
      const query = this.#queryArgument(value, bindings);
      if (query) {
        scope.set(key, query);
      } else {
        const scalar = this.#expr(value, bindings);
        if (
          scalar !== null && typeof scalar === "object" &&
          (Array.isArray(scalar) || scalar.$ !== "get" ||
            typeof scalar.key !== "string" &&
              (!scalar.key || typeof scalar.key !== "object" ||
                Array.isArray(scalar.key) || scalar.key.$ !== "actor"))
        ) {
          return refuse(
            value,
            "Bind a scalar literal or a direct scalar field read",
          );
        }
        scope.set(key, { kind: "lowered", value: scalar });
      }
    }
    if (values.size) {
      return refuse(node, "Bind only declared read pattern inputs");
    }
    this.#activeHelpers.add(symbol);
    try {
      return this.#expr(pattern.body, scope);
    } finally {
      this.#activeHelpers.delete(symbol);
    }
  }

  #queryRows(
    call: ts.CallExpression,
    binding: QueryBinding,
    bindings: Bindings,
    limit: number | undefined,
  ): RowQuery {
    const { closure, scope } = binding;
    if (
      call.arguments.length !== closure.parameters.length ||
      call.arguments.length < 1 || call.arguments.length > 2
    ) {
      return refuse(call, "Pass one or two scalar arguments to the query");
    }
    if (limit === undefined || limit > 4096) {
      return refuse(
        call,
        "Project the query in an explicit sorted window of at most 4096 rows",
      );
    }
    const parameters = closure.parameters.map((parameter) => {
      if (
        !ts.isIdentifier(parameter.name) || parameter.dotDotDotToken ||
        parameter.initializer
      ) {
        return refuse(parameter, "Declare a named required query parameter");
      }
      return this.#symbol(parameter.name);
    });
    const filter = closure.body;
    if (
      !ts.isCallExpression(filter) ||
      !ts.isPropertyAccessExpression(filter.expression) ||
      !ts.isIdentifier(filter.expression.expression) ||
      !this.#libraryMethod(filter, "filter") || filter.arguments.length !== 1
    ) {
      return refuse(
        closure,
        "Bind a query over a declared relation with filter",
      );
    }
    const provider = this.#binding(filter.expression.expression, scope);
    if (provider?.kind !== "table" || this.fieldPolicies.has(provider.name)) {
      return refuse(
        closure,
        "Bind a query over an unannotated visible relation",
      );
    }
    const predicate = callback(filter.arguments[0]);
    const terms = ts.isBlock(predicate.body) ? [] : splitBinary(
      predicate.body,
      ts.SyntaxKind.AmpersandAmpersandToken,
    );
    if (terms.length < 1 || terms.length > 2) {
      return refuse(predicate, "Use one or two scalar equalities in a query");
    }
    const used = new Set<ts.Symbol>();
    for (const term of terms) {
      const right = ts.isBinaryExpression(term)
        ? stripParens(term.right)
        : undefined;
      const argument = right && ts.isBinaryExpression(right) &&
          right.operatorToken.kind === ts.SyntaxKind.QuestionQuestionToken
        ? stripParens(right.left)
        : right;
      if (
        !ts.isBinaryExpression(term) || !argument ||
        !ts.isIdentifier(argument) ||
        !ts.isPropertyAccessExpression(term.left) ||
        !["string", "integer", "boolean"].includes(
          this.#tables[provider.name].fields[term.left.name.text],
        )
      ) {
        return refuse(
          term,
          "Compare a visible scalar field with a query parameter or its captured default",
        );
      }
      const symbol = this.#symbol(argument);
      if (!parameters.includes(symbol)) {
        return refuse(argument, "Select a declared query parameter");
      }
      used.add(symbol);
    }
    if (used.size !== parameters.length) {
      return refuse(closure, "Use each declared query parameter");
    }
    const local = new Map(scope);
    for (const [index, parameter] of parameters.entries()) {
      local.set(parameter, {
        kind: "lowered",
        value: this.#expr(call.arguments[index], bindings),
      });
    }
    return this.#rows(filter, local) ??
      refuse(closure, "Bind a supported relation query");
  }

  #rows(
    node: ts.Expression,
    bindings: Bindings,
    event?: ts.Symbol,
    limit?: number,
  ): RowQuery | undefined {
    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression)) {
      const binding = this.#binding(node.expression, bindings);
      if (binding?.kind === "query") {
        return this.#queryRows(
          node,
          binding,
          bindings,
          event ? undefined : limit,
        );
      }
    }
    if (ts.isIdentifier(node)) {
      const binding = this.#binding(node, bindings);
      if (binding?.kind === "table") {
        return this.#readAt<RowQuery>({ $: "rows", table: binding.name }, node);
      }
      if (binding?.kind === "expression") {
        return this.#rows(binding.node, bindings, event, limit);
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
      if (
        !parameter || !ts.isIdentifier(parameter) || ts.isBlock(predicate.body)
      ) {
        return refuse(predicate, "Use a row equality predicate");
      }
      const terms = splitBinary(
        predicate.body,
        ts.SyntaxKind.AmpersandAmpersandToken,
      );
      const fields = new Map<string, Expr>();
      const predicates = new Map<string, ts.Node>();
      let requireKey: RowQuery["requireKey"];
      for (const term of terms) {
        if (ts.isCallExpression(term)) {
          const target = this.#relationMethod(term, bindings);
          const read = term.arguments[0];
          if (
            requireKey || target?.method !== "hasKey" ||
            term.arguments.length !== 1 ||
            !ts.isPropertyAccessExpression(read) ||
            this.#symbol(read.expression) !== this.#symbol(parameter) ||
            this.#tables[table.name].fields[read.name.text] !== "string"
          ) {
            return refuse(
              term,
              "Filter by one relation's key using a declared string field",
            );
          }
          requireKey = { table: target.table, field: read.name.text };
          if (this.reportFlows) this.flowReferences.set(requireKey, term);
          continue;
        }
        const comparison = this.#rowPredicate(
          term,
          parameter,
          this.#tables[table.name],
        );
        if (!comparison || comparison.unequal) {
          return refuse(
            term,
            "Filter by a Boolean row field or a strict equality",
          );
        }
        const { field, operand } = comparison;
        if (
          !Object.hasOwn(this.#tables[table.name].fields, field) ||
          fields.has(field)
        ) {
          return refuse(term, "Filter each declared column once");
        }
        if (this.reportFlows) predicates.set(field, term);
        fields.set(
          field,
          typeof operand === "boolean"
            ? operand
            : this.#expr(operand, bindings, event, {
              allowActor: field === "issuer",
            }),
        );
      }
      const where = Object.fromEntries(fields);
      if (this.reportFlows) this.flowPredicates.set(where, predicates);
      return this.#readAt<RowQuery>({
        $: "rows",
        table: table.name,
        where,
        ...(requireKey ? { requireKey } : {}),
      }, node);
    }
    return undefined;
  }

  #isCall<Name extends string>(
    node: ts.Expression,
    name: Name,
    file: string,
    arity = 1,
  ): node is ts.CallExpression & { readonly recognizedCallee: Name } {
    return ts.isCallExpression(node) && !node.questionDotToken &&
      ts.isIdentifier(node.expression) && node.arguments.length === arity &&
      this.#intrinsic(node.expression, name, file);
  }

  #find(
    node: ts.Expression,
    bindings: Bindings,
    event: ts.Symbol | undefined,
  ): FoundRow | undefined {
    if (ts.isIdentifier(node)) {
      const binding = this.#binding(node, bindings);
      if (binding?.kind === "foundRow") return binding.row;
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
      find.body.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken
    ) {
      return refuse(find, "Find a row with one strict equality predicate");
    }
    const { left, right } = find.body;
    if (
      this.#isCall(left, "rowKey", prototype) &&
      this.#symbol(left.arguments[0]) === this.#symbol(parameter)
    ) {
      return { table: table.name, key: this.#expr(right, bindings, event) };
    }
    const source = this.queryBinding;
    const field = ts.isPropertyAccessExpression(left)
      ? left.name.text
      : undefined;
    const supported = event
      ? source?.kind === "referenceProvider" &&
        source.relation === table.name && source.key === field
      : this.#localRelations.has(table.name);
    if (
      supported &&
      !this.fieldPolicies.has(table.name) &&
      ts.isPropertyAccessExpression(left) &&
      ts.isIdentifier(left.expression) &&
      this.#symbol(left.expression) === this.#symbol(parameter)
    ) {
      const field = left.name.text;
      const kind = this.#tables[table.name].fields[field];
      const rightType = this.#checker.getTypeAtLocation(right);
      const types = rightType.isUnion() ? rightType.types : [rightType];
      if (
        !(kind === "string" || kind === "integer") ||
        !types.every((type) =>
          (!event && Boolean(type.flags & ts.TypeFlags.Null)) ||
          this.#checker.isTypeAssignableTo(
            type,
            kind === "string"
              ? this.#checker.getStringType()
              : this.#checker.getNumberType(),
          )
        )
      ) {
        return refuse(
          right,
          "Compare a declared String or Integer field with a compatible value",
        );
      }
      if (event) this.#capturesRowBindings = true;
      else this.#keyOrderedViewSources.set(table.name, node);
      return {
        table: table.name,
        natural: true,
        key: this.#readAt<Expr>({
          $: "findKey",
          table: table.name,
          field,
          value: this.#expr(right, bindings, event),
        }, node),
      };
    }
    return refuse(
      find,
      "Find a row by its opaque key or this provider's declared natural key",
    );
  }

  #presentRow(
    condition: ts.Expression,
    bindings: Bindings,
    event?: ts.Symbol,
  ):
    | { row: FoundRow; receiver: ts.Expression }
    | undefined {
    if (ts.isParenthesizedExpression(condition)) {
      return this.#presentRow(condition.expression, bindings, event);
    }
    if (
      !ts.isBinaryExpression(condition) ||
      condition.operatorToken.kind !==
        ts.SyntaxKind.ExclamationEqualsEqualsToken ||
      !ts.isIdentifier(condition.right) ||
      condition.right.text !== "undefined" ||
      this.#symbol(condition.right).declarations?.length
    ) return undefined;
    const row = this.#find(condition.left, bindings, event);
    return row && { row, receiver: condition.left };
  }

  #predicateField(
    node: ts.Expression,
    parameter: ts.Identifier,
  ): string | undefined {
    return ts.isPropertyAccessExpression(node) &&
        ts.isIdentifier(node.expression) &&
        this.#symbol(node.expression) === this.#symbol(parameter)
      ? node.name.text
      : undefined;
  }

  #rowPredicate(
    node: ts.Expression,
    parameter: ts.Identifier,
    table: Table,
  ):
    | { field: string; operand: ts.Expression | boolean; unequal: boolean }
    | undefined {
    if (ts.isParenthesizedExpression(node)) {
      return this.#rowPredicate(node.expression, parameter, table);
    }
    if (ts.isBinaryExpression(node)) {
      const unequal =
        node.operatorToken.kind === ts.SyntaxKind.ExclamationEqualsEqualsToken;
      if (
        !unequal &&
        node.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken
      ) return undefined;
      const left = this.#predicateField(node.left, parameter);
      const right = this.#predicateField(node.right, parameter);
      if (left !== undefined && right === undefined) {
        return { field: left, operand: node.right, unequal };
      }
      if (right !== undefined && left === undefined) {
        return { field: right, operand: node.left, unequal };
      }
      return undefined;
    }
    const negated = ts.isPrefixUnaryExpression(node) &&
      node.operator === ts.SyntaxKind.ExclamationToken;
    const field = this.#predicateField(
      negated ? node.operand : node,
      parameter,
    );
    return field !== undefined && table.fields[field] === "boolean"
      ? { field, operand: !negated, unequal: false }
      : undefined;
  }

  #quantifier(
    node: ts.CallExpression,
    bindings: Bindings,
    event: ts.Symbol | undefined,
  ): Expr | undefined {
    const all = this.#libraryMethod(node, "every");
    if (
      (!all && !this.#libraryMethod(node, "some")) ||
      !ts.isPropertyAccessExpression(node.expression) ||
      !ts.isIdentifier(node.expression.expression)
    ) return undefined;
    const relation = this.#binding(node.expression.expression, bindings);
    if (relation?.kind !== "table") return undefined;
    if (node.arguments.length !== 1) {
      return refuse(node, "Use one relation quantifier predicate");
    }
    const predicate = callback(node.arguments[0]);
    const [parameter] = predicate.parameters;
    const table = this.#tables[relation.name];
    const comparison =
      predicate.parameters.length === 1 && ts.isIdentifier(parameter.name) &&
        !ts.isBlock(predicate.body)
        ? this.#rowPredicate(predicate.body, parameter.name, table)
        : undefined;
    if (!comparison) {
      return refuse(
        predicate,
        "Test a Boolean row field or compare one field using === or !==",
      );
    }
    const { field, operand, unequal } = comparison;
    const type = table.fields[field];
    const issuer = field === "issuer" && table.write === "issuer";
    const value = typeof operand === "boolean"
      ? operand
      : this.#expr(operand, bindings, event, { allowActor: issuer });
    const actor = value && typeof value === "object" && !Array.isArray(value) &&
      value.$ === "actor";
    const valid = issuer
      ? actor
      : (type === "string" && typeof value === "string") ||
        (type === "integer" && typeof value === "number") ||
        (type === "boolean" && typeof value === "boolean");
    if (!valid) {
      return refuse(
        typeof operand === "boolean" ? predicate : operand,
        "Use a compatible scalar literal or compare issuer with the viewer",
      );
    }
    return this.#readAt<Expr>({
      $: "quantify",
      table: relation.name,
      field,
      value,
      all,
      unequal,
    }, predicate.body);
  }

  #numericCall(
    node: ts.CallExpression,
    bindings: Bindings,
    event?: ts.Symbol,
  ): Expr | undefined {
    if (!ts.isPropertyAccessExpression(node.expression)) return undefined;
    const receiver = node.expression.expression;
    const method = node.expression.name.text;
    if (!ts.isIdentifier(receiver)) return undefined;
    const math = receiver.text === "Math" &&
      (method === "floor" || method === "round" || method === "min" ||
        method === "max");
    const test = receiver.text === "Number" &&
      (method === "isFinite" || method === "isNaN" ||
        method === "isSafeInteger");
    if (
      (!math && !test) || !this.#libraryMethod(node, method) ||
      !this.#symbol(receiver).declarations?.some((declaration) =>
        this.#program.isSourceFileDefaultLibrary(declaration.getSourceFile())
      )
    ) return undefined;
    if (method === "isNaN" && node.arguments.length === 1) {
      const candidate = stripParens(node.arguments[0]);
      if (
        ts.isCallExpression(candidate) &&
        this.#libraryMethod(candidate, "charCodeAt")
      ) {
        return undefined;
      }
    }
    const variadic = method === "min" || method === "max";
    if (
      node.questionDotToken || node.expression.questionDotToken ||
      (variadic ? node.arguments.length > 32 : node.arguments.length !== 1)
    ) {
      return refuse(
        node,
        "Use the standard numeric arity with at most 32 operands",
      );
    }
    this.#capturesNumericLocals = true;
    return numericOperation(
      method,
      node.arguments.map((arg) => this.#numericOperand(arg, bindings, event)),
    );
  }

  #numericOperand(
    node: ts.Expression,
    bindings: Bindings,
    event?: ts.Symbol,
  ): Expr {
    node = stripParens(node);
    if (
      !this.#checker.isTypeAssignableTo(
        this.#checker.getTypeAtLocation(node),
        this.#checker.getNumberType(),
      )
    ) {
      return refuse(node, "Use a checked number operand");
    }
    if (
      ts.isPrefixUnaryExpression(node) &&
      node.operator === ts.SyntaxKind.MinusToken
    ) {
      return numericOperation("negate", [
        this.#numericOperand(node.operand, bindings, event),
      ]);
    }
    if (ts.isBinaryExpression(node)) {
      const method = node.operatorToken.kind === ts.SyntaxKind.SlashToken
        ? "div"
        : integerOperators.get(node.operatorToken.kind);
      if (method) {
        return numericOperation(method, [
          this.#numericOperand(node.left, bindings, event),
          this.#numericOperand(node.right, bindings, event),
        ]);
      }
    }
    return this.#expr(node, bindings, event);
  }

  #usesBinary64(node: ts.Expression, value: Expr, bindings: Bindings): boolean {
    node = stripParens(node);
    const binding = ts.isIdentifier(node) && this.#binding(node, bindings);
    if (binding && binding.kind === "lowered" && binding.number) return true;
    if (!value || typeof value !== "object" || Array.isArray(value)) {
      return false;
    }
    if (value.$ === "if" && ts.isConditionalExpression(node)) {
      return this.#usesBinary64(node.whenTrue, value.then, bindings) ||
        this.#usesBinary64(node.whenFalse, value.else, bindings);
    }
    return value.$ === "numberBits" || value.$ === "numberMath" &&
        !numericPredicates.has(String(value.method));
  }

  #stringAccess(
    call: ts.CallExpression,
    bindings: Bindings,
    event: ts.Symbol | undefined,
    fallback?: ts.Expression,
    testUnit = false,
  ): Expr | undefined {
    if (!ts.isPropertyAccessExpression(call.expression)) return undefined;
    const method = call.expression.name.text;
    if (
      (method !== "charAt" && method !== "charCodeAt" &&
        method !== "codePointAt") ||
      !this.#libraryMethod(call, method)
    ) return undefined;
    const [position] = call.arguments;
    if (
      call.questionDotToken || call.expression.questionDotToken ||
      call.arguments.length !== 1 ||
      !this.#checker.isTypeAssignableTo(
        this.#checker.getTypeAtLocation(position),
        this.#checker.getNumberType(),
      )
    ) {
      return refuse(call, "Use a numeric UTF-16 position");
    }
    if (method === "codePointAt" && !fallback) {
      return refuse(call, "Use ?? to handle a missing code point explicitly");
    }
    return {
      $: "stringAccess",
      method: testUnit ? "isNaNCharCodeAt" : method,
      value: this.#expr(call.expression.expression, bindings, event),
      position: this.#expr(position, bindings, event),
      ...(fallback ? { fallback: this.#expr(fallback, bindings, event) } : {}),
    };
  }

  #localArray(node: ts.Expression, bindings: Bindings) {
    node = stripParens(node);
    const binding = ts.isIdentifier(node) && this.#binding(node, bindings);
    if (binding && binding.kind === "localArray") {
      return { $: "local", slot: binding.slot };
    }
  }

  #arraySource(
    node: ts.Expression,
    bindings: Bindings,
    event?: ts.Symbol,
  ): Expr | undefined {
    node = stripParens(node);
    return this.#localArray(node, bindings) ??
      this.#inputPath(node, bindings, event) ??
      (event && ts.isCallExpression(node)
        ? this.#arrayTransform(node, bindings, event)
        : undefined);
  }

  #arrayTransform(
    node: ts.CallExpression,
    bindings: Bindings,
    event: ts.Symbol,
  ): Expr | undefined {
    if (
      this.#libraryMethod(node, "map") || this.#libraryMethod(node, "filter")
    ) {
      return this.#arrayCallback(node, bindings, event);
    }
    if (
      !this.#libraryMethod(node, "split") ||
      !ts.isPropertyAccessExpression(node.expression)
    ) {
      return undefined;
    }
    const receiver = node.expression.expression;
    const [separator, limit] = this.#delimitedArguments(node);
    if (
      node.questionDotToken || node.expression.questionDotToken ||
      !this.#checker.isTypeAssignableTo(
        this.#checker.getTypeAtLocation(receiver),
        this.#checker.getStringType(),
      ) ||
      node.arguments.length > 2 ||
      (separator &&
        !this.#checker.isTypeAssignableTo(
          this.#checker.getTypeAtLocation(separator),
          this.#checker.getStringType(),
        )) ||
      (limit &&
        !this.#checker.isTypeAssignableTo(
          this.#checker.getTypeAtLocation(limit),
          this.#checker.getNumberType(),
        ))
    ) {
      return refuse(
        node,
        "Split a string with a string separator and optional numeric limit",
      );
    }
    return {
      $: "stringSplit",
      value: this.#expr(receiver, bindings, event),
      ...(separator
        ? { separator: this.#expr(separator, bindings, event) }
        : {}),
      ...(limit ? { limit: this.#expr(limit, bindings, event) } : {}),
    };
  }

  #delimitedArguments(node: ts.CallExpression) {
    return node.arguments.map((argument) =>
      ts.isIdentifier(argument) && argument.text === "undefined" &&
        !this.#symbol(argument).declarations?.length
        ? undefined
        : argument
    );
  }

  #arrayJoin(
    node: ts.CallExpression,
    bindings: Bindings,
    event: ts.Symbol,
  ): Expr | undefined {
    if (
      !this.#libraryMethod(node, "join") ||
      !ts.isPropertyAccessExpression(node.expression)
    ) {
      return undefined;
    }
    const receiver = node.expression.expression;
    const source = this.#arraySource(receiver, bindings, event);
    if (!source) return undefined;
    const type = this.#checker.getTypeAtLocation(receiver);
    const item = this.#checker.getIndexTypeOfType(type, ts.IndexKind.Number);
    const [separator] = this.#delimitedArguments(node);
    if (
      node.questionDotToken || node.expression.questionDotToken ||
      (!this.#checker.isArrayType(type) && !this.#checker.isTupleType(type)) ||
      !item ||
      !this.#checker.isTypeAssignableTo(item, this.#checker.getStringType()) ||
      node.arguments.length > 1 ||
      (separator &&
        !this.#checker.isTypeAssignableTo(
          this.#checker.getTypeAtLocation(separator),
          this.#checker.getStringType(),
        ))
    ) {
      return refuse(
        node,
        "Join a checked string array with an optional string separator",
      );
    }
    return {
      $: "arrayJoin",
      source,
      ...(separator
        ? { separator: this.#expr(separator, bindings, event) }
        : {}),
    };
  }

  #arrayCallback(
    node: ts.CallExpression,
    bindings: Bindings,
    event: ts.Symbol | undefined,
  ): Expr | undefined {
    if (!ts.isPropertyAccessExpression(node.expression)) return undefined;
    const method = node.expression.name.text;
    const maps = method === "map";
    const filters = method === "filter";
    if ((maps || filters) && !event) return undefined;
    if (
      (!maps && !filters && method !== "every" && method !== "some") ||
      !this.#libraryMethod(node, method)
    ) return undefined;
    const receiver = node.expression.expression;
    const type = this.#checker.getTypeAtLocation(receiver);
    if (!this.#checker.isArrayType(type) && !this.#checker.isTupleType(type)) {
      return undefined;
    }
    const source = this.#arraySource(receiver, bindings, event);
    if (!source && (maps || filters)) return undefined;
    if (
      !source || node.questionDotToken || node.expression.questionDotToken ||
      node.arguments.length !== 1
    ) {
      return refuse(node, "Use one callback on a checked local or event array");
    }
    if (filters) {
      const element = this.#checker.getIndexTypeOfType(
        type,
        ts.IndexKind.Number,
      );
      if (!element || !isHandlerScalar(element)) {
        return refuse(receiver, "Filter an array of scalar values");
      }
    }
    const predicate = callback(node.arguments[0]);
    const [parameter] = predicate.parameters;
    const result = this.#checker.getTypeAtLocation(predicate.body);
    if (
      predicate.parameters.length > 1 || ts.isBlock(predicate.body) ||
      !(maps ? isHandlerScalar(result) : this.#checker.isTypeAssignableTo(
        result,
        this.#checker.getBooleanType(),
      ))
    ) {
      return refuse(
        predicate,
        maps
          ? "Return a scalar expression using at most the element parameter"
          : "Return a Boolean expression using at most the element parameter",
      );
    }
    if (this.#arrayCallbackDepth >= 4) {
      return refuse(predicate, "Nest at most four event array predicates");
    }
    const scope = new Map(bindings);
    const item: InputPath = {
      $: "input",
      callback: this.#arrayCallbackDepth,
      path: [],
    };
    if (parameter) {
      if (ts.isObjectBindingPattern(parameter.name)) {
        this.#bindEventFields(parameter.name, scope, item);
      } else if (ts.isIdentifier(parameter.name)) {
        scope.set(this.#symbol(parameter.name), {
          kind: "inputPath",
          value: item,
        });
      } else {
        return refuse(parameter, "Bind the element or its named record fields");
      }
    }
    this.#capturesArrayCallbacks = true;
    this.#arrayCallbackDepth++;
    try {
      return {
        $: maps
          ? "arrayMap"
          : filters
          ? "arrayFilter"
          : method === "every"
          ? "arrayEvery"
          : "arraySome",
        source,
        predicate: this.#expr(predicate.body, scope, event),
      };
    } finally {
      this.#arrayCallbackDepth--;
    }
  }

  #numberFold(node: ts.CallExpression, bindings: Bindings): Expr | undefined {
    if (
      !this.#libraryMethod(node, "reduce") || node.arguments.length !== 2 ||
      !ts.isPropertyAccessExpression(node.expression)
    ) return undefined;
    const map = node.expression.expression;
    if (
      !ts.isCallExpression(map) || !this.#libraryMethod(map, "map") ||
      map.arguments.length !== 1 ||
      !ts.isPropertyAccessExpression(map.expression)
    ) return undefined;
    const sorted = map.expression.expression;
    if (
      !ts.isCallExpression(sorted) ||
      !this.#libraryMethod(sorted, "toSorted") ||
      sorted.arguments.length !== 1 ||
      !ts.isPropertyAccessExpression(sorted.expression)
    ) return undefined;
    const rows = this.#rows(sorted.expression.expression, bindings);
    if (!rows) return undefined;
    const order = sorted.arguments[0];
    if (
      !ts.isIdentifier(order) ||
      !this.#intrinsic(order, "compareRowKeys", prototype)
    ) return refuse(order, "Order numeric fold rows with compareRowKeys");
    const project = callback(map.arguments[0]);
    const [row] = project.parameters;
    if (
      project.parameters.length !== 1 || !ts.isIdentifier(row.name) ||
      !ts.isPropertyAccessExpression(project.body) ||
      !ts.isIdentifier(project.body.expression) ||
      this.#symbol(project.body.expression) !== this.#symbol(row.name) ||
      this.#tables[rows.table].fields[project.body.name.text] !== "integer"
    ) return refuse(project, "Project one declared Integer field");
    const field = project.body.name.text;
    const fold = callback(node.arguments[0]);
    const [total, value] = fold.parameters;
    const zero = node.arguments[1];
    if (
      fold.parameters.length !== 2 || !ts.isIdentifier(total.name) ||
      !ts.isIdentifier(value.name) || !ts.isBinaryExpression(fold.body) ||
      fold.body.operatorToken.kind !== ts.SyntaxKind.PlusToken ||
      !ts.isIdentifier(fold.body.left) || !ts.isIdentifier(fold.body.right) ||
      this.#symbol(fold.body.left) !== this.#symbol(total.name) ||
      this.#symbol(fold.body.right) !== this.#symbol(value.name) ||
      !ts.isNumericLiteral(zero) || Number(zero.text) !== 0
    ) {
      return refuse(
        fold,
        "Reduce numeric rows with (total, value) => total + value and zero",
      );
    }
    return {
      $: "numberSum",
      rows: this.#readAt(
        { ...rows, sort: [{ field: "$key" }], project: [field] },
        sorted,
      ),
      field,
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
      rows: this.#readAt(
        { $: "rows", table: table.name },
        node.expression.expression,
      ),
      field: right.name.text,
    };
  }

  #flatMapProjection(
    node: ts.CallExpression,
    bindings: Bindings,
  ): Expr | undefined {
    if (
      !this.#libraryMethod(node, "slice") ||
      !ts.isPropertyAccessExpression(node.expression)
    ) {
      return undefined;
    }
    const flat = node.expression.expression;
    if (
      !ts.isCallExpression(flat) || !this.#libraryMethod(flat, "flatMap") ||
      !ts.isPropertyAccessExpression(flat.expression)
    ) return undefined;
    const [start, end] = node.arguments;
    if (
      node.arguments.length !== 2 || !ts.isNumericLiteral(start) ||
      Number(start.text) !== 0 ||
      !ts.isNumericLiteral(end) || !Number.isInteger(Number(end.text)) ||
      Number(end.text) < 1 || Number(end.text) > 256
    ) {
      return refuse(
        node,
        "Bound the flatMap output with .slice(0, count) between 1 and 256",
      );
    }
    const sorted = flat.expression.expression;
    if (
      !ts.isCallExpression(sorted) ||
      !this.#libraryMethod(sorted, "toSorted") ||
      !ts.isPropertyAccessExpression(sorted.expression) ||
      !ts.isIdentifier(sorted.expression.expression) ||
      sorted.arguments.length !== 1 || !ts.isIdentifier(sorted.arguments[0]) ||
      !this.#intrinsic(sorted.arguments[0], "compareRowKeys", prototype)
    ) {
      return refuse(
        flat,
        "Order a source relation with toSorted(compareRowKeys) before flatMap",
      );
    }
    const relation = this.#binding(sorted.expression.expression, bindings);
    if (
      relation?.kind !== "table" || this.#tables[relation.name].read === "self"
    ) {
      return refuse(
        sorted,
        "Expand one public or issuer-scoped source relation",
      );
    }
    if (flat.arguments.length !== 1) {
      return refuse(flat, "Supply one inline flatMap callback");
    }
    const mapper = callback(flat.arguments[0]);
    const parameter = mapper.parameters[0]?.name;
    if (
      !parameter || !ts.isIdentifier(parameter) ||
      mapper.parameters.length !== 1
    ) {
      return refuse(mapper, "Name only the current source row in the callback");
    }
    const row = this.#symbol(parameter);
    const rowScope: Bindings = new Map([[row, {
      kind: "item",
      table: relation.name,
    }]]);
    const scalarType = (value: Expr | undefined): string | undefined => {
      if (typeof value === "string") {
        return new TextEncoder().encode(value).length <= 4096
          ? "string"
          : undefined;
      }
      if (typeof value === "boolean") return "boolean";
      if (typeof value === "number" && Number.isSafeInteger(value)) {
        return "integer";
      }
      if (!value || typeof value !== "object" || Array.isArray(value)) {
        return undefined;
      }
      switch (value.$) {
        case "item": {
          const name = value.field;
          if (name === "$key") return "string";
          if (typeof name !== "string") return undefined;
          const kind = this.#tables[relation.name].fields[name];
          return kind;
        }
        case "trim":
          return scalarType(value.value) === "string" ? "string" : undefined;
        case "not":
          return scalarType(value.value) === "boolean" ? "boolean" : undefined;
        case "eq": {
          const left = scalarType(value.left);
          return left && left === scalarType(value.right)
            ? "boolean"
            : undefined;
        }
        case "if": {
          const kind = scalarType(value.then);
          return kind && kind === scalarType(value.else) &&
              scalarType(value.test) === "boolean"
            ? kind
            : undefined;
        }
      }
      return undefined;
    };
    const scalar = (node: ts.Expression, scope: Bindings, boolean = false) => {
      const value = this.#expr(node, scope);
      const kind = scalarType(value);
      if (!kind || boolean && kind !== "boolean") {
        return refuse(
          node,
          "FlatMap callbacks use only checked row-local scalar expressions",
        );
      }
      return value;
    };
    const branch = (node: ts.Expression, scope: Bindings): Expr => {
      if (ts.isParenthesizedExpression(node)) {
        return branch(node.expression, scope);
      }
      if (ts.isConditionalExpression(node)) {
        return {
          $: "if",
          test: scalar(node.condition, scope, true),
          then: branch(node.whenTrue, scope),
          else: branch(node.whenFalse, scope),
        };
      }
      if (!ts.isArrayLiteralExpression(node) || node.elements.length > 8) {
        return refuse(
          node,
          "Return up to eight row literals from each flatMap branch",
        );
      }
      const subkeys = new Set<string>();
      return node.elements.map((element) => {
        const record = object(element);
        if (record.properties.length > 16) {
          return refuse(record, "Project up to sixteen fields");
        }
        const output = Object.create(null) as Record<string, Expr>;
        for (const property of record.properties) {
          if (!ts.isPropertyAssignment(property)) {
            return refuse(property, "Name each flatMap field");
          }
          const name = propertyName(property.name);
          if (
            Object.hasOwn(output, name) ||
            name !== "$key" && name.startsWith("$")
          ) {
            return refuse(property, "Use unique, nonreserved flatMap fields");
          }
          if (name !== "$key") {
            output[name] = scalar(property.initializer, scope);
            continue;
          }
          const key = property.initializer;
          if (
            !this.#isCall(key, "subRowKey", prototype, 2) ||
            !ts.isIdentifier(key.arguments[0]) ||
            this.#symbol(key.arguments[0]) !== row ||
            !ts.isStringLiteral(key.arguments[1])
          ) {
            return refuse(
              key,
              "Use subRowKey(row, literal) for the emitted key",
            );
          }
          const suffix = key.arguments[1].text;
          if (
            !suffix || new TextEncoder().encode(suffix).length > 128 ||
            subkeys.has(suffix)
          ) {
            return refuse(
              key,
              "Use distinct nonempty emitted subkeys of at most 128 bytes",
            );
          }
          subkeys.add(suffix);
          output.$key = {
            $: "key",
            parts: [{ $: "item", field: "$key" }, suffix],
          };
        }
        if (!Object.hasOwn(output, "$key")) {
          return refuse(record, "Name the emitted row with $key");
        }
        return output;
      });
    };
    const block = (steps: readonly ts.Statement[], scope: Bindings): Expr => {
      const [head, ...tail] = steps;
      if (!head) {
        return refuse(mapper, "Return emitted rows on every callback path");
      }
      if (ts.isReturnStatement(head) && head.expression && !tail.length) {
        return branch(head.expression, scope);
      }
      if (
        ts.isIfStatement(head) &&
        Boolean(head.elseStatement) !== Boolean(tail.length)
      ) {
        const body = (step: ts.Statement) =>
          ts.isBlock(step) ? step.statements : [step];
        return {
          $: "if",
          test: scalar(head.expression, scope, true),
          then: block(body(head.thenStatement), new Map(scope)),
          else: block(
            head.elseStatement ? body(head.elseStatement) : tail,
            new Map(scope),
          ),
        };
      }
      if (
        ts.isVariableStatement(head) &&
        head.declarationList.flags & ts.NodeFlags.Const
      ) {
        const next = new Map(scope);
        for (const decl of head.declarationList.declarations) {
          if (!decl.initializer || !ts.isIdentifier(decl.name)) {
            return refuse(decl, "Initialize an immutable callback local");
          }
          next.set(this.#symbol(decl.name), {
            kind: "lowered",
            value: scalar(decl.initializer, next),
          });
        }
        return block(tail, next);
      }
      return refuse(head, "Use const, if and return in a flatMap callback");
    };
    return {
      $: "flatMapRows",
      table: relation.name,
      limit: Number(end.text),
      callback: ts.isBlock(mapper.body)
        ? block(mapper.body.statements, rowScope)
        : branch(mapper.body, rowScope),
    };
  }

  #join(
    node: ts.CallExpression,
    bindings: Bindings,
    grouped: boolean,
  ): Expr {
    const [left, leftKey, right, rightKey, limit, body] = node.arguments;
    const source = (rows: ts.Expression, key: ts.Expression) => {
      const query = this.#rows(rows, bindings);
      if (!query || query.where || !ts.isStringLiteral(key)) {
        return refuse(rows, "Join two stored relations by named scalar fields");
      }
      const table = this.#tables[query.table];
      const type = key.text === "$key" ? "string" : table.fields[key.text];
      if (
        table.read !== "all" || this.fieldPolicies.has(query.table) ||
        (type !== "string" && type !== "integer")
      ) {
        return refuse(key, "Join by a public string or Integer field");
      }
      return { table: query.table, key: key.text, type };
    };
    const { type: leftType, ...leftInput } = source(left, leftKey);
    const { type: rightType, ...rightInput } = source(right, rightKey);
    if (leftType !== rightType) {
      return refuse(rightKey, "Join keys must have the same scalar type");
    }
    if (
      !ts.isNumericLiteral(limit) || !Number.isInteger(Number(limit.text)) ||
      Number(limit.text) < 1 || Number(limit.text) > 4096
    ) {
      return refuse(limit, "Set a literal join limit from 1 to 4096");
    }
    const project = callback(body);
    const [l, r] = project.parameters;
    if (
      project.parameters.length !== 2 || !ts.isIdentifier(l.name) ||
      !ts.isIdentifier(r.name) || ts.isBlock(project.body)
    ) {
      return refuse(project, "Project two joined rows as a scalar record");
    }
    const fields = object(project.body).properties;
    if (fields.length < 1 || fields.length > 32) {
      return refuse(project.body, "Project 1 to 32 join fields");
    }
    if (grouped) {
      const groupSymbol = this.#symbol(r.name);
      const rowSymbol = this.#symbol(l.name);
      const columns = new Map<string, Expr>();
      const aggregates = new Map<string, Expr>();
      const isFrom = (value: ts.Expression, from: ts.Symbol) =>
        ts.isPropertyAccessExpression(value) &&
        ts.isIdentifier(value.expression) &&
        this.#symbol(value.expression) === from;
      for (const property of fields) {
        if (!ts.isPropertyAssignment(property)) {
          return refuse(property, "Name each grouped summary column");
        }
        const output = propertyName(property.name);
        if (
          output.startsWith("$") || columns.has(output) ||
          aggregates.has(output)
        ) {
          return refuse(property, "Choose a distinct summary column");
        }
        const value = property.initializer;
        if (ts.isPropertyAccessExpression(value) && isFrom(value, rowSymbol)) {
          const field = value.name.text;
          const kind = this.#tables[leftInput.table].fields[field];
          if (["string", "integer", "boolean"].includes(kind)) {
            columns.set(output, field);
            continue;
          }
        }
        if (
          ts.isPropertyAccessExpression(value) && isFrom(value, groupSymbol) &&
          value.name.text === "count"
        ) {
          aggregates.set(output, { op: "count" });
          continue;
        }
        if (
          ts.isCallExpression(value) &&
          ts.isPropertyAccessExpression(value.expression) &&
          isFrom(value.expression, groupSymbol) &&
          value.arguments.length === 1 &&
          ts.isStringLiteral(value.arguments[0])
        ) {
          const op = value.expression.name.text;
          const field = value.arguments[0].text;
          if (
            ["sum", "min", "max"].includes(op) &&
            this.#tables[rightInput.table].fields[field] === "integer"
          ) {
            aggregates.set(output, { op, field });
            continue;
          }
        }
        return refuse(
          value,
          "Project a left scalar or a count, sum, min or max of this group",
        );
      }
      if (columns.size > 16 || aggregates.size < 1 || aggregates.size > 16) {
        return refuse(
          project,
          "Declare 1 to 16 aggregates and at most 16 left columns",
        );
      }
      return {
        $: "summarizeRows",
        left: leftInput,
        right: rightInput,
        columns: Object.fromEntries(columns),
        aggregates: Object.fromEntries(aggregates),
        limit: Number(limit.text),
      };
    }
    const columns = Object.fromEntries(fields.map((property) => {
      if (!ts.isPropertyAssignment(property)) {
        return refuse(property, "Name each projected join field");
      }
      const { initializer: value } = property;
      const output = propertyName(property.name);
      if (
        output.startsWith("$") || !ts.isPropertyAccessExpression(value) ||
        !ts.isIdentifier(value.expression)
      ) {
        return refuse(
          property,
          "Project a scalar field from either joined row",
        );
      }
      const receiver = this.#symbol(value.expression);
      const side = receiver === this.#symbol(l.name)
        ? "left"
        : receiver === this.#symbol(r.name)
        ? "right"
        : undefined;
      const input = side === "left" ? leftInput : rightInput;
      const field = value.name.text;
      const type = this.#tables[input.table].fields[field];
      if (!side || !["string", "integer", "boolean"].includes(type)) {
        return refuse(
          value,
          "Project a declared scalar field from either joined row",
        );
      }
      return [output, { side, field }];
    }));
    return {
      $: "joinRows",
      left: leftInput,
      right: rightInput,
      columns,
      limit: Number(limit.text),
    };
  }

  #groupedReduction(call: ts.CallExpression, table: string): Expr {
    const fold = callback(call.arguments[0]);
    const seed = call.arguments[1];
    const [accumulator, member] = fold.parameters;
    if (
      fold.parameters.length !== 2 || !ts.isIdentifier(accumulator.name) ||
      !ts.isIdentifier(member.name)
    ) {
      return refuse(
        fold,
        "Reduce two arguments: the accumulator and the matching row",
      );
    }
    const acc = this.#symbol(accumulator.name);
    const row = this.#symbol(member.name);
    const isAccumulator = (value: ts.Expression) =>
      ts.isIdentifier(value) && this.#symbol(value) === acc;
    const integerField = (value: ts.Expression) => {
      if (
        ts.isPropertyAccessExpression(value) && !value.questionDotToken &&
        ts.isIdentifier(value.expression) &&
        this.#symbol(value.expression) === row &&
        this.#tables[table].fields[value.name.text] === "integer"
      ) return value.name.text;
    };
    const body = fold.body;
    if (
      ts.isNumericLiteral(seed) && Number(seed.text) === 0 &&
      ts.isBinaryExpression(body) &&
      body.operatorToken.kind === ts.SyntaxKind.PlusToken &&
      isAccumulator(body.left)
    ) {
      const field = integerField(body.right);
      if (field) return { op: "sum", field };
    }
    if (
      seed.kind === ts.SyntaxKind.NullKeyword &&
      ts.isConditionalExpression(body) &&
      ts.isBinaryExpression(body.condition) &&
      body.condition.operatorToken.kind ===
        ts.SyntaxKind.EqualsEqualsEqualsToken &&
      isAccumulator(body.condition.left) &&
      body.condition.right.kind === ts.SyntaxKind.NullKeyword &&
      ts.isCallExpression(body.whenFalse) &&
      body.whenFalse.arguments.length === 2 &&
      ts.isPropertyAccessExpression(body.whenFalse.expression)
    ) {
      const extremum = body.whenFalse;
      const method = body.whenFalse.expression;
      const op = method.name.text;
      const math = method.expression;
      const field = integerField(body.whenTrue);
      if (
        (op === "min" || op === "max") && this.#libraryMethod(extremum, op) &&
        ts.isIdentifier(math) && math.text === "Math" &&
        this.#symbol(math).declarations?.some((declaration) =>
          this.#program.isSourceFileDefaultLibrary(declaration.getSourceFile())
        ) &&
        field && isAccumulator(extremum.arguments[0]) &&
        integerField(extremum.arguments[1]) === field
      ) return { op, field };
    }
    return refuse(
      fold,
      "Sum one Integer field from zero, or fold Math.min or Math.max with a null seed and a matching null guard",
    );
  }

  #correlatedAggregate(
    query: RowQuery,
    map: ts.ArrowFunction,
    parent: ts.Identifier,
    sort: { field: string; desc?: true }[],
    limit: number | undefined,
    bindings: Bindings,
    event: ts.Symbol | undefined,
  ): Expr | undefined {
    let result: ts.Expression;
    let matchName: ts.Symbol | undefined;
    let matchValue: ts.Expression | undefined;
    if (ts.isBlock(map.body)) {
      const [local, returned] = map.body.statements;
      if (
        map.body.statements.length !== 2 || !ts.isVariableStatement(local) ||
        !(local.declarationList.flags & ts.NodeFlags.Const) ||
        local.declarationList.declarations.length !== 1 ||
        !ts.isReturnStatement(returned) || !returned.expression
      ) return undefined;
      const declaration = local.declarationList.declarations[0];
      if (!ts.isIdentifier(declaration.name) || !declaration.initializer) {
        return undefined;
      }
      matchName = this.#symbol(declaration.name);
      matchValue = declaration.initializer;
      result = returned.expression;
    } else {
      result = map.body;
    }
    const parentSymbol = this.#symbol(parent);
    const projects = object(result).properties;
    const fields = new Map<string, Expr>();
    const aggregates = new Map<string, Expr>();
    let correlation:
      | { table: string; childKey: string; parentKey: string }
      | undefined;
    let sawRowKey = false;
    let usedLocal = false;
    const rowField = (expression: ts.Expression, symbol: ts.Symbol) => {
      if (
        this.#isCall(expression, "rowKey", prototype) &&
        ts.isIdentifier(expression.arguments[0]) &&
        this.#symbol(expression.arguments[0]) === symbol
      ) {
        return "$key";
      }
      if (
        ts.isPropertyAccessExpression(expression) &&
        !expression.questionDotToken &&
        ts.isIdentifier(expression.expression) &&
        this.#symbol(expression.expression) === symbol
      ) {
        return expression.name.text;
      }
    };
    const mentionsParent = (node: ts.Node): boolean =>
      ts.isIdentifier(node) &&
        this.#checker.getSymbolAtLocation(node) === parentSymbol ||
      ts.forEachChild(node, mentionsParent) === true;
    for (const property of projects) {
      if (!ts.isPropertyAssignment(property)) continue;
      const output = propertyName(property.name);
      const value = property.initializer;
      const field = rowField(value, parentSymbol);
      if (output === "$key" && field === "$key") {
        sawRowKey = true;
        continue;
      }
      if (
        field !== undefined && !output.startsWith("$") &&
        ["string", "integer", "boolean"].includes(
          this.#tables[query.table].fields[field],
        )
      ) {
        fields.set(output, field);
        continue;
      }
      const reduction =
        ts.isCallExpression(value) && this.#libraryMethod(value, "reduce") &&
          value.arguments.length === 2
          ? value
          : undefined;
      const access = reduction?.expression ?? value;
      if (
        !ts.isPropertyAccessExpression(access) || access.questionDotToken ||
        !reduction && access.name.text !== "length"
      ) continue;
      const receiver = access.expression;
      const filter = matchName && ts.isIdentifier(receiver) &&
          this.#symbol(receiver) === matchName
        ? matchValue
        : receiver;
      if (
        !filter || !ts.isCallExpression(filter) ||
        !this.#libraryMethod(filter, "filter") ||
        filter.arguments.length !== 1 ||
        !ts.isPropertyAccessExpression(filter.expression) ||
        !mentionsParent(filter.arguments[0])
      ) continue;
      const source = this.#rows(filter.expression.expression, bindings);
      const predicate = callback(filter.arguments[0]);
      const row = predicate.parameters[0]?.name;
      const condition = ts.isParenthesizedExpression(predicate.body)
        ? predicate.body.expression
        : predicate.body;
      if (
        !source || source.where || source.requireKey ||
        !row || !ts.isIdentifier(row) || predicate.parameters.length !== 1 ||
        !ts.isBinaryExpression(condition) ||
        condition.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken
      ) {
        return refuse(
          filter,
          "Match rows with one strict comparison to the parent row",
        );
      }
      const rowSymbol = this.#symbol(row);
      const swap = rowField(condition.left, parentSymbol) !== undefined;
      const parentKey = rowField(
        swap ? condition.left : condition.right,
        parentSymbol,
      );
      const childKey = rowField(
        swap ? condition.right : condition.left,
        rowSymbol,
      );
      if (
        parentKey === undefined || childKey === undefined ||
        output.startsWith("$")
      ) {
        return refuse(
          filter,
          "Compare a stored parent field or rowKey with a stored child field or rowKey",
        );
      }
      const joinKeyType = (table: string, field: string) => {
        if (
          this.#tables[table].read !== "all" || this.fieldPolicies.has(table)
        ) {
          return undefined;
        }
        return field === "$key" ? "string" : this.#tables[table].fields[field];
      };
      const parentType = joinKeyType(query.table, parentKey);
      if (
        (parentType !== "string" && parentType !== "integer") ||
        joinKeyType(source.table, childKey) !== parentType
      ) {
        return refuse(
          filter,
          "Correlate public stored rows with matching string or Integer keys",
        );
      }
      if (
        correlation && (correlation.table !== source.table ||
          correlation.childKey !== childKey ||
          correlation.parentKey !== parentKey)
      ) {
        return refuse(
          filter,
          "Use one child relation and key comparison per grouped projection",
        );
      }
      correlation = { table: source.table, childKey, parentKey };
      aggregates.set(
        output,
        reduction
          ? this.#groupedReduction(reduction, source.table)
          : { op: "count" },
      );
      usedLocal ||= filter === matchValue;
    }
    if (!correlation) return undefined;
    if (
      event || query.where || query.requireKey ||
      sort.length !== 1 || sort[0].field !== "$key" || sort[0].desc ||
      limit === undefined || limit < 1 || limit > 4096
    ) {
      return refuse(
        map,
        "Use a public view ordered by compareRowKeys with a literal slice limit from 1 to 4096",
      );
    }
    if (
      !sawRowKey || (matchName !== undefined && !usedLocal) ||
      projects.length !== fields.size + aggregates.size + 1 ||
      fields.size > 16 || aggregates.size > 16 ||
      [...fields.keys()].some((key) => aggregates.has(key))
    ) {
      return refuse(
        map,
        "Project rowKey, distinct parent scalar fields and correlated aggregates",
      );
    }
    return {
      $: "summarizeRows",
      left: { table: query.table, key: correlation.parentKey },
      right: { table: correlation.table, key: correlation.childKey },
      columns: Object.fromEntries(fields),
      aggregates: Object.fromEntries(aggregates),
      limit,
    };
  }

  #prefixLimit(slice: ts.CallExpression): number {
    const [start, end] = slice.arguments;
    if (
      !start || !end || !ts.isNumericLiteral(start) ||
      Number(start.text) !== 0 ||
      !ts.isNumericLiteral(end) || !Number.isSafeInteger(Number(end.text)) ||
      Number(end.text) > 0xffff_ffff
    ) {
      return refuse(slice, "Limit sorted rows with .slice(0, integer)");
    }
    return Number(end.text);
  }

  #sortedRows(
    expression: ts.Expression,
    bindings: Bindings,
    event: ts.Symbol | undefined,
    outputWindow?: ts.CallExpression,
  ) {
    let sorted = expression;
    let limit: number | undefined;
    if (
      ts.isCallExpression(sorted) && this.#libraryMethod(sorted, "slice") &&
      ts.isPropertyAccessExpression(sorted.expression) &&
      sorted.arguments.length === 2 &&
      ts.isCallExpression(sorted.expression.expression) &&
      this.#libraryMethod(sorted.expression.expression, "toSorted")
    ) {
      limit = this.#prefixLimit(sorted);
      sorted = sorted.expression.expression;
    }
    if (
      !ts.isCallExpression(sorted) ||
      !this.#libraryMethod(sorted, "toSorted") ||
      sorted.arguments.length !== 1 ||
      !ts.isPropertyAccessExpression(sorted.expression)
    ) return undefined;
    if (outputWindow) {
      const prefix = this.#prefixLimit(outputWindow);
      limit = limit === undefined ? prefix : Math.min(limit, prefix);
    }
    const query = this.#rows(
      sorted.expression.expression,
      bindings,
      event,
      limit,
    );
    if (!query) return undefined;
    const sorter = sorted.arguments[0];
    let sort: { field: string; desc?: true }[];
    if (
      ts.isIdentifier(sorter) &&
      this.#intrinsic(sorter, "compareRowKeys", prototype)
    ) {
      sort = [{ field: "$key" }];
    } else {
      const compare = callback(sorter);
      const tail = ts.isBlock(compare.body)
        ? undefined
        : splitBinary(compare.body, ts.SyntaxKind.BarBarToken).at(-1);
      const explicitTie = tail !== undefined &&
        this.#isCall(tail, "compareRowKeys", prototype, 2);
      const canonical = !event && this.#localRelations.has(query.table);
      if (canonical && !explicitTie) {
        this.#keyOrderedViewSources.set(query.table, sorter);
      }
      sort = this.#columns(
        compare,
        this.#tables[query.table].fields,
        explicitTie || !canonical,
      );
    }
    return { query, receiver: sorted.expression.expression, sort, limit };
  }

  #orderedProjection(
    node: ts.CallExpression,
    bindings: Bindings,
    event: ts.Symbol | undefined,
  ): Expr | undefined {
    let projection = node;
    let outputWindow: ts.CallExpression | undefined;
    if (
      !event && this.#libraryMethod(node, "slice") &&
      node.arguments.length === 2 &&
      ts.isPropertyAccessExpression(node.expression) &&
      ts.isCallExpression(node.expression.expression) &&
      this.#libraryMethod(node.expression.expression, "map")
    ) {
      projection = node.expression.expression;
      outputWindow = node;
    }
    if (
      !this.#libraryMethod(projection, "map") ||
      projection.arguments.length !== 1 ||
      !ts.isPropertyAccessExpression(projection.expression)
    ) return undefined;
    const window = this.#sortedRows(
      projection.expression.expression,
      bindings,
      event,
      outputWindow,
    );
    if (!window) return undefined;
    const { query, receiver, sort, limit } = window;
    const map = callback(projection.arguments[0]);
    const parameter = map.parameters[0]?.name;
    if (!parameter || !ts.isIdentifier(parameter)) {
      return refuse(map, "Project named fields of the sorted row");
    }
    if (!outputWindow) {
      const grouped = this.#correlatedAggregate(
        query,
        map,
        parameter,
        sort,
        limit,
        bindings,
        event,
      );
      if (grouped) return grouped;
    }
    if (ts.isBlock(map.body)) {
      return refuse(map, "Project named fields of the sorted row");
    }
    const scope = new Map(bindings);
    scope.set(this.#symbol(parameter), { kind: "item", table: query.table });
    const projected = new Set<string>();
    // Each cell in this projection depends only on the current row and scalars.
    const collect = (part: Expr, initializer: ts.Expression): void => {
      if (part === null || typeof part !== "object") return;
      if (Array.isArray(part) || !scalarProjectionOps.has(String(part.$))) {
        return refuse(
          initializer,
          "Project a scalar expression over the sorted row",
        );
      }
      if (part.$ === "item" && typeof part.field === "string") {
        projected.add(part.field);
      }
      if (part.$ === "numberMath" && Array.isArray(part.args)) {
        for (const child of part.args) collect(child, initializer);
        return;
      }
      if (
        (part.$ === "textJoin" || part.$ === "key") && Array.isArray(part.parts)
      ) {
        for (const child of part.parts) collect(child, initializer);
        return;
      }
      for (const child of Object.values(part)) collect(child, initializer);
    };
    let direct = true;
    const value = Object.fromEntries(
      object(map.body).properties.map((property) => {
        if (!ts.isPropertyAssignment(property)) {
          return refuse(property, "Name each projected field");
        }
        const name = propertyName(property.name);
        if (name === "$") {
          return refuse(property.name, "Reserve $ for the expression opcode");
        }
        const initializer = property.initializer;
        const expression = this.#expr(initializer, scope);
        // Taking a prefix can skip projections only when each projection is total.
        if (
          outputWindow && expression !== null &&
          typeof expression === "object" &&
          (Array.isArray(expression) || expression.$ !== "item")
        ) {
          return refuse(
            initializer,
            "Select a row field or literal before taking a prefix",
          );
        }
        collect(expression, initializer);
        if (
          !expression || typeof expression !== "object" ||
          Array.isArray(expression) ||
          expression.$ !== "item" || expression.field !== name
        ) direct = false;
        return [name, expression];
      }),
    );
    const source = this.#readAt({
      ...query,
      project: [...projected],
      sort,
      ...(limit !== undefined ? { limit } : {}),
    }, receiver);
    return direct ? source : { $: "map", rows: source, value };
  }

  #columns(
    compare: ts.ArrowFunction,
    fields: Fields,
    keyTie = true,
  ): { field: string; desc?: true }[] {
    const [a, b] = compare.parameters;
    if (
      !a || !b || !ts.isIdentifier(a.name) || !ts.isIdentifier(b.name) ||
      ts.isBlock(compare.body)
    ) {
      return refuse(
        compare,
        "Use a row comparator followed by stable row keys",
      );
    }
    const aSymbol = this.#symbol(a.name);
    const bSymbol = this.#symbol(b.name);
    const columns: { field: string; desc?: true }[] = [];
    const criteria = splitBinary(compare.body, ts.SyntaxKind.BarBarToken);
    if (keyTie) {
      const tail = criteria.pop()!;
      if (
        !this.#isCall(tail, "compareRowKeys", prototype, 2) ||
        this.#symbol(tail.arguments[0]) !== aSymbol ||
        this.#symbol(tail.arguments[1]) !== bSymbol
      ) {
        return refuse(tail, "Use stable row order to break ties");
      }
    }
    for (const part of criteria) {
      let comparisons: readonly ts.Expression[];
      let type: ScalarField;
      if (
        ts.isBinaryExpression(part) &&
        part.operatorToken.kind === ts.SyntaxKind.MinusToken
      ) {
        comparisons = [part.left, part.right];
        type = "integer";
      } else if (this.#isCall(part, "compareText", prototype, 2)) {
        comparisons = part.arguments;
        type = "string";
      } else {
        return refuse(part, "Compare one declared integer or string column");
      }
      const [left, right] = comparisons;
      if (
        !ts.isPropertyAccessExpression(left) ||
        !ts.isPropertyAccessExpression(right) ||
        left.name.text !== right.name.text ||
        fields[left.name.text] !== type
      ) {
        return refuse(part, "Compare the same declared column on both rows");
      }
      const first = this.#symbol(left.expression);
      const last = this.#symbol(right.expression);
      const descending = first === bSymbol && last === aSymbol;
      if (!descending && !(first === aSymbol && last === bSymbol)) {
        return refuse(part, "Compare the two rows supplied to this comparator");
      }
      const column = {
        field: left.name.text,
        ...(descending ? { desc: true as const } : {}),
      };
      if (this.reportFlows) this.flowOrderKeys.set(column, part);
      columns.push(column);
    }
    return columns.length ? columns : [{ field: "$key" }];
  }

  #derivedSort(node: ts.CallExpression, bindings: Bindings): Expr | undefined {
    if (
      !this.#libraryMethod(node, "toSorted") ||
      !ts.isPropertyAccessExpression(node.expression) ||
      node.arguments.length !== 1 ||
      !ts.isCallExpression(node.expression.expression)
    ) return undefined;
    const map = node.expression.expression;
    if (
      !this.#libraryMethod(map, "map") || map.arguments.length !== 1 ||
      !ts.isPropertyAccessExpression(map.expression)
    ) return undefined;
    const source = this.#rows(map.expression.expression, bindings);
    if (!source) return undefined;
    const callbackNode = callback(map.arguments[0]);
    const parameter = callbackNode.parameters[0]?.name;
    if (
      !parameter || !ts.isIdentifier(parameter) || ts.isBlock(callbackNode.body)
    ) {
      return refuse(callbackNode, "Project the source row with an expression");
    }
    const nested = new Map(bindings).set(this.#symbol(parameter), {
      kind: "item",
      table: source.table,
    });
    const value = this.#expr(callbackNode.body, nested);
    if (
      !value || typeof value !== "object" || Array.isArray(value) ||
      "$" in value
    ) {
      return refuse(callbackNode.body, "Sort a mapped record of named values");
    }
    const project = new Set<string>();
    const visit = (expression: Expr) => {
      if (!expression || typeof expression !== "object") return;
      if (
        !Array.isArray(expression) && expression.$ === "item" &&
        typeof expression.field === "string"
      ) project.add(expression.field);
      for (const child of Object.values(expression)) visit(child);
    };
    visit(value);
    const type = (value: Expr): ScalarField | undefined => {
      if (value && typeof value === "object" && !Array.isArray(value)) {
        if (value.$ === "item" && typeof value.field === "string") {
          return this.#tables[source.table].fields[value.field];
        }
        if (value.$ === "count") return "integer";
      }
      return undefined;
    };
    const sortable: [string, ScalarField][] = [];
    for (const [key, expression] of Object.entries(value)) {
      const kind = type(expression);
      if (kind) sortable.push([key, kind]);
    }
    return {
      $: "sort",
      rows: {
        $: "map",
        rows: this.#readAt(
          { ...source, project: [...project] },
          map.expression.expression,
        ),
        value,
      },
      sort: this.#columns(
        callback(node.arguments[0]),
        Object.fromEntries(sortable),
        false,
      ),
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

  #nearest(window: ts.CallExpression, bindings: Bindings): Expr | undefined {
    if (
      !ts.isPropertyAccessExpression(window.expression) ||
      !this.#libraryMethod(window, "slice")
    ) return;
    const node = window.expression.expression;
    if (
      !this.#isCall(node, "nearest", search, 3) &&
      !this.#isCall(node, "nearest", search, 4)
    ) return;
    const [start, end] = window.arguments;
    if (
      window.arguments.length !== 2 || !ts.isNumericLiteral(start) ||
      Number(start.text) !== 0 || !ts.isNumericLiteral(end) ||
      !Number.isInteger(Number(end.text)) || Number(end.text) < 1 ||
      Number(end.text) > 200
    ) {
      return refuse(
        window,
        "Use nearest(...).slice(0, limit) with a limit from 1 to 200",
      );
    }
    const limit = Number(end.text);
    const [relation, key, query, options] = node.arguments;
    const rows = this.#rows(relation, bindings);
    const select = callback(key);
    const parameter = select.parameters[0]?.name;
    if (
      !rows || Object.keys(rows).length !== 2 ||
      this.#tables[rows.table].read === "self" ||
      select.parameters.length !== 1 || !parameter ||
      !ts.isIdentifier(parameter) || ts.isBlock(select.body) ||
      !this.#isCall(select.body, "toVector", search, 1) ||
      !this.#isCall(query, "toVector", search, 1)
    ) {
      return refuse(
        node,
        "Search a direct local relation with numeric vectors",
      );
    }
    const components = select.body.arguments[0];
    const targetValues = query.arguments[0];
    if (
      !ts.isArrayLiteralExpression(components) ||
      !ts.isArrayLiteralExpression(targetValues) ||
      components.elements.length !== targetValues.elements.length ||
      components.elements.length < 1 || components.elements.length > 32
    ) {
      return refuse(node, "Use fixed numeric vectors of 1 to 32 components");
    }
    const columns = components.elements.map((member) => {
      if (
        !ts.isPropertyAccessExpression(member) ||
        !ts.isIdentifier(member.expression) ||
        this.#symbol(member.expression) !== this.#symbol(parameter) ||
        this.#tables[rows.table].fields[member.name.text] !== "integer"
      ) {
        return refuse(
          member,
          "Use a declared Integer field as a vector component",
        );
      }
      return member.name.text;
    });
    const target = targetValues.elements.map((value) => {
      const numeric = ts.isNumericLiteral(value)
        ? Number(value.text)
        : ts.isPrefixUnaryExpression(value) &&
            value.operator === ts.SyntaxKind.MinusToken &&
            ts.isNumericLiteral(value.operand)
        ? -Number(value.operand.text)
        : NaN;
      return Number.isFinite(Math.fround(numeric))
        ? numeric
        : refuse(value, "Use a literal finite binary32 coordinate");
    });
    let metric = "cosine";
    for (const option of options ? object(options).properties : []) {
      if (!ts.isPropertyAssignment(option)) {
        return refuse(option, "Use named nearest options");
      }
      const name = propertyName(option.name);
      const value = option.initializer;
      if (
        name === "metric" && ts.isStringLiteral(value) &&
        ["cosine", "euclidean"].includes(value.text)
      ) {
        metric = value.text;
      } else {
        return refuse(value, "Specify a cosine or Euclidean metric");
      }
    }
    return { $: "nearest", table: rows.table, columns, target, metric, limit };
  }

  #expr(
    node: ts.Expression,
    bindings: Bindings,
    event?: ts.Symbol,
    options?: { allowRows?: boolean; allowActor?: boolean },
  ): Expr {
    if (
      ts.isCallExpression(node) && this.#randomCall(node.expression, bindings)
    ) {
      return refuse(
        node,
        "Capture context.random() in an immutable handler binding before using it",
      );
    }
    const value = this.#lowerExpr(node, bindings, event, options);
    if (
      this.reportFlows && value && typeof value === "object" &&
      !Array.isArray(value) &&
      [
        "get",
        "exists",
        "arg",
        "actor",
        "eventId",
        "time",
        "utcDay",
        "rows",
        "count",
        "groupCount",
        "numberSum",
        "rollup",
        "max",
        "nearest",
      ]
        .includes(String(value.$)) &&
      !this.flowReads.has(value)
    ) this.flowReads.set(value, node);
    return value;
  }

  #located(instruction: Instruction, node: ts.Node): Instruction {
    if (instruction.op === "put") this.#writeNodes.set(instruction, node);
    if (this.reportFlows || this.debug) this.flowSites.set(instruction, node);
    return instruction;
  }

  #bindEventFields(
    pattern: ts.ObjectBindingPattern,
    bindings: Bindings,
    parent?: InputPath,
  ): void {
    const record = this.#checker.getTypeAtLocation(pattern);
    if (parent && !isEventRecord(this.#checker, record)) {
      refuse(
        pattern,
        "Destructure a required event record by its named fields",
      );
    }
    for (const field of pattern.elements) {
      if (
        field.dotDotDotToken || field.initializer ||
        ts.isArrayBindingPattern(field.name)
      ) {
        refuse(field, "Bind a named event field without a rest or default");
      }
      const key = propertyName(field.propertyName ?? field.name);
      const source: InputPath = parent
        ? { ...parent, path: [...parent.path, key] }
        : { $: "input", arg: key, path: [] };
      if (ts.isObjectBindingPattern(field.name)) {
        this.#bindEventFields(field.name, bindings, source);
      } else {
        // Existing top-level scalar arguments retain their original wire plan.
        bindings.set(
          this.#symbol(field.name),
          parent
            ? { kind: "inputPath", value: source }
            : { kind: "lowered", value: { $: "arg", name: key } },
        );
      }
    }
  }

  #inputPath(
    node: ts.Expression,
    bindings: Bindings,
    event?: ts.Symbol,
  ): InputPath | undefined {
    if (!event) return undefined;
    if (ts.isParenthesizedExpression(node)) {
      return this.#inputPath(node.expression, bindings, event);
    }
    if (ts.isIdentifier(node)) {
      const binding = this.#binding(node, bindings);
      if (binding?.kind === "inputPath") return binding.value;
      if (
        binding?.kind === "lowered" && binding.value &&
        typeof binding.value === "object" &&
        !Array.isArray(binding.value) && binding.value.$ === "arg" &&
        typeof binding.value.name === "string"
      ) return { $: "input", arg: binding.value.name, path: [] };
    }
    if (!ts.isPropertyAccessExpression(node) || node.questionDotToken) {
      return undefined;
    }
    if (
      ts.isIdentifier(node.expression) &&
      this.#symbol(node.expression) === event
    ) {
      return { $: "input", arg: node.name.text, path: [] };
    }
    const source = this.#inputPath(node.expression, bindings, event);
    const type = this.#checker.getTypeAtLocation(node.expression);
    if (
      source &&
      (type.isUnion() ? type.types : [type]).every((member) =>
        isEventRecord(this.#checker, member)
      ) &&
      this.#checker.getPropertyOfType(type, node.name.text)
    ) return { ...source, path: [...source.path, node.name.text] };
    return undefined;
  }

  #lowerExpr(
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
    if (ts.isCallExpression(node)) {
      if (!event) {
        const nearest = this.#nearest(node, bindings);
        if (nearest) return nearest;
        const flat = this.#flatMapProjection(node, bindings);
        if (flat) return flat;
      }
      const fold = this.#numberFold(node, bindings);
      if (fold) return fold;
    }
    if (allowRows) {
      const rows = this.#rows(node, bindings);
      if (rows) return rows;
    }
    if (
      ts.isNonNullExpression(node) && ts.isCallExpression(node.expression) &&
      this.#relationMethod(node.expression, bindings)?.method === "field"
    ) {
      return this.#expr(node.expression, bindings, event, {
        allowRows,
        allowActor,
      });
    }
    if (ts.isParenthesizedExpression(node)) {
      return this.#expr(node.expression, bindings, event, {
        allowRows,
        allowActor,
      });
    }
    if (ts.isCallExpression(node)) {
      const numeric = this.#numericCall(node, bindings, event);
      if (numeric) return numeric;
    }
    if (
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.SlashToken
    ) {
      this.#capturesNumericLocals = true;
      return this.#numericOperand(node, bindings, event);
    }
    if (
      ts.isPrefixUnaryExpression(node) &&
      node.operator === ts.SyntaxKind.MinusToken &&
      this.#checker.isTypeAssignableTo(
        this.#checker.getTypeAtLocation(node.operand),
        this.#checker.getNumberType(),
      )
    ) {
      const value = this.#expr(node.operand, bindings, event);
      if (value === 0 || this.#usesBinary64(node.operand, value, bindings)) {
        this.#capturesNumericLocals = true;
        return numericOperation("negate", [value]);
      }
      return {
        $: "sub",
        left: 0,
        right: value,
      };
    }
    if (ts.isTemplateExpression(node)) {
      return {
        $: "textJoin",
        parts: templateParts(
          node,
          this.#checker,
          (part) => this.#expr(part, bindings, event),
          refuse,
        ),
      };
    }
    if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
      if (!node.text.isWellFormed()) {
        return refuse(
          node,
          "The installed row format requires well-formed Unicode literals",
        );
      }
      return node.text;
    }
    if (ts.isNumericLiteral(node) && Number.isFinite(Number(node.text))) {
      const number = Number(node.text);
      if (Number.isSafeInteger(number)) return number;
      this.#capturesNumericLocals = true;
      return numericLiteral(number);
    }
    if (node.kind === ts.SyntaxKind.TrueKeyword) return true;
    if (node.kind === ts.SyntaxKind.FalseKeyword) return false;
    if (node.kind === ts.SyntaxKind.NullKeyword) return null;
    if (ts.isIdentifier(node)) {
      const binding = this.#binding(node, bindings);
      if (binding?.kind === "inputPath") return binding.value;
      if (binding?.kind === "actor") {
        if (!allowActor) {
          return refuse(node, "Compare viewer identity to a row issuer");
        }
        return { $: "actor" };
      }
      if (binding?.kind === "lowered") return binding.value;
      if (binding?.kind === "expression") {
        return this.#expr(binding.node, bindings, event, {
          allowRows,
          allowActor,
        });
      }
    }
    if (
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.QuestionQuestionToken
    ) {
      const candidate = stripParens(node.left);
      if (
        event && ts.isElementAccessExpression(candidate) &&
        !candidate.questionDotToken
      ) {
        const receiver = candidate.expression;
        const type = this.#checker.getTypeAtLocation(receiver);
        const source = (this.#checker.isArrayType(type) ||
          this.#checker.isTupleType(type)) &&
          this.#arraySource(receiver, bindings, event);
        const index = candidate.argumentExpression;
        if (
          source && this.#checker.isTypeAssignableTo(
            this.#checker.getTypeAtLocation(index),
            this.#checker.getNumberType(),
          )
        ) {
          return {
            $: "arrayIndex",
            source,
            index: this.#expr(index, bindings, event),
            fallback: this.#expr(node.right, bindings, event),
          };
        }
      }
      if (
        ts.isCallExpression(candidate) &&
        this.#libraryMethod(candidate, "codePointAt")
      ) {
        const access = this.#stringAccess(
          candidate,
          bindings,
          event,
          node.right,
        );
        if (access) return access;
      }
      const projection = node.left;
      if (
        !event && ts.isPropertyAccessExpression(projection) &&
        projection.questionDotToken
      ) {
        const row = this.#find(projection.expression, bindings, undefined);
        if (row?.natural) {
          const field = projection.name.text;
          if (
            !["string", "boolean", "integer"].includes(
              this.#tables[row.table].fields[field],
            )
          ) {
            return refuse(
              projection.name,
              "Read a declared scalar field on the selected row",
            );
          }
          const fallback = this.#expr(node.right, bindings);
          if (fallback !== null && !isScalarDefault(fallback)) {
            return refuse(
              node.right,
              "Use a literal fallback for a missing row",
            );
          }
          return {
            $: "if",
            test: { $: "eq", left: row.key, right: null },
            then: fallback,
            else: { $: "get", table: row.table, key: row.key, field },
          };
        }
      }
      const left = stripParens(node.left);
      if (ts.isIdentifier(left)) {
        const bound = this.#binding(left, bindings);
        const value = bound?.kind === "lowered" ? bound.value : undefined;
        if (
          value === null || isScalarDefault(value) ||
          (value && typeof value === "object" && !Array.isArray(value) &&
            value.$ === "get")
        ) {
          const fallback = this.#expr(node.right, bindings, event);
          if (!isScalarDefault(fallback)) {
            return refuse(
              node.right,
              "Capture an immutable scalar as the query default",
            );
          }
          return {
            $: "if",
            test: { $: "eq", left: value, right: null },
            then: fallback,
            else: value,
          };
        }
      }
      const input = this.#inputPath(node.left, bindings, event);
      if (input) {
        const nullable = includesType(
          this.#checker.getTypeAtLocation(node.left),
          ts.TypeFlags.Null,
        );
        return {
          $: "if",
          test: nullable
            ? { $: "not", value: { $: "eq", left: input, right: null } }
            : { ...input, $: "inputPresent" },
          then: input,
          else: this.#expr(node.right, bindings, event),
        };
      }
    }
    if (
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.QuestionQuestionToken &&
      ts.isPropertyAccessExpression(node.left) && node.left.questionDotToken &&
      node.right.kind === ts.SyntaxKind.NullKeyword
    ) {
      const receiver = node.left.expression;
      const bound = ts.isIdentifier(receiver)
        ? this.#binding(receiver, bindings)
        : undefined;
      if (bound?.kind === "ownedRow") {
        return bound.fields.get(node.left.name.text) ??
          refuse(node.left.name, "Read a declared field on the captured row");
      }
      const table = this.#ownedMethod(node.left.expression, bindings, "get");
      if (
        table && Object.hasOwn(this.#tables[table].fields, node.left.name.text)
      ) {
        return {
          $: "get",
          table,
          key: { $: "actor" },
          field: node.left.name.text,
        };
      }
    }
    const owned = this.#ownedMethod(node, bindings, "get");
    if (owned) {
      const key = { $: "actor" };
      if (this.#sessionScalars.has(owned)) {
        return {
          $: "if",
          test: { $: "exists", table: owned, key },
          then: { $: "get", table: owned, key, field: "value" },
          else: this.#sessionScalars.get(owned)!,
        };
      }
      return {
        $: "if",
        test: { $: "exists", table: owned, key },
        then: Object.fromEntries(
          Object.keys(this.#tables[owned].fields).map((
            field,
          ) => [field, { $: "get", table: owned, key, field }]),
        ),
        else: null,
      };
    }
    if (ts.isObjectLiteralExpression(node)) {
      return Object.fromEntries(node.properties.map((property) => {
        if (!ts.isPropertyAssignment(property)) {
          return refuse(property, "Name each record field");
        }
        const name = propertyName(property.name);
        if (name === "$") {
          return refuse(property, "Choose a record field other than $");
        }
        return [name, this.#expr(property.initializer, bindings, event)];
      }));
    }
    if (
      ts.isBinaryExpression(node) &&
      (node.operatorToken.kind === ts.SyntaxKind.BarBarToken ||
        node.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken) &&
      this.#checker.getTypeAtLocation(node.left).flags &
        ts.TypeFlags.BooleanLike &&
      this.#checker.getTypeAtLocation(node.right).flags &
        ts.TypeFlags.BooleanLike
    ) {
      const isAnd =
        node.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken;
      const right = this.#expr(node.right, bindings, event);
      return {
        $: "if",
        test: this.#expr(node.left, bindings, event),
        then: isAnd ? right : true,
        else: isAnd ? false : right,
      };
    }
    if (
      this.#isCall(node, "rowKey", prototype) &&
      ts.isIdentifier(node.arguments[0]) &&
      this.#binding(node.arguments[0], bindings)?.kind === "item"
    ) {
      return { $: "item", field: "$key" };
    }
    if (this.#isCall(node, "rollupBy", prototype, 7)) {
      const [source, key, fields, order, tie, input, output] = node.arguments;
      const rows = this.#rows(source, bindings);
      const names = (array: ts.Expression) =>
        ts.isArrayLiteralExpression(array) &&
          array.elements.every(ts.isStringLiteral)
          ? array.elements.map((entry) => (entry as ts.StringLiteral).text)
          : undefined;
      const totals = names(fields);
      const descending = names(order);
      if (
        !rows || !ts.isStringLiteral(key) || !ts.isStringLiteral(tie) ||
        !ts.isNumericLiteral(input) || !ts.isNumericLiteral(output) ||
        !totals || !descending
      ) {
        return refuse(
          node,
          "Use declared rollup fields and literal row bounds",
        );
      }
      return {
        $: "rollup",
        rows,
        key: key.text,
        totals,
        sort: descending.map((field) => ({ field, desc: true })),
        tie: tie.text,
        inputLimit: Number(input.text),
        limit: Number(output.text),
      };
    }
    if (
      this.#isCall(node, "countBy", prototype, 2) &&
      ts.isStringLiteral(node.arguments[1])
    ) {
      const rows = this.#rows(node.arguments[0], bindings);
      const field = node.arguments[1].text;
      if (rows && Object.hasOwn(this.#tables[rows.table].fields, field)) {
        return { $: "groupCount", rows, field };
      }
      return refuse(node, "Count groups by a declared field on visible rows");
    }
    if (ts.isCallExpression(node)) {
      const result = this.#quantifier(node, bindings, event) ??
        this.#arrayCallback(node, bindings, event) ??
        (event ? this.#arrayJoin(node, bindings, event) : undefined);
      if (result) return result;
    }
    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression)) {
      const symbol = this.#definition(node.expression);
      const pattern = this.#readPatterns.get(symbol);
      if (pattern) {
        if (event) {
          return refuse(node, "Apply query read patterns only in a view");
        }
        return this.#applyReadPattern(node, symbol, pattern, bindings);
      }
      const helper = this.#helpers.get(symbol);
      if (helper) {
        const sibling = this.#siblingHelperSymbols.has(symbol);
        if (
          sibling &&
          (this.#remainingSiblingCalls-- <= 0 || this.#activeHelpers.size >= 32)
        ) {
          return refuse(
            node,
            "Sibling helper expansion exceeds its call or depth bound",
          );
        }
        if (this.#writeHelper(node)) {
          return refuse(
            node,
            "Call a checking or writing helper only as a handler statement",
          );
        }
        if (this.#activeHelpers.has(symbol)) {
          return refuse(node, "Use a non-recursive helper");
        }
        if (helper.parameters.length !== node.arguments.length) {
          return refuse(node, "Supply every named helper argument");
        }
        const body = helper.body;
        const local: Bindings = new Map();
        for (const [index, parameter] of helper.parameters.entries()) {
          const argument = node.arguments[index];
          const value = this.#expr(argument, bindings, event);
          // A guard can leave a parameter unused, so inlining must not skip a fallible argument.
          if (
            (ts.isBlock(body) || sibling) &&
            value !== null && typeof value === "object" &&
            (Array.isArray(value) || value.$ !== "arg" && value.$ !== "item")
          ) {
            return refuse(
              argument,
              "Pass a literal, event argument, or current row field to a guarded helper",
            );
          }
          local.set(this.#symbol(parameter.name), { kind: "lowered", value });
        }
        this.#activeHelpers.add(symbol);
        this.#usedHelpers.add(symbol);
        try {
          return ts.isBlock(body)
            ? this.#helperBranch(body.statements, local, event, body)
            : this.#expr(body, local, event);
        } finally {
          this.#activeHelpers.delete(symbol);
        }
      }
    }
    if (ts.isCallExpression(node)) {
      if (this.#isCall(node, "requestId", prototype, 0)) {
        if (!event) {
          return refuse(
            node,
            "Request identity is available only in a handler",
          );
        }
        return { $: "eventId" };
      }
      if (
        ts.isIdentifier(node.expression) &&
        this.#intrinsic(node.expression, "compositeKey", prototype)
      ) {
        return {
          $: "key",
          parts: node.arguments.map((item) =>
            this.#expr(item, bindings, event, { allowActor: true })
          ),
        };
      }
      const reference = this.#childFieldMethod(node, bindings, "get");
      if (reference && node.arguments.length === 0) {
        return {
          $: "get",
          table: reference.table,
          key: childFieldKey(reference),
          field: reference.field,
        };
      }
      const method = this.#relationMethod(node, bindings);
      if (method?.method === "hasKey" && node.arguments.length === 1) {
        return {
          $: "exists",
          table: method.table,
          key: this.#expr(node.arguments[0], bindings, event, {
            allowActor: true,
          }),
        };
      }
      if (
        method?.method === "field" && node.arguments.length === 2 &&
        ts.isStringLiteral(node.arguments[1])
      ) {
        return {
          $: "get",
          table: method.table,
          key: this.#expr(node.arguments[0], bindings, event, {
            allowActor: true,
          }),
          field: node.arguments[1].text,
        };
      }
      if (this.#isCall(node, "joinRows", prototype, 6)) {
        return event
          ? refuse(node, "Export joinRows directly as a view")
          : this.#join(node, bindings, false);
      }
      if (this.#isCall(node, "summarizeRows", prototype, 6)) {
        return event
          ? refuse(node, "Export summarizeRows directly as a view")
          : this.#join(node, bindings, true);
      }
      const sorted = this.#derivedSort(node, bindings);
      if (sorted) return sorted;
      const projection = this.#orderedProjection(node, bindings, event);
      if (projection) return projection;
      if (
        !event && (this.#libraryMethod(node, "toSorted") ||
          this.#libraryMethod(node, "slice"))
      ) {
        const window = this.#sortedRows(node, bindings, event);
        if (window && this.#localRelations.has(window.query.table)) {
          const { query, sort, limit } = window;
          this.#keyOrderedViewSources.set(query.table, node);
          return this.#readAt({
            ...query,
            project: Object.keys(this.#tables[query.table].fields),
            sort,
            ...(limit === undefined ? {} : { limit }),
          }, node);
        }
      }
      const maximum = this.#max(node, bindings);
      if (maximum) return maximum;
      if (ts.isPropertyAccessExpression(node.expression)) {
        const receiver = node.expression.expression;
        const method = node.expression.name.text;
        const receiverType = this.#checker.getTypeAtLocation(receiver);
        if (
          method === "includes" && this.#libraryMethod(node, method) &&
          (this.#checker.isArrayType(receiverType) ||
            this.#checker.isTupleType(receiverType))
        ) {
          const [needle, offset] = node.arguments;
          const position = offset && ts.isIdentifier(offset) &&
              offset.text === "undefined" &&
              !this.#symbol(offset).declarations?.length
            ? undefined
            : offset;
          if (
            node.questionDotToken || node.expression.questionDotToken ||
            !needle || node.arguments.length > 2 ||
            !isHandlerScalar(this.#checker.getTypeAtLocation(needle)) ||
            position &&
              !this.#checker.isTypeAssignableTo(
                this.#checker.getTypeAtLocation(position),
                this.#checker.getNumberType(),
              )
          ) {
            return refuse(
              node,
              "Search an event array using a scalar needle and optional numeric position",
            );
          }
          const source = this.#localArray(receiver, bindings) ??
            this.#inputPath(receiver, bindings, event);
          if (!source) {
            return refuse(
              receiver,
              "Bind the computed scalar array to a local before calling includes",
            );
          }
          return {
            ...source,
            $: "arrayIncludes",
            needle: this.#inputPath(needle, bindings, event) ??
              this.#expr(needle, bindings, event),
            ...(position
              ? { position: this.#expr(position, bindings, event) }
              : {}),
          };
        }
        if (
          method === "isNaN" && node.arguments.length === 1 &&
          !node.questionDotToken && !node.expression.questionDotToken &&
          ts.isIdentifier(receiver) && receiver.text === "Number" &&
          this.#libraryMethod(node, method) &&
          this.#symbol(receiver).declarations?.some((declaration) =>
            this.#program.isSourceFileDefaultLibrary(
              declaration.getSourceFile(),
            )
          )
        ) {
          const call = stripParens(node.arguments[0]);
          if (
            ts.isCallExpression(call) && this.#libraryMethod(call, "charCodeAt")
          ) {
            const test = this.#stringAccess(
              call,
              bindings,
              event,
              undefined,
              true,
            );
            if (test) return test;
          }
        }
        const access = this.#stringAccess(node, bindings, event);
        if (access) return access;
        const range = method === "slice" || method === "substring";
        if (
          (range || stringMatchMethods.has(method)) &&
          this.#libraryMethod(node, method) &&
          this.#checker.isTypeAssignableTo(
            this.#checker.getTypeAtLocation(receiver),
            this.#checker.getStringType(),
          )
        ) {
          const [first, offset] = node.arguments.map((argument) =>
            ts.isIdentifier(argument) && argument.text === "undefined" &&
              !this.#symbol(argument).declarations?.length
              ? undefined
              : argument
          );
          if (
            node.questionDotToken || node.expression.questionDotToken ||
            (!first && method !== "slice") || node.arguments.length > 2 ||
            first && !this.#checker.isTypeAssignableTo(
                this.#checker.getTypeAtLocation(first),
                range
                  ? this.#checker.getNumberType()
                  : this.#checker.getStringType(),
              ) ||
            offset && !this.#checker.isTypeAssignableTo(
                this.#checker.getTypeAtLocation(offset),
                this.#checker.getNumberType(),
              )
          ) {
            return refuse(
              node,
              range
                ? "Use numeric string range bounds"
                : "Use a string needle and an optional numeric position",
            );
          }
          const value = this.#expr(receiver, bindings, event);
          const argument = first ? this.#expr(first, bindings, event) : 0;
          const position = offset && this.#expr(offset, bindings, event);
          return range
            ? {
              $: method === "slice" ? "stringSlice" : "stringSubstring",
              value,
              start: argument,
              ...(position === undefined ? {} : { end: position }),
            }
            : {
              $: "stringMatch",
              method,
              value,
              needle: argument,
              ...(position === undefined ? {} : { position }),
            };
        }
      }
      if (ts.isPropertyAccessExpression(node.expression)) {
        const method = node.expression.name.text;
        if (
          (method === "trim" || method === "trimStart" ||
            method === "trimEnd") &&
          this.#libraryMethod(node, method) && !node.arguments.length &&
          !node.questionDotToken && !node.expression.questionDotToken
        ) {
          return {
            $: method,
            value: this.#expr(node.expression.expression, bindings, event),
          };
        }
      }
    }
    if (ts.isPropertyAccessExpression(node) && !node.questionDotToken) {
      if (
        event && ts.isIdentifier(node.expression) &&
        this.#symbol(node.expression) === event
      ) return { $: "arg", name: node.name.text };
      const item = ts.isIdentifier(node.expression)
        ? this.#binding(node.expression, bindings)
        : undefined;
      if (item?.kind === "ownedRow") {
        return item.fields.get(node.name.text) ??
          refuse(node.name, "Read a declared field on the captured row");
      }
      if (
        item?.kind === "item" &&
        Object.hasOwn(this.#tables[item.table].fields, node.name.text)
      ) {
        return { $: "item", field: node.name.text };
      }
      const row = this.#find(node.expression, bindings, event);
      if (row) {
        if (!Object.hasOwn(this.#tables[row.table].fields, node.name.text)) {
          return refuse(node.name, "Read a declared field on this row");
        }
        return {
          $: "get",
          table: row.table,
          key: row.key,
          field: node.name.text,
        };
      }
      const input = this.#inputPath(node, bindings, event);
      if (input) return input;
      if (node.name.text === "length") {
        const type = this.#checker.getTypeAtLocation(node.expression);
        if (
          this.#checker.isTypeAssignableTo(type, this.#checker.getStringType())
        ) {
          return {
            $: "stringLength",
            value: this.#expr(node.expression, bindings, event),
          };
        }
        if (
          event &&
          (this.#checker.isArrayType(type) || this.#checker.isTupleType(type))
        ) {
          const source = this.#arraySource(node.expression, bindings, event);
          if (source) return { $: "arrayLength", source };
        }
        const rows = this.#rows(node.expression, bindings, event);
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
      node.operatorToken.kind === ts.SyntaxKind.PlusToken &&
      ts.isNonNullExpression(node.left) &&
      ts.isCallExpression(node.left.expression) &&
      ts.isNumericLiteral(node.right) &&
      Number.isSafeInteger(Number(node.right.text)) &&
      this.#relationMethod(node.left.expression, bindings)?.method === "field"
    ) {
      return {
        $: "add",
        left: this.#expr(node.left, bindings, event),
        right: Number(node.right.text),
      };
    }
    if (ts.isBinaryExpression(node)) {
      const operator = node.operatorToken.kind;
      if (
        operator === ts.SyntaxKind.EqualsEqualsEqualsToken ||
        operator === ts.SyntaxKind.ExclamationEqualsEqualsToken
      ) {
        const empty = (operand: ts.Expression) =>
          operand.kind === ts.SyntaxKind.NullKeyword
            ? "null"
            : ts.isIdentifier(operand) && operand.text === "undefined" &&
                !this.#symbol(operand).declarations?.length
            ? "undefined"
            : undefined;
        const left = empty(node.left);
        const marker = left ?? empty(node.right);
        const operand = left ? node.right : node.left;
        const bound = marker === "null" && ts.isIdentifier(operand)
          ? this.#binding(operand, bindings)
          : undefined;
        if (bound?.kind === "ownedRow") {
          return operator === ts.SyntaxKind.ExclamationEqualsEqualsToken
            ? bound.present
            : { $: "not", value: bound.present };
        }
        const input = marker && this.#inputPath(operand, bindings, event);
        if (
          input && (input.path.length || input.arg === undefined ||
            includesType(
              this.#checker.getTypeAtLocation(operand),
              ts.TypeFlags.Null | ts.TypeFlags.Undefined,
            ))
        ) {
          const present = { ...input, $: "inputPresent" };
          const equals: Expr = marker === "undefined"
            ? { $: "not", value: present }
            : {
              $: "if",
              test: present,
              then: { $: "eq", left: input, right: null },
              else: false,
            };
          return operator === ts.SyntaxKind.EqualsEqualsEqualsToken
            ? equals
            : { $: "not", value: equals };
        }
      }
    }
    const presence = this.#presentRow(node, bindings, event);
    if (presence) {
      const { table, key, natural } = presence.row;
      return natural
        ? { $: "not", value: { $: "eq", left: key, right: null } }
        : { $: "exists", table, key };
    }
    if (ts.isBinaryExpression(node)) {
      const kind = node.operatorToken.kind;
      if (kind === ts.SyntaxKind.PlusToken) {
        const types = [node.left, node.right].map((part) =>
          this.#checker.getTypeAtLocation(part)
        );
        if (
          types.some((type) =>
            this.#checker.isTypeAssignableTo(
              type,
              this.#checker.getStringType(),
            )
          ) &&
          types.every(isStringOperand)
        ) {
          const parts: Expr[] = [];
          for (const operand of [node.left, node.right]) {
            const value = this.#expr(operand, bindings, event);
            if (
              value && typeof value === "object" && !Array.isArray(value) &&
              value.$ === "textJoin" && Array.isArray(value.parts)
            ) { for (const part of value.parts) parts.push(part); } else {parts
                .push(value);}
          }
          return { $: "textJoin", parts };
        }
      }
      const arithmetic = integerOperators.get(kind);
      if (
        arithmetic &&
        [node.left, node.right].every((operand) =>
          this.#checker.isTypeAssignableTo(
            this.#checker.getTypeAtLocation(operand),
            this.#checker.getNumberType(),
          )
        )
      ) {
        const left = this.#expr(node.left, bindings, event);
        const right = this.#expr(node.right, bindings, event);
        if (
          this.#usesBinary64(node.left, left, bindings) ||
          this.#usesBinary64(node.right, right, bindings)
        ) {
          return numericOperation(arithmetic, [
            this.#numericOperand(node.left, bindings, event),
            this.#numericOperand(node.right, bindings, event),
          ]);
        }
        return { $: arithmetic, left, right };
      }
      if (
        kind === ts.SyntaxKind.LessThanToken ||
        kind === ts.SyntaxKind.GreaterThanToken ||
        kind === ts.SyntaxKind.LessThanEqualsToken ||
        kind === ts.SyntaxKind.GreaterThanEqualsToken
      ) {
        if (
          ![node.left, node.right].every((operand) =>
            this.#checker.isTypeAssignableTo(
              this.#checker.getTypeAtLocation(operand),
              this.#checker.getNumberType(),
            )
          )
        ) return refuse(node, "Compare integer expressions");
        const left = this.#expr(node.left, bindings, event);
        const right = this.#expr(node.right, bindings, event);
        if (
          this.#usesBinary64(node.left, left, bindings) ||
          this.#usesBinary64(node.right, right, bindings)
        ) {
          return numericOperation(numericComparisons.get(kind)!, [
            this.#numericOperand(node.left, bindings, event),
            this.#numericOperand(node.right, bindings, event),
          ]);
        }
        const swapped = kind === ts.SyntaxKind.GreaterThanToken ||
          kind === ts.SyntaxKind.LessThanEqualsToken;
        const less = {
          $: "lt",
          left: swapped ? right : left,
          right: swapped ? left : right,
        };
        return kind === ts.SyntaxKind.LessThanEqualsToken ||
            kind === ts.SyntaxKind.GreaterThanEqualsToken
          ? { $: "not", value: less }
          : less;
      }
    }
    if (
      ts.isBinaryExpression(node) &&
      (node.operatorToken.kind === ts.SyntaxKind.EqualsEqualsEqualsToken ||
        node.operatorToken.kind === ts.SyntaxKind.ExclamationEqualsEqualsToken)
    ) {
      if (
        this.#arrayCallbackDepth &&
        [node.left, node.right].some((operand) =>
          !isHandlerScalar(this.#checker.getTypeAtLocation(operand))
        )
      ) {
        return refuse(
          node,
          "Compare scalar callback values after narrowing missing inputs",
        );
      }
      const left = this.#expr(node.left, bindings, event, { allowActor: true });
      const right = this.#expr(node.right, bindings, event, {
        allowActor: true,
      });
      if (
        (this.#usesBinary64(node.left, left, bindings) ||
          this.#usesBinary64(node.right, right, bindings)) &&
        [node.left, node.right].every((operand) =>
          this.#checker.isTypeAssignableTo(
            this.#checker.getTypeAtLocation(operand),
            this.#checker.getNumberType(),
          )
        )
      ) {
        return numericOperation(
          numericComparisons.get(node.operatorToken.kind)!,
          [
            this.#numericOperand(node.left, bindings, event),
            this.#numericOperand(node.right, bindings, event),
          ],
        );
      }
      const comparison = { $: "eq", left, right };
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

  #caseKey(
    literal: ts.Expression,
    bindings: Bindings,
    event: ts.Symbol | undefined,
    seen: Set<Scalar>,
  ): Scalar {
    if (
      !ts.isStringLiteral(literal) && !ts.isNumericLiteral(literal) &&
      literal.kind !== ts.SyntaxKind.TrueKeyword &&
      literal.kind !== ts.SyntaxKind.FalseKeyword
    ) {
      return refuse(literal, "Use literal scalar case labels");
    }
    const key = this.#expr(literal, bindings, event);
    if (typeof key === "object" || seen.has(key)) {
      return refuse(literal, "Use distinct scalar case labels");
    }
    seen.add(key);
    return key;
  }

  #handlerSwitch(
    step: ts.SwitchStatement,
    bindings: Bindings,
    event: ts.Symbol,
    slot: number,
  ): Instruction[] {
    if (slot >= 32) {
      return refuse(step, "Use at most 32 in-scope handler locals");
    }
    if (!isHandlerScalar(this.#checker.getTypeAtLocation(step.expression))) {
      return refuse(step.expression, "Switch on a scalar handler value");
    }
    const expression = step.expression;
    const unionMembers = (type: ts.Type) => type.isUnion() ? type.types : [];
    const tag = ts.isPropertyAccessExpression(expression)
      ? eventDiscriminator(
        this.#checker,
        unionMembers(this.#checker.getTypeAtLocation(expression.expression)),
        expression,
      )
      : undefined;
    const selector = tag && ts.isPropertyAccessExpression(expression) &&
        expression.name.text === tag.name
      ? this.#inputPath(expression, bindings, event)
      : undefined;
    const seen = new Set<Scalar>();
    const groups: { keys: Scalar[]; body: Instruction[] }[] = [];
    let keys: Scalar[] = [];
    let tail: Instruction[] = [];
    for (const clause of step.caseBlock.clauses) {
      const lastClause = clause === step.caseBlock.clauses.at(-1);
      if (ts.isCaseClause(clause)) {
        keys.push(this.#caseKey(clause.expression, bindings, event, seen));
        if (!clause.statements.length && !lastClause) {
          if (selector) {
            return refuse(clause, "Give each event variant its own branch");
          }
          continue;
        }
      } else if (selector) {
        return refuse(clause, "List each event variant explicitly");
      } else if (!lastClause) {
        return refuse(clause, "Put the default handler branch last");
      }
      const last = clause.statements.at(-1);
      if (
        last && !lastClause && !ts.isBreakStatement(last) &&
        !ts.isThrowStatement(last)
      ) {
        return refuse(
          last,
          "Finish a nonempty handler case with break or throw",
        );
      }
      const body = this.#steps(
        clause,
        bindings,
        event,
        selector ? slot : slot + 1,
      );
      const labels = ts.isDefaultClause(clause)
        ? null
        : keys.toSorted((a, b) => {
          const left = JSON.stringify(a);
          const right = JSON.stringify(b);
          return left < right ? -1 : left > right ? 1 : 0;
        });
      nameCaseWrites(body, labels, clause);
      if (ts.isDefaultClause(clause)) {
        tail = body;
        // Empty labels immediately before default select the same body.
        break;
      }
      groups.push({ keys, body });
      keys = [];
    }
    if (
      selector && tag && (seen.size !== tag.cases.length ||
        tag.cases.some(({ label }) => !seen.has(label)))
    ) {
      return refuse(expression, "Cover every declared event variant");
    }
    const capture = selector ? undefined : this.#located({
      op: "capture",
      value: this.#expr(step.expression, bindings, event),
    }, step.expression);
    for (const { keys, body } of groups.reverse()) {
      const matches = keys.map((key) => ({
        $: "eq",
        left: selector ?? { $: "local", slot },
        right: key,
      }));
      const test = matches.reduce<Expr>(
        (previous, match) =>
          previous === false
            ? match
            : { $: "if", test: previous, then: true, else: match },
        false,
      );
      tail = [{ op: "if", test, then: body, else: tail }];
    }
    return capture ? [capture, ...tail] : tail;
  }

  #helperBranch(
    statements: readonly ts.Statement[],
    bindings: Bindings,
    event: ts.Symbol | undefined,
    owner: ts.Node,
    index = 0,
  ): Expr {
    const statement = statements[index];
    if (!statement) {
      return refuse(owner, "Return a scalar value on every helper branch");
    }
    const terminal = index === statements.length - 1;
    if (ts.isReturnStatement(statement) && statement.expression && terminal) {
      return this.#expr(statement.expression, bindings, event);
    }
    if (terminal && ts.isSwitchStatement(statement)) {
      const clauses = statement.caseBlock.clauses;
      const fallback = clauses.at(-1);
      if (!fallback || !ts.isDefaultClause(fallback)) {
        return refuse(
          statement,
          "Finish a scalar switch with a default return",
        );
      }
      const selected = this.#expr(statement.expression, bindings, event);
      if (
        typeof selected === "object" && selected !== null &&
        (Array.isArray(selected) ||
          selected.$ !== "arg" && selected.$ !== "item")
      ) {
        return refuse(
          statement.expression,
          "Switch on a scalar argument or row field",
        );
      }
      let result = this.#helperBranch(
        fallback.statements,
        bindings,
        event,
        fallback,
      );
      let arm = result;
      const seen = new Set<Scalar>();
      for (let i = clauses.length - 2; i >= 0; --i) {
        const clause = clauses[i];
        if (!ts.isCaseClause(clause)) {
          return refuse(clause, "Put the default return last");
        }
        const key = this.#caseKey(clause.expression, bindings, event, seen);
        if (clause.statements.length) {
          arm = this.#helperBranch(clause.statements, bindings, event, clause);
        }
        result = {
          $: "if",
          test: { $: "eq", left: selected, right: key },
          then: arm,
          else: result,
        };
      }
      return result;
    }
    if (
      !ts.isIfStatement(statement) ||
      !(this.#checker.getTypeAtLocation(statement.expression).flags &
        ts.TypeFlags.BooleanLike) ||
      statement.elseStatement && !terminal
    ) {
      return refuse(
        statement,
        "Use Boolean guards and terminal scalar returns in a helper",
      );
    }
    const branch = (arm: ts.Statement) =>
      this.#helperBranch(
        ts.isBlock(arm) ? arm.statements : [arm],
        bindings,
        event,
        arm,
      );
    return {
      $: "if",
      test: this.#expr(statement.expression, bindings, event),
      then: branch(statement.thenStatement),
      else: statement.elseStatement
        ? branch(statement.elseStatement)
        : this.#helperBranch(statements, bindings, event, owner, index + 1),
    };
  }

  #writeHelper(call: ts.CallExpression) {
    if (call.questionDotToken || !ts.isIdentifier(call.expression)) return;
    const symbol = this.#symbol(call.expression);
    const helper = this.#helpers.get(symbol);
    if (
      helper && ts.isBlock(helper.body) &&
      this.#checker.getTypeAtLocation(call).flags & ts.TypeFlags.Void
    ) {
      return { symbol, parameters: helper.parameters, body: helper.body };
    }
  }

  #usesWriteHelper(node: ts.Node): boolean {
    return (ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      !!this.#writeHelper(node.expression)) ||
      ts.forEachChild(
          node,
          (child) => this.#usesWriteHelper(child) || undefined,
        ) === true;
  }

  #callWriteHelper(
    call: ts.CallExpression,
    helper: {
      symbol: ts.Symbol;
      parameters: readonly ts.ParameterDeclaration[];
      body: ts.Block;
    },
    state: Bindings,
    event: ts.Symbol,
    nextSlot: number,
  ): Instruction[] {
    if (this.#activeHelpers.has(helper.symbol)) {
      return refuse(call, "Use a non-recursive helper");
    }
    if (this.#remainingWriteCalls === 0) {
      return refuse(
        call,
        "Use at most 128 checking or writing helper calls per handler",
      );
    }
    this.#remainingWriteCalls--;
    if (helper.parameters.length !== call.arguments.length) {
      return refuse(call, "Supply every named helper argument");
    }
    const scope: Bindings = new Map();
    const setup: Instruction[] = [];
    for (const [index, parameter] of helper.parameters.entries()) {
      const argument = call.arguments[index];
      const symbol = this.#symbol(parameter.name);
      const target = ts.isIdentifier(argument)
        ? this.#binding(argument, state)
        : undefined;
      if (target?.kind === "table" || target?.kind === "actor") {
        scope.set(symbol, target);
        continue;
      }
      if (!isHandlerScalar(this.#checker.getTypeAtLocation(argument))) {
        return refuse(
          argument,
          "Pass a bound relation or a scalar value to this helper",
        );
      }
      if (nextSlot >= 32) {
        return refuse(argument, "Use at most 32 in-scope handler locals");
      }
      setup.push(this.#located({
        op: "capture",
        value: this.#expr(argument, state, event),
      }, argument));
      scope.set(symbol, {
        kind: "lowered",
        value: { $: "local", slot: nextSlot++ },
      });
    }
    for (const statement of helper.body.statements) {
      if (
        !ts.isVariableStatement(statement) &&
        !ts.isExpressionStatement(statement) &&
        !(ts.isReturnStatement(statement) && !statement.expression &&
          statement === helper.body.statements.at(-1))
      ) {
        return refuse(
          statement,
          "Use straight-line checks, writes, or helper calls in this helper",
        );
      }
    }
    this.#activeHelpers.add(helper.symbol);
    this.#usedHelpers.add(helper.symbol);
    try {
      const steps = this.#steps(helper.body, scope, event, nextSlot);
      if (steps.some(({ op }) => op === "schedule")) {
        return refuse(call, "Schedule effects explicitly in the handler");
      }
      return [...setup, ...steps];
    } finally {
      this.#activeHelpers.delete(helper.symbol);
    }
  }

  #handler(
    body: ts.ArrowFunction,
    bound: ts.CallExpression,
    bindings: Bindings,
    register: (reference: ChildField) => void,
  ): Instruction[] {
    if (
      bound.arguments.length !== 1 || !ts.isBlock(body.body) ||
      body.parameters.length < 1 || body.parameters.length > 3
    ) {
      return refuse(
        body,
        "Use a named event and destructure any handler state",
      );
    }
    const argument = object(bound.arguments[0]);
    const state = this.#state(body.parameters[1], (name) => {
      const property = argument.properties.find((item) =>
        ts.isPropertyAssignment(item) && propertyName(item.name) === name
      );
      if (!property || !ts.isPropertyAssignment(property)) return undefined;
      const value = property.initializer;
      if (
        !this.#isCall(value, "childField", prototype, 3) ||
        !ts.isCallExpression(value)
      ) {
        return undefined;
      }
      const [source, owner, field] = value.arguments;
      const binding = ts.isIdentifier(source) &&
        this.#binding(source, bindings);
      if (
        binding && binding.kind === "table" &&
        ts.isStringLiteral(owner) && ts.isStringLiteral(field)
      ) {
        const table = this.#tables[binding.name];
        if (
          table.read === "issuer" && table.write === "issuer" &&
          field.text !== "issuer" && Object.hasOwn(table.fields, field.text)
        ) {
          const reference: ChildField = {
            kind: "childField",
            table: binding.name,
            owner: owner.text,
            field: field.text,
          };
          register(reference);
          return reference;
        }
      }
      return refuse(
        value,
        "Bind a scalar field of the child's issuer-owned row",
      );
    });
    for (const [symbol, table] of state) {
      if (table.kind === "childField") continue;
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
    const parameter = body.parameters[0];
    const input = parameter.name;
    const eventSymbol = this.#checker.getSignatureFromDeclaration(body)
      ?.parameters[0];
    if (!eventSymbol || parameter.initializer || parameter.dotDotDotToken) {
      return refuse(parameter, "Use one required handler event parameter");
    }
    if (!ts.isIdentifier(input)) {
      if (!ts.isObjectBindingPattern(input)) {
        return refuse(input, "Destructure named handler event fields");
      }
      this.#bindEventFields(input, state);
    }
    const context = body.parameters[2];
    if (context && ts.isIdentifier(context.name)) {
      state.set(this.#symbol(context.name), { kind: "handlerContext" });
    } else if (context) {
      if (!ts.isObjectBindingPattern(context.name)) {
        return refuse(context, "Destructure handler context");
      }
      for (const item of context.name.elements) {
        if (
          !ts.isIdentifier(item.name) || item.initializer || item.dotDotDotToken
        ) {
          return refuse(item, "Destructure a named handler context field");
        }
        const field = propertyName(item.propertyName ?? item.name);
        if (field === "issuer") {
          state.set(this.#symbol(item.name), { kind: "actor" });
        } else if (field === "time" || field === "utcDay") {
          state.set(this.#symbol(item.name), {
            kind: "lowered",
            value: { $: field },
          });
        } else if (field === "random") {
          state.set(this.#symbol(item.name), { kind: "random" });
        } else {
          return refuse(item, "Use a trusted handler context field");
        }
      }
    }
    this.#remainingWriteCalls = 128;
    const loops = body.body.statements.filter(ts.isForOfStatement);
    if (loops.length) {
      if (
        loops.length !== 1 ||
        body.body.statements.some((step) =>
          !ts.isForOfStatement(step) && !ts.isVariableStatement(step) &&
          !(ts.isExpressionStatement(step) &&
            this.#isCall(step.expression, "require", prototype))
        )
      ) {
        return refuse(
          loops[0],
          "Use one top-level loop with only immutable locals and guards around it",
        );
      }
      return this.#steps(body.body, state, eventSymbol, 0, loops[0]);
    }
    if (
      body.body.statements.some((statement) =>
        ts.isVariableStatement(statement) &&
        !!(statement.declarationList.flags & ts.NodeFlags.Let)
      ) ||
      [...state.values()].some(({ kind }) =>
        kind === "random" || kind === "handlerContext"
      ) ||
      this.#usesWriteHelper(body.body)
    ) {
      return this.#steps(body.body, state, eventSymbol, 0);
    }
    this.#capturesArrayCallbacks = false;
    this.#capturesNumericLocals = false;
    this.#capturesLocalArrays = false;
    this.#capturesRowBindings = false;
    const instructions = this.#steps(body.body, state, eventSymbol);
    // Preserve the wire plans of handlers whose reads can already be inlined.
    return this.#capturesNumericLocals || this.#capturesLocalArrays ||
        this.#capturesArrayCallbacks ||
        this.#capturesRowBindings ||
        readsAfterWrite(instructions, new Set())
      ? this.#steps(body.body, state, eventSymbol, 0)
      : instructions;
  }

  #throwReason(statement: ts.ThrowStatement): string {
    const call = statement.expression;
    if (
      ts.isNewExpression(call) && ts.isIdentifier(call.expression) &&
      call.expression.text === "Error" && call.arguments?.length === 1
    ) {
      const symbol = this.#symbol(call.expression);
      const argument = call.arguments[0];
      if (
        symbol.valueDeclaration &&
        this.#program.isSourceFileDefaultLibrary(
          symbol.valueDeclaration.getSourceFile(),
        ) &&
        ts.isStringLiteralLike(argument) && argument.text.isWellFormed() &&
        argument.text.length > 0 &&
        new TextEncoder().encode(argument.text).length <= 512
      ) return argument.text;
    }
    return refuse(
      statement,
      "Throw the built-in Error with a nonempty literal reason of at most 512 UTF-8 bytes",
    );
  }

  #heldRow(
    receiver: ts.Identifier,
    statement: ts.Statement,
    state: Bindings,
    event: ts.Symbol,
  ) {
    const row = this.#find(receiver, state, event);
    if (
      !row || !(
        typeof row.key === "string" ||
        row.key && typeof row.key === "object" && !Array.isArray(row.key) &&
          row.key.$ === "arg"
      )
    ) {
      return refuse(
        receiver,
        "Find this row by a literal or event key before assigning a field",
      );
    }
    const symbol = this.#symbol(receiver);
    let guarded = false;
    for (
      let child: ts.Node = statement;
      child.parent && !ts.isFunctionLike(child);
      child = child.parent
    ) {
      const branch = child.parent;
      if (ts.isIfStatement(branch) && branch.thenStatement === child) {
        const presence = this.#presentRow(branch.expression, state, event);
        if (
          presence && ts.isIdentifier(presence.receiver) &&
          this.#symbol(presence.receiver) === symbol
        ) {
          guarded = true;
          break;
        }
      }
    }
    if (!guarded) {
      return refuse(
        receiver,
        "Guard this row operation with if (row !== undefined)",
      );
    }
    return row;
  }

  #rowAssignment(
    statement: ts.ExpressionStatement,
    state: Bindings,
    event: ts.Symbol,
  ): Instruction | undefined {
    const assignment = statement.expression;
    if (
      ts.isCallExpression(assignment) &&
      this.#libraryMethod(assignment, "assign") &&
      ts.isPropertyAccessExpression(assignment.expression) &&
      ts.isIdentifier(assignment.expression.expression) &&
      assignment.expression.expression.text === "Object"
    ) {
      const [receiver, patch] = assignment.arguments;
      const global =
        this.#symbol(assignment.expression.expression).valueDeclaration;
      if (
        !global ||
        !this.#program.isSourceFileDefaultLibrary(global.getSourceFile()) ||
        assignment.arguments.length !== 2 || !ts.isIdentifier(receiver)
      ) {
        return refuse(
          assignment,
          "Apply one object literal patch to a held row with Object.assign",
        );
      }
      const row = this.#heldRow(receiver, statement, state, event);
      const fields = this.#writeFields(
        ts.isSatisfiesExpression(patch) ? patch.expression : patch,
        this.#tables[row.table],
        state,
        event,
        this.#checker.getTypeAtLocation(receiver),
      );
      return this.#located({ op: "put", ...row, fields }, statement);
    }
    if (!ts.isBinaryExpression(assignment)) return undefined;
    const compound = compoundAssignments.get(assignment.operatorToken.kind);
    if (
      !compound && assignment.operatorToken.kind !== ts.SyntaxKind.EqualsToken
    ) {
      return undefined;
    }
    const access = assignment.left;
    if (
      !ts.isPropertyAccessExpression(access) ||
      !ts.isIdentifier(access.expression)
    ) {
      return refuse(access, "Assign a declared field on a held row");
    }
    const row = this.#heldRow(access.expression, statement, state, event);
    const field = access.name.text;
    const relation = this.#tables[row.table];
    const fieldType = relation.fields[field];
    if (
      !Object.hasOwn(relation.fields, field) || field === "$key" ||
      field === "issuer" && relation.write === "issuer"
    ) {
      return refuse(access, "Assign a declared writable row field");
    }
    if (compound && fieldType !== "integer") {
      return refuse(
        access,
        "Use compound arithmetic only on a declared Integer field",
      );
    }
    const right = this.#expr(assignment.right, state, event);
    const value: Expr = compound
      ? {
        $: compound,
        left: this.#readAt({ $: "get", ...row, field }, access),
        right,
      }
      : right;
    return this.#located({
      op: "put",
      ...row,
      fields: { [field]: value },
    }, statement);
  }

  #randomCall(callee: ts.Expression, bindings: Bindings): boolean {
    if (ts.isIdentifier(callee)) {
      return this.#binding(callee, bindings)?.kind === "random";
    }
    return ts.isPropertyAccessExpression(callee) &&
      !callee.questionDotToken && callee.name.text === "random" &&
      ts.isIdentifier(callee.expression) &&
      this.#binding(callee.expression, bindings)?.kind === "handlerContext";
  }

  #localAssignment(
    statement: ts.Statement,
    bindings: Bindings,
  ): ts.BinaryExpression | undefined {
    if (!ts.isExpressionStatement(statement)) return;
    const assign = statement.expression;
    if (
      ts.isBinaryExpression(assign) && ts.isIdentifier(assign.left) &&
      (assign.operatorToken.kind === ts.SyntaxKind.EqualsToken ||
        compoundAssignments.has(assign.operatorToken.kind))
    ) {
      const binding = this.#binding(assign.left, bindings);
      if (binding?.kind === "lowered" && binding.mutable) return assign;
    }
  }

  #updatesLocal(node: ts.Statement, bindings: Bindings): boolean {
    if (ts.isBlock(node)) {
      return node.statements.some((step) => this.#updatesLocal(step, bindings));
    }
    if (ts.isIfStatement(node)) {
      return this.#updatesLocal(node.thenStatement, bindings) ||
        !!node.elseStatement &&
          this.#updatesLocal(node.elseStatement, bindings);
    }
    return this.#localAssignment(node, bindings) !== undefined;
  }

  #captureLocal(
    output: Instruction[],
    node: ts.Node,
    value: Expr,
    slot: number,
  ): Expr {
    if (slot >= 32) {
      return refuse(
        node,
        "Use at most 32 scalar captures on this handler path",
      );
    }
    output.push(this.#located({ op: "capture", value }, node));
    return { $: "local", slot };
  }

  // Convert local-only branches to lazy captures of successive scalar versions.
  #updateLocals(
    statement: ts.Statement,
    bindings: Bindings,
    event: ts.Symbol,
    output: Instruction[],
    next: number,
    guard?: Expr,
  ): number {
    if (ts.isBlock(statement)) {
      for (const step of statement.statements) {
        next = this.#updateLocals(step, bindings, event, output, next, guard);
      }
      return next;
    }
    if (ts.isIfStatement(statement)) {
      if (
        !(this.#checker.getTypeAtLocation(statement.expression).flags &
          ts.TypeFlags.BooleanLike)
      ) {
        return refuse(
          statement.expression,
          "Give the condition a Boolean value",
        );
      }
      const condition = this.#expr(statement.expression, bindings, event);
      const yes = this.#captureLocal(
        output,
        statement.expression,
        guard === undefined
          ? condition
          : { $: "if", test: guard, then: condition, else: false },
        next++,
      );
      next = this.#updateLocals(
        statement.thenStatement,
        bindings,
        event,
        output,
        next,
        yes,
      );
      if (statement.elseStatement) {
        const not = { $: "not", value: yes };
        const no: Expr = guard === undefined
          ? not
          : { $: "if", test: guard, then: not, else: false };
        next = this.#updateLocals(
          statement.elseStatement,
          bindings,
          event,
          output,
          next,
          no,
        );
      }
      return next;
    }
    const assign = this.#localAssignment(statement, bindings);
    if (!assign || assign.operatorToken.kind !== ts.SyntaxKind.EqualsToken) {
      return refuse(
        statement,
        "Use plain scalar local assignments in this branch",
      );
    }
    const symbol = this.#symbol(assign.left);
    const binding = bindings.get(symbol);
    if (
      binding?.kind !== "lowered" || !binding.mutable ||
      !isHandlerScalar(this.#checker.getTypeAtLocation(assign.right))
    ) {
      return refuse(assign, "Assign a scalar to its declared handler local");
    }
    const right = this.#expr(assign.right, bindings, event);
    const value: Expr = guard === undefined
      ? right
      : { $: "if", test: guard, then: right, else: binding.value };
    bindings.set(symbol, {
      ...binding,
      value: this.#captureLocal(output, assign, value, next++),
    });
    return next;
  }

  #steps(
    step: ts.Statement | ts.CaseOrDefaultClause,
    state: Bindings,
    event: ts.Symbol,
    nextSlot?: number,
    loop?: ts.ForOfStatement,
    start = 0,
  ): Instruction[] {
    const clause = ts.isCaseClause(step) || ts.isDefaultClause(step);
    if (ts.isBlock(step) || clause) {
      const last = step.statements.at(-1);
      const count = clause && last && ts.isBreakStatement(last) && !last.label
        ? step.statements.length - 1
        : step.statements.length;
      const block = new Map(state);
      const output: Instruction[] = [];
      let hasMutableLocals = start > 0 && [...state.values()].some(
        (binding) => binding.kind === "lowered" && binding.mutable,
      );
      for (let i = start; i < count; ++i) {
        const statement = step.statements[i];
        if (
          ts.isVariableStatement(statement) &&
          statement.declarationList.flags & ts.NodeFlags.Let
        ) {
          if (
            !ts.isBlock(step) || !ts.isArrowFunction(step.parent) ||
            step.parent.body !== step || loop || nextSlot === undefined
          ) {
            return refuse(
              statement,
              "Declare mutable scalar locals in the handler body",
            );
          }
          hasMutableLocals = true;
          for (const local of statement.declarationList.declarations) {
            if (
              !local.initializer || !ts.isIdentifier(local.name) ||
              !isHandlerScalar(this.#checker.getTypeAtLocation(local.name))
            ) {
              return refuse(local, "Initialize a named scalar handler local");
            }
            const type = this.#checker.getTypeAtLocation(local.name);
            const number = this.#checker.isTypeAssignableTo(
              type,
              this.#checker.getNumberType(),
            );
            if (!number && includesType(type, ts.TypeFlags.NumberLike)) {
              return refuse(
                local,
                "Keep a mutable numeric local numeric on every path",
              );
            }
            const value = this.#expr(local.initializer, block, event);
            block.set(this.#symbol(local.name), {
              kind: "lowered",
              mutable: true,
              value: this.#captureLocal(output, local, value, nextSlot++),
              ...(number ? { number: true } : {}),
            });
          }
          continue;
        }
        if (hasMutableLocals && this.#updatesLocal(statement, block)) {
          if (
            loop || !ts.isBlock(step) || !ts.isArrowFunction(step.parent) ||
            step.parent.body !== step || nextSlot === undefined
          ) {
            return refuse(
              statement,
              "Assign scalar locals directly in the handler body or its conditional branches",
            );
          }
          nextSlot = this.#updateLocals(
            statement,
            block,
            event,
            output,
            nextSlot,
          );
          continue;
        }
        if (
          ts.isIfStatement(statement) && !statement.elseStatement &&
          ts.isBlock(step) && ts.isArrowFunction(step.parent) &&
          !loop && bareReturn(statement.thenStatement) && i + 1 < count
        ) {
          if (
            !(this.#checker.getTypeAtLocation(statement.expression).flags &
              ts.TypeFlags.BooleanLike)
          ) {
            return refuse(
              statement.expression,
              "Give the condition a Boolean value",
            );
          }
          // A successful return preserves earlier writes and skips the remaining statements.
          output.push({
            op: "if",
            test: this.#expr(statement.expression, block, event),
            then: [],
            else: this.#steps(step, block, event, nextSlot, loop, i + 1),
          });
          return output;
        }
        const call = ts.isExpressionStatement(statement) &&
            ts.isCallExpression(statement.expression)
          ? statement.expression
          : undefined;
        const helper = call && this.#writeHelper(call);
        if (call && helper) {
          const expanded = this.#callWriteHelper(
            call,
            helper,
            block,
            event,
            nextSlot ?? 0,
          );
          nextSlot ??= 0;
          for (const step of expanded) {
            output.push(step);
            if (step.op === "capture") nextSlot++;
          }
          continue;
        }
        const thrown = ts.isIfStatement(statement) && !statement.elseStatement
          ? unconditionalThrow(statement.thenStatement)
          : undefined;
        if (
          ts.isVariableStatement(statement) &&
          statement.declarationList.flags & ts.NodeFlags.Const
        ) {
          for (const local of statement.declarationList.declarations) {
            if (!local.initializer || !ts.isIdentifier(local.name)) {
              return refuse(local, "Initialize a named immutable binding");
            }
            const symbol = this.#symbol(local.name);
            const initializer = stripParens(local.initializer);
            if (
              ts.isCallExpression(initializer) &&
              this.#randomCall(initializer.expression, block)
            ) {
              if (
                initializer.arguments.length || initializer.questionDotToken ||
                nextSlot === undefined || nextSlot >= 32
              ) {
                return refuse(
                  initializer,
                  "Capture a no-argument context.random() draw in a handler const",
                );
              }
              output.push(
                this.#located({ op: "capture", value: { $: "random" } }, local),
              );
              block.set(symbol, {
                kind: "lowered",
                value: { $: "local", slot: nextSlot++ },
                number: true,
              });
              continue;
            }
            const alias = this.#localArray(initializer, block);
            if (alias) {
              block.set(symbol, { kind: "localArray", slot: alias.slot });
              continue;
            }
            const transform = ts.isCallExpression(initializer)
              ? this.#arrayTransform(initializer, block, event)
              : undefined;
            if (
              ts.isArrayLiteralExpression(initializer) ||
              transform !== undefined
            ) {
              if (
                ts.isArrayLiteralExpression(initializer) && (
                  initializer.elements.length > 128 ||
                  initializer.elements.some((item) =>
                    ts.isOmittedExpression(item) || ts.isSpreadElement(item) ||
                    !isHandlerScalar(this.#checker.getTypeAtLocation(item))
                  )
                )
              ) {
                return refuse(
                  initializer,
                  "Capture at most 128 dense scalar array elements",
                );
              }
              this.#capturesLocalArrays = true;
              if (nextSlot !== undefined) {
                if (nextSlot >= 32) {
                  return refuse(
                    local,
                    "Use at most 32 in-scope handler locals",
                  );
                }
                const value = ts.isArrayLiteralExpression(initializer)
                  ? initializer.elements.map((item) =>
                    this.#expr(item, block, event)
                  )
                  : transform!;
                output.push(this.#located({ op: "capture", value }, local));
              }
              block.set(symbol, { kind: "localArray", slot: nextSlot ?? 0 });
              if (nextSlot !== undefined) nextSlot++;
              continue;
            }
            const input = this.#inputPath(local.initializer, block, event);
            if (
              input && this.#checker.isArrayType(
                this.#checker.getTypeAtLocation(local.initializer),
              )
            ) {
              block.set(symbol, { kind: "inputPath", value: input });
              continue;
            }
            const owned = this.#ownedMethod(initializer, block, "get");
            if (owned && this.#ownedValues.has(owned)) {
              this.#capturesRowBindings = true;
              const fields = new Map<string, Expr>();
              const names = Object.keys(this.#tables[owned].fields);
              if (nextSlot !== undefined && nextSlot + names.length >= 32) {
                return refuse(local, "Use at most 32 in-scope handler locals");
              }
              const key = { $: "actor" };
              const capture = (value: Expr): Expr => {
                this.#readAt(value, initializer);
                if (nextSlot === undefined) return value;
                output.push(this.#located({ op: "capture", value }, local));
                return { $: "local", slot: nextSlot++ };
              };
              const present = capture({ $: "exists", table: owned, key });
              for (const field of names) {
                fields.set(
                  field,
                  capture({ $: "get", table: owned, key, field }),
                );
              }
              block.set(symbol, { kind: "ownedRow", present, fields });
              continue;
            }
            const row = this.#find(local.initializer, block, event);
            if (nextSlot === undefined) {
              if (!row) this.#expr(local.initializer, block, event);
              block.set(symbol, {
                kind: "expression",
                node: local.initializer,
              });
            } else {
              if (row?.natural) {
                if (nextSlot >= 32) {
                  return refuse(
                    local,
                    "Use at most 32 in-scope handler locals",
                  );
                }
                output.push(
                  this.#located({ op: "capture", value: row.key }, local),
                );
                block.set(symbol, {
                  kind: "foundRow",
                  row: { ...row, key: { $: "local", slot: nextSlot++ } },
                });
                continue;
              }
              if (
                row ||
                !isHandlerScalar(
                  this.#checker.getTypeAtLocation(local.initializer),
                )
              ) {
                return refuse(
                  local,
                  "Capture a scalar row field instead of a whole row or collection",
                );
              }
              if (nextSlot >= 32) {
                return refuse(local, "Use at most 32 in-scope handler locals");
              }
              const value = this.#expr(local.initializer, block, event);
              output.push(this.#located({ op: "capture", value }, local));
              block.set(symbol, {
                kind: "lowered",
                value: { $: "local", slot: nextSlot++ },
                ...(this.#usesBinary64(local.initializer, value, block)
                  ? { number: true }
                  : {}),
              });
            }
          }
        } else if (
          ts.isIfStatement(statement) && thrown
        ) {
          if (
            !(this.#checker.getTypeAtLocation(statement.expression).flags &
              ts.TypeFlags.BooleanLike)
          ) {
            return refuse(
              statement.expression,
              "Give the condition a Boolean value",
            );
          }
          output.push(this.#located({
            op: "require",
            test: {
              $: "not",
              value: this.#expr(statement.expression, block, event),
            },
            reason: this.#throwReason(thrown),
          }, thrown));
        } else if (
          ts.isExpressionStatement(statement) &&
          this.#isCall(statement.expression, "require", prototype)
        ) {
          output.push(this.#located({
            op: "require",
            test: this.#expr(statement.expression.arguments[0], block, event),
          }, statement));
        } else {
          const call = ts.isLabeledStatement(statement)
            ? statement.statement
            : statement;
          if (
            i !== count - 1 && statement !== loop &&
            !(ts.isIfStatement(statement) &&
              !containsHandlerReturn(statement)) &&
            !this.#appendCall(statement) &&
            (!ts.isExpressionStatement(call) ||
              !ts.isCallExpression(call.expression) ||
              !["putKey", "deleteKey"].includes(
                this.#relationMethod(call.expression, block)?.method ?? "",
              ))
          ) {
            return refuse(
              statement,
              "Put the single append or branch after the validations",
            );
          }
          for (
            const instruction of this.#steps(
              statement,
              block,
              event,
              nextSlot,
              loop,
            )
          ) {
            output.push(instruction);
          }
        }
      }
      return output;
    }
    if (ts.isLabeledStatement(step) && !this.#appendCall(step)) {
      const call = step.statement;
      if (
        !ts.isExpressionStatement(call) ||
        !ts.isCallExpression(call.expression) ||
        this.#relationMethod(call.expression, state)?.method !== "putKey"
      ) {
        return refuse(step, "Label a collection.push or putKey statement");
      }
      const writes = this.#steps(call, state, event, nextSlot);
      const write = writes[0];
      if (writes.length !== 1 || write.op !== "put") {
        return refuse(step, "Label one keyed write");
      }
      this.#writeLabels.set(write, step.label.text);
      return writes;
    }
    if (ts.isSwitchStatement(step)) {
      return this.#handlerSwitch(step, state, event, nextSlot ?? 0);
    }
    if (ts.isForOfStatement(step)) {
      const { initializer, expression } = step;
      const binding = ts.isVariableDeclarationList(initializer) &&
          initializer.flags & ts.NodeFlags.Const &&
          initializer.declarations.length === 1
        ? initializer.declarations[0].name
        : undefined;
      const input = this.#inputPath(expression, state, event);
      if (
        input && step === loop && !step.awaitModifier && binding &&
        (ts.isIdentifier(binding) || ts.isObjectBindingPattern(binding)) &&
        this.#checker.isArrayType(this.#checker.getTypeAtLocation(expression))
      ) {
        const scope = new Map(state);
        const item: InputPath = { $: "input", path: [] };
        if (ts.isObjectBindingPattern(binding)) {
          this.#bindEventFields(binding, scope, item);
        } else {
          scope.set(this.#symbol(binding), { kind: "inputPath", value: item });
        }
        const steps = this.#steps(step.statement, scope, event, nextSlot ?? 0);
        const write = steps.at(-1);
        if (
          steps.length > 32 || write?.op !== "put" ||
          !steps.slice(0, -1).every(({ op }) =>
            op === "capture" || op === "require"
          )
        ) {
          return refuse(
            step,
            "Use checks and scalar locals before the event loop's one existing-row update",
          );
        }
        const target = this.#tables[write.table];
        const key = write.key;
        if (
          !key || typeof key !== "object" || Array.isArray(key) ||
          key.$ !== "input" || key.arg !== undefined || target.read !== "all" ||
          this.fieldPolicies.has(write.table) ||
          (target.write !== "writer" && target.write !== "owner")
        ) {
          return refuse(
            step,
            "Update a public scalar relation by a key from the current input element",
          );
        }
        return [{ op: "eachInput", source: input, steps }];
      }
      if (
        step !== loop || step.awaitModifier || !binding ||
        !ts.isIdentifier(binding) ||
        !ts.isCallExpression(expression) ||
        !this.#libraryMethod(expression, "toSorted") ||
        !ts.isPropertyAccessExpression(expression.expression) ||
        expression.arguments.length !== 1 ||
        !this.#intrinsic(expression.arguments[0], "compareRowKeys", prototype)
      ) {
        return refuse(
          step,
          "Iterate one complete local relation with for (const row of relation.toSorted(compareRowKeys))",
        );
      }
      const source = this.#rows(expression.expression.expression, state, event);
      const relation = source && this.#tables[source.table];
      if (
        !source || source.where || source.requireKey || !relation ||
        relation.read !== "all" || Object.hasOwn(relation.fields, "$key") ||
        this.fieldPolicies.has(source.table) ||
        (relation.write !== "writer" && relation.write !== "owner")
      ) {
        return refuse(
          step,
          "Iterate a complete public writable scalar relation",
        );
      }
      const scope = new Map(state);
      scope.set(this.#symbol(binding), { kind: "item", table: source.table });
      const firstSlot = nextSlot ?? 0;
      const steps = this.#steps(step.statement, scope, event, firstSlot);
      checkIteration(steps, source.table, firstSlot, step);
      return [{ op: "each", table: source.table, steps }];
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
        then: this.#steps(step.thenStatement, state, event, nextSlot),
        else: step.elseStatement
          ? this.#steps(step.elseStatement, state, event, nextSlot)
          : [],
      }];
    }
    if (
      ts.isExpressionStatement(step) && ts.isCallExpression(step.expression)
    ) {
      const helper = this.#writeHelper(step.expression);
      if (helper) {
        return this.#callWriteHelper(
          step.expression,
          helper,
          state,
          event,
          nextSlot ?? 0,
        );
      }
    }
    if (ts.isThrowStatement(step)) {
      return [
        this.#located({
          op: "require",
          test: false,
          reason: this.#throwReason(step),
        }, step),
      ];
    }
    if (ts.isReturnStatement(step) && !step.expression) return [];
    if (ts.isExpressionStatement(step)) {
      const assignment = this.#rowAssignment(step, state, event);
      if (assignment) return [assignment];
    }
    if (
      ts.isExpressionStatement(step) && ts.isCallExpression(step.expression)
    ) {
      const call = step.expression;
      const recordEffect = this.#isCall(
        call,
        "scheduleLoopbackRecord",
        prototype,
      );
      const typedRecord = this.#isCall(
        call,
        "scheduleTypedLoopback",
        prototype,
      );
      const proposedTool = this.#isCall(
        call,
        "scheduleLoopbackTool",
        prototype,
      );
      const embedding = this.#isCall(
        call,
        "scheduleLoopbackEmbedding",
        prototype,
      );
      if (
        embedding || proposedTool || typedRecord || recordEffect ||
        this.#isCall(call, "scheduleLoopback", prototype)
      ) {
        return [this.#located({
          op: "schedule",
          sink: embedding
            ? "loopback-embedding"
            : proposedTool
            ? "loopback-tool"
            : typedRecord
            ? "loopback-typed-record"
            : recordEffect
            ? "loopback-record"
            : "loopback",
          site: "",
          payload: this.#expr(call.arguments[0], state, event),
          ...(typedRecord ? { response: this.#responseFields(call) } : {}),
        }, call)];
      }
      const reference = this.#childFieldMethod(call, state, "set");
      if (reference && call.arguments.length === 1) {
        return [this.#located({
          op: "put",
          table: reference.table,
          key: childFieldKey(reference),
          fields: {
            [reference.field]: this.#expr(call.arguments[0], state, event),
          },
        }, call)];
      }
      const owned = this.#ownedMethod(call, state, "set");
      if (owned && call.arguments.length === 1) {
        return [this.#located({
          op: "put",
          table: owned,
          key: { $: "actor" },
          fields: this.#sessionScalars.has(owned)
            ? { value: this.#expr(call.arguments[0], state, event) }
            : this.#writeFields(
              call.arguments[0],
              this.#tables[owned],
              state,
              event,
            ),
        }, call)];
      }
      const target = this.#relationMethod(call, state);
      if (
        target?.method === "putKey" &&
        (call.arguments.length === 2 || call.arguments.length === 3)
      ) {
        const [input, row, guard] = call.arguments;
        const schema = this.#tables[target.table];
        const fields = this.#writeFields(row, schema, state, event);
        return [this.#located({
          op: "put",
          table: target.table,
          key: this.#expr(input, state, event, { allowActor: true }),
          fields,
          ...(guard ? { when: this.#expr(guard, state, event) } : {}),
        }, call)];
      }
      if (
        target?.method === "deleteKey" &&
        (call.arguments.length === 1 || call.arguments.length === 2)
      ) {
        const [input, guard] = call.arguments;
        return [this.#located({
          op: "delete",
          table: target.table,
          key: this.#expr(input, state, event, { allowActor: true }),
          ...(guard ? { when: this.#expr(guard, state, event) } : {}),
        }, call)];
      }
    }
    const append = this.#appendCall(step);
    const statement = append && ts.isLabeledStatement(step)
      ? step.statement
      : step;
    if (
      !ts.isExpressionStatement(statement) ||
      !ts.isCallExpression(statement.expression) ||
      !ts.isPropertyAccessExpression(statement.expression.expression) ||
      !ts.isIdentifier(statement.expression.expression.expression) ||
      statement.expression.arguments.length !== 1
    ) return refuse(step, "Use a collection call with one row");
    const call = statement.expression;
    const access = call.expression as ts.PropertyAccessExpression;
    const collection = this.#binding(access.expression as ts.Identifier, state);
    const declaration = this.#checker.getResolvedSignature(call)?.declaration;
    if (
      collection?.kind !== "table" ||
      declaration?.getSourceFile().fileName !== authoring
    ) {
      return refuse(step, "Use a declared authoring collection method");
    }
    if (access.name.text === "remove") {
      const held = call.arguments[0];
      if (!ts.isIdentifier(held)) {
        return refuse(held, "Remove a held row from its own collection");
      }
      const row = this.#heldRow(held, step, state, event);
      if (collection.name !== row.table) {
        return refuse(
          held,
          "Remove the row from the collection where it was found",
        );
      }
      return [
        this.#located(
          { op: "delete", table: collection.name, key: row.key },
          call,
        ),
      ];
    }
    if (access.name.text !== "push") {
      return refuse(step, "Use collection.push or collection.remove");
    }
    const fields = this.#writeFields(
      call.arguments[0],
      this.#tables[collection.name],
      state,
      event,
    );
    const key = { $: "key", parts: [{ $: "actor" }, { $: "eventId" }] };
    const put = this.#located({
      op: "put",
      table: collection.name,
      key,
      fields,
    }, call);
    this.#pushSites.set(put, {
      node: call,
      ...(ts.isLabeledStatement(step) ? { label: step.label.text } : {}),
    });
    return [{
      op: "require",
      test: {
        $: "eq",
        left: { $: "exists", table: collection.name, key },
        right: false,
      },
    }, put];
  }

  #appendCall(statement: ts.Statement): ts.CallExpression | undefined {
    const item = ts.isLabeledStatement(statement)
      ? statement.statement
      : statement;
    if (
      !ts.isExpressionStatement(item) ||
      !ts.isCallExpression(item.expression) ||
      item.expression.arguments.length !== 1 ||
      !ts.isPropertyAccessExpression(item.expression.expression) ||
      item.expression.expression.name.text !== "push"
    ) return undefined;
    const call = item.expression;
    return this.#checker.getResolvedSignature(call)?.declaration
        ?.getSourceFile().fileName === authoring
      ? call
      : undefined;
  }

  #writeFields(
    row: ts.Expression,
    schema: Table,
    state: Bindings,
    event: ts.Symbol,
    patchTarget?: ts.Type,
  ) {
    const values = object(row);
    const fields: [string, Expr][] = [];
    for (const field of values.properties) {
      if (
        !ts.isPropertyAssignment(field) &&
        !ts.isShorthandPropertyAssignment(field)
      ) {
        return refuse(field, "Specify each new row field");
      }
      const name = propertyName(field.name);
      if (
        name === "issuer" && schema.write === "issuer" ||
        !Object.hasOwn(schema.fields, name)
      ) {
        return refuse(
          field,
          "Only write declared fields. The engine assigns issuer",
        );
      }
      const value = ts.isShorthandPropertyAssignment(field)
        ? field.name
        : field.initializer;
      if (patchTarget) {
        const property = patchTarget.getProperty(name);
        if (
          !property ||
          !this.#checker.isTypeAssignableTo(
            this.#checker.getTypeAtLocation(value),
            this.#checker.getTypeOfSymbolAtLocation(property, value),
          )
        ) {
          return refuse(
            field,
            "Assign a value matching the held row field type",
          );
        }
      }
      fields.push([name, this.#expr(value, state, event)]);
    }
    if (patchTarget && !fields.length) {
      return refuse(values, "Assign at least one held row field");
    }
    if (
      !patchTarget && Object.keys(schema.fields).length !==
          fields.length + Number(schema.write === "issuer") ||
      new Set(fields.map(([name]) => name)).size !== fields.length
    ) {
      return refuse(values, "Initialize each declared field once");
    }
    return Object.fromEntries(fields.sort(byName));
  }
}

function byName(
  left: readonly [string, unknown],
  right: readonly [string, unknown],
): number {
  return left[0] < right[0] ? -1 : left[0] > right[0] ? 1 : 0;
}

function splitBinary(
  node: ts.Expression,
  operator: ts.SyntaxKind,
): ts.Expression[] {
  if (ts.isParenthesizedExpression(node)) {
    return splitBinary(node.expression, operator);
  }
  if (ts.isBinaryExpression(node) && node.operatorToken.kind === operator) {
    return [
      ...splitBinary(node.left, operator),
      ...splitBinary(node.right, operator),
    ];
  }
  return [node];
}

function containsHandlerReturn(node: ts.Node): boolean {
  if (ts.isFunctionLike(node)) return false;
  return ts.isReturnStatement(node) ||
    ts.forEachChild(
        node,
        (child) => containsHandlerReturn(child) || undefined,
      ) === true;
}

function bareReturn(statement: ts.Statement): boolean {
  const body = ts.isBlock(statement) && statement.statements.length === 1
    ? statement.statements[0]
    : statement;
  return ts.isReturnStatement(body) && !body.expression;
}

function unconditionalThrow(
  statement: ts.Statement,
): ts.ThrowStatement | undefined {
  const body = ts.isBlock(statement) && statement.statements.length === 1
    ? statement.statements[0]
    : statement;
  return ts.isThrowStatement(body) ? body : undefined;
}

function checkIteration(
  steps: readonly Instruction[],
  source: string,
  firstSlot: number,
  node: ts.Node,
) {
  let remaining = 32;
  const scalar = (expression: Expr): boolean => {
    if (!expression || typeof expression !== "object") return true;
    if (Array.isArray(expression)) return false;
    const op = expression.$;
    if (op === "local") {
      return typeof expression.slot === "number" &&
        expression.slot >= firstSlot;
    }
    if (op === "arg" || op === "item") return true;
    if (op === "if") {
      return scalar(expression.test) && scalar(expression.then) &&
        scalar(expression.else);
    }
    if (op === "not") return scalar(expression.value);
    return ["eq", "lt", "add", "sub", "mul", "rem"].includes(String(op)) &&
      scalar(expression.left) && scalar(expression.right);
  };
  const check = (body: readonly Instruction[]) => {
    let writes = 0;
    for (const step of body) {
      if (remaining-- === 0) {
        return refuse(node, "Use at most 32 steps in a loop body");
      }
      switch (step.op) {
        case "capture":
          if (scalar(step.value)) continue;
          break;
        case "require":
          if (scalar(step.test)) continue;
          break;
        case "if":
          if (scalar(step.test)) {
            writes += check(step.then) + check(step.else);
            continue;
          }
          break;
        case "put":
        case "delete":
          if (
            step.table === source && step.key && typeof step.key === "object" &&
            !Array.isArray(step.key) && step.key.$ === "item" &&
            step.key.field === "$key" &&
            (step.when === undefined || scalar(step.when)) &&
            (step.op !== "put" || Object.values(step.fields).every(scalar))
          ) {
            writes++;
            continue;
          }
          break;
      }
      return refuse(
        node,
        "Update only the current row using its captured scalar fields or event arguments",
      );
    }
    return writes;
  };
  if (check(steps) !== 1) {
    refuse(node, "Use one write site for the current row");
  }
}

function readsAfterWrite(
  instructions: readonly Instruction[],
  written: Set<string>,
) {
  let overlap = false;
  const visit = (expression: Expr) => {
    if (!expression || typeof expression !== "object") return;
    if (
      !Array.isArray(expression) &&
      (expression.$ === "rows" || expression.$ === "get" ||
        expression.$ === "exists" || expression.$ === "findKey") &&
      typeof expression.table === "string" && written.has(expression.table)
    ) overlap = true;
    for (const value of Object.values(expression)) visit(value);
  };
  for (const instruction of instructions) {
    switch (instruction.op) {
      case "eachInput":
        return true;
      case "each":
        if (
          written.has(instruction.table) ||
          readsAfterWrite(instruction.steps, new Set(written))
        ) return true;
        written.add(instruction.table);
        break;
      case "capture":
        visit(instruction.value);
        break;
      case "require":
        visit(instruction.test);
        break;
      case "schedule":
        visit(instruction.payload);
        break;
      case "put":
        visit(instruction.fields);
        visit(instruction.key);
        if (instruction.when !== undefined) visit(instruction.when);
        written.add(instruction.table);
        break;
      case "delete":
        visit(instruction.key);
        if (instruction.when !== undefined) visit(instruction.when);
        written.add(instruction.table);
        break;
      case "if": {
        visit(instruction.test);
        const thenWrites = new Set(written);
        const elseWrites = new Set(written);
        if (
          readsAfterWrite(instruction.then, thenWrites) ||
          readsAfterWrite(instruction.else, elseWrites)
        ) return true;
        for (const table of thenWrites) written.add(table);
        for (const table of elseWrites) written.add(table);
        break;
      }
    }
    if (overlap) return true;
  }
  return false;
}
