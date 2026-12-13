/** Declaration lowering and permanent identities for compiled row plans. */

import ts from "typescript";

import { utf8Compare } from "@commonfabric/text/utf8";

import {
  type CheckDiagnostic,
  diagnostic,
  type Report,
} from "../../check/diagnostic.ts";
import { contracts } from "../composition/contracts.ts";
import { SchemaChecks } from "../../check/schema.ts";
import {
  bodyOf,
  constInitializer,
  forEachReturnExpression,
  memberKey,
  resolveValue,
  signatureTypeBindings,
  symbolAt,
  Symbols,
  unwrap,
  walk,
} from "../../check/symbols.ts";
import {
  createPlanLock,
  deriveSiteId,
  type LockDeclarations,
  type LockRename,
  type LockRetirement,
  type PlanLock,
  PlanLockAmbiguityError,
  PlanLockChangeError,
  reconcilePlanLock,
  serializePlanLock,
} from "../../plan/lock.ts";
import type {
  Constant,
  ConstantId,
  ExportFieldId,
  ExportQueryId,
  FieldDef,
  FieldType,
  FieldUse,
  InputDef,
  InputId,
  InterfaceId,
  LabelExpr,
  LabelTarget,
  LineageId,
  NestedMember,
  PolicyDef,
  PolicyId,
  RefKind,
  RelationDef,
  RelationId,
  Scope,
  SiteId,
  TypeDef,
  TypeId,
  VerbId,
  WishSpec,
} from "../../plan/schema.ts";
import {
  canonicalKey,
  joinPolicies,
  lowerPolicy,
  PolicyError,
  type PolicyRole,
  type PolicySource,
  policySources,
  validatePolicyConstants,
} from "./policies.ts";
import {
  alternatives,
  arrayElement,
  authoredModules,
  bindingDeclaration,
  bindingName,
  brand,
  handlerEventSource,
  moduleIdentity,
  outputPolicyNode,
  properties,
  type Property,
  type SourceType,
  typeArguments,
} from "./source.ts";
import { childPath, fieldBrand, typeTables, unionCases } from "./types.ts";

/** A declaration error with its exact authored span. */
export type LowerDiagnostic = CheckDiagnostic;

/** Inputs to declaration lowering. */
export interface LowerDeclarationsOptions {
  readonly modules?: readonly ts.SourceFile[];
  readonly lineage: LineageId;
  readonly lock?: PlanLock;
  readonly updateLock?: boolean;
  readonly renames?: readonly LockRename[];
  readonly retire?: readonly LockRetirement[];
  /** Qualified paths of nested fields selected for columns by query lowering. */
  readonly indexedFields?: ReadonlySet<string>;
  /** Named effects whose IDs can appear in a stored vector type. */
  readonly effectByName?: ReadonlyMap<string, number>;
  /** Minimum interfaces supplied by composition lowering for typed references. */
  readonly interfaceByType?: ReadonlyMap<
    ts.Type,
    { readonly id: InterfaceId; readonly owner?: TypeId }
  >;
  /** Additional permanent sites discovered by later lowering stages. */
  readonly sites?: ReadonlyMap<string, ts.Node>;
  /** Reserves the input IDs that bind handlers to owned singleton fields. */
  readonly handlerState?: boolean;
  readonly linkReferences?: boolean;
}

/** The declared bindings used to build executable label derivations. */
export type DeclarationLabelTarget =
  | LabelTarget
  | {
    readonly variant: "Relation";
    readonly relation: RelationId;
    readonly role: PolicyRole;
  }
  | {
    readonly variant: "Field";
    readonly field: FieldUse;
    readonly role: PolicyRole;
  }
  | {
    readonly variant: "Input";
    readonly input: InputId;
    readonly role: PolicyRole;
  }
  | {
    readonly variant: "Output";
    readonly field: ExportFieldId;
    readonly role: PolicyRole;
  };

interface PatternDeclaration {
  readonly call: ts.CallExpression;
  readonly path: string;
  readonly name: string;
  readonly state: SourceType;
  readonly outputs: ReadonlyMap<string, "output" | "query" | "verb">;
}

interface FieldDeclaration extends Property {
  readonly path: string;
}

interface NestedDeclaration {
  readonly path: string;
  readonly source: SourceType;
  readonly members: readonly NestedMember[];
  readonly root: FieldDeclaration;
  readonly optional: boolean;
}

interface RowDeclaration {
  readonly path: string;
  readonly name: string;
  readonly source: SourceType;
  readonly scope: Scope;
  readonly fields: readonly FieldDeclaration[];
  readonly subject?: FieldDeclaration;
  readonly ownerPath?: string;
  readonly collection?: SourceType;
  readonly kept?: ts.VariableDeclaration;
  readonly storage: boolean;
}

/** The locked relation schema to complete when its query and key are known. */
export interface KeptDeclaration {
  readonly relation: RelationId;
  readonly row: Omit<RelationDef, "source">;
  readonly site: SiteId;
  readonly declaration: ts.VariableDeclaration;
}

/** Authored declarations and their executable identities for later passes. */
export interface DeclarationSymbols {
  readonly authoring: Symbols;
  readonly patternCall: ts.CallExpression | undefined;
  readonly stateType: ts.Type | undefined;
  readonly patterns: ReadonlyMap<string, PatternDeclaration>;
  readonly relationByName: ReadonlyMap<string, RelationId>;
  readonly relationBySymbol: ReadonlyMap<ts.Symbol, RelationId>;
  readonly relationByPath: ReadonlyMap<string, RelationId>;
  readonly rowByRelation: ReadonlyMap<RelationId, ts.Type>;
  readonly fieldByPath: ReadonlyMap<string, FieldUse>;
  readonly inputByName: ReadonlyMap<string, InputId>;
  readonly inputByPath: ReadonlyMap<string, InputId>;
  readonly handlerStateByPath: ReadonlyMap<string, InputId>;
  readonly policyById: ReadonlyMap<PolicyId, PolicyDef>;
  readonly exportFieldByPath: ReadonlyMap<string, ExportFieldId>;
  readonly exportQueryByPath: ReadonlyMap<string, ExportQueryId>;
  readonly verbByPath: ReadonlyMap<string, VerbId>;
  readonly handlerBySymbol: ReadonlyMap<ts.Symbol, VerbId>;
  readonly siteByPath: ReadonlyMap<string, SiteId>;
  readonly rowTypes: ReadonlyMap<RelationId, TypeId>;
  readonly rowFieldNames: ReadonlyMap<RelationId, ReadonlyMap<string, number>>;
  readonly contracts: ReturnType<typeof contracts>;
  readonly guards: ReadonlyMap<ts.CallExpression, number>;
  readonly selected?: ReadonlyMap<number, ReadonlyMap<string, string>>;
  readonly handlerCalls: ReadonlyMap<number, ts.CallExpression>;
  readonly keptByPath: ReadonlyMap<string, KeptDeclaration>;
}

/** The declaration sections and append-only interners shared with later passes. */
export interface LoweredDeclarations {
  readonly types: readonly TypeDef[];
  readonly constants: readonly Constant[];
  readonly relations: Map<RelationId, RelationDef>;
  readonly inputs: Map<InputId, InputDef>;
  /** Types and integrity requirements of exports that carry declared policy. */
  readonly outputFields: ReadonlyMap<ExportFieldId, FieldType>;
  readonly policies: Map<PolicyId, PolicyDef>;
  readonly labels: Map<DeclarationLabelTarget, LabelExpr>;
  readonly lock: PlanLock;
  readonly lockChanged: boolean;
  readonly symbols: DeclarationSymbols;
  readonly diagnostics: readonly LowerDiagnostic[];
  /** Interns a stored type; reports and throws on an unsupported type. */
  internType(type: ts.Type, location?: ts.Node, scope?: string): TypeId;
  /** Interns an already typed plan constant. */
  internConstant(value: Constant): ConstantId;
  /** Interns an executable type constructed by a later lowering pass. */
  internTypeDef(value: TypeDef): TypeId;
  /** Finds a named member of an authored structural record. */
  recordField(type: TypeId, name: string): number | undefined;
  /** Gives an event record a row layout distinct from stored and projected rows. */
  eventRow(record: TypeId): TypeId;

  /** Interns the event with the requirements at its declared paths. */
  eventType(call: ts.CallExpression, event: SourceType): TypeId;

  /** Whole-event requirements indexed by handler. */
  readonly callerRequirements: ReadonlyMap<VerbId, PolicyId>;
}

/** Lowers the authored pattern declarations against one lineage's lock. */
export function lowerDeclarations(
  program: ts.Program,
  options: LowerDeclarationsOptions,
): LoweredDeclarations {
  if (options.lineage.length !== 32) {
    throw new TypeError("Expected a 32-byte pattern lineage.");
  }
  if (
    !(program.getCompilerOptions().strictNullChecks ??
      program.getCompilerOptions().strict)
  ) {
    throw new TypeError(
      "Declaration lowering requires TypeScript strict null checking.",
    );
  }
  const authoring = new Symbols(program);
  const checker = authoring.checker;
  const modules = options.modules ?? authoredModules(program, checker);
  const diagnostics: LowerDiagnostic[] = [];
  const received = new Set<string>();
  const report: Report = (node, rule, message, rewrite) => {
    const entry = diagnostic(
      node.getSourceFile(),
      node.getStart(),
      node.getEnd(),
      rule,
      message,
      rewrite,
    );
    const key = canonicalKey(entry);
    if (!received.has(key)) {
      received.add(key);
      diagnostics.push(entry);
    }
  };
  const primaryFile = modules[0] ??
    program.getSourceFile(program.getRootFileNames()[0]) ??
    ts.createSourceFile("<pattern>", "", ts.ScriptTarget.Latest);
  const initial = options.lock ?? createPlanLock(options.lineage.toHex());
  const relations = new Map<RelationId, RelationDef>();
  const inputs = new Map<InputId, InputDef>();
  const outputFields = new Map<ExportFieldId, FieldType>();
  const policies = new Map<PolicyId, PolicyDef>();
  const labels = new Map<DeclarationLabelTarget, LabelExpr>();
  const patterns = new Map<string, PatternDeclaration>();
  const rows = new Map<string, RowDeclaration>();
  const nodeByPath = new Map<string, ts.Node>(options.sites);
  const relationByPath = new Map<string, RelationId>();
  const rowByRelation = new Map<RelationId, ts.Type>();
  const owners = new Map<string, string>();
  const fieldByPath = new Map<string, FieldUse>();
  const inputByPath = new Map<string, InputId>();
  const handlerStateByPath = new Map<string, InputId>();
  const exportFieldByPath = new Map<string, ExportFieldId>();
  const exportQueryByPath = new Map<string, ExportQueryId>();
  const verbByPath = new Map<string, VerbId>();
  const handlerBySymbol = new Map<ts.Symbol, VerbId>();
  const handlerCalls = new Map<number, ts.CallExpression>();
  const rowTypesByRelation = new Map<RelationId, TypeId>();
  const rowFieldNames = new Map<RelationId, ReadonlyMap<string, number>>();
  const siteByPath = new Map<string, SiteId>();
  const keptByPath = new Map<string, KeptDeclaration>();
  const relationAliases: [string, RelationId][] = [];
  const relationSymbols: [ts.Symbol, RelationId][] = [];
  const inputAliases: [string, InputId][] = [];
  const handlers = new Map<string, ts.Symbol>();
  const exports = new Map<
    string,
    { key: string; kind: "input" | "output" | "query" | "verb" }
  >();
  const stateFields = new Map<string, FieldDeclaration>();
  const outputShapes: FieldDeclaration[] = [];
  const policyOutputs = new Map<string, FieldDeclaration>();
  const keptCandidates = new Map<
    string,
    {
      declaration: ts.VariableDeclaration;
      parameter: ts.ParameterDeclaration | undefined;
    }
  >();
  const rowTypes = new Map<string, TypeId>();
  const rowPathsBySymbol = new Map<ts.Symbol, Set<string>>();
  const statementTargets = new Map<string, string>();
  const nestedByRow = new Map<string, Map<string, NestedDeclaration>>();
  const policySites = new Map<string, SourceType[]>();
  const writableTargets = new Map<string, string>();
  const eventTargets = new Map<string, string>();
  const rowCollections = new Set<string>();
  const discoveredFields = new Set<string>();
  const checkerSchema = new SchemaChecks(
    authoring,
    (node, rule, message, rewrite) => {
      if (
        ["LANG-9", "LANG-96", "LANG-97", "LANG-98", "LANG-83"].includes(rule)
      ) {
        report(node, rule, message, rewrite);
      }
    },
    new Set(modules),
  );
  let lock = initial;
  let lockChanged = false;

  const fail = (node: ts.Node, error: unknown, rule = "PLAN-61") =>
    report(
      error instanceof PolicyError ? error.node ?? node : node,
      rule,
      error instanceof Error ? error.message : String(error),
      "Use a resolved authoring type with a portable declaration.",
    );
  const at = <T>(node: ts.Node, run: () => T, rule?: string): T | undefined => {
    try {
      return run();
    } catch (error) {
      fail(node, error, rule);
    }
  };
  const patternOrder = () =>
    [...patterns.values()].sort((a, b) => utf8Compare(a.path, b.path));

  const eventPaths = new Map<ts.CallExpression, string>();
  const callerRequirements = new Map<VerbId, PolicyId>();
  const eventRows = new Map<TypeId, TypeId>();
  const embeddings = new Set<string>();
  const findRequests = (node: ts.Node): void => {
    if (
      ts.isCallExpression(node) && authoring.callName(node) === "embed" &&
      node.arguments.length === 1
    ) {
      const request = checker.getTypeAtLocation(node.arguments[0]);
      const field = request.getProperty("sink");
      const sink = field && checker.getTypeOfSymbol(field);
      if (sink?.isStringLiteral()) embeddings.add(sink.value);
    }
    ts.forEachChild(node, findRequests);
  };
  for (const file of modules) findRequests(file);
  const tables = typeTables({
    embeddings,
    symbols: authoring,
    effectByName: options.effectByName ?? new Map(),
    reference,
    fieldType(source, path, optional) {
      return {
        ty: lowerType(source, path, false),
        optional,
        requiresIntegrity: policyAt(path, "requirement"),
      };
    },
  });
  const interfaces = contracts(
    authoring,
    (type, node) => lowerType({ type, node }, "<interface>"),
    eventRow,
    tables.types,
    tables.addType,
  );
  const guards = new Map<ts.CallExpression, number>();
  const guardTypes = new Map<ts.CallExpression, string>();
  const sortedRows = () =>
    [...rows.values()].sort((a, b) => utf8Compare(a.path, b.path));

  discover();
  if (!diagnostics.length) {
    let next: PlanLock | undefined;
    try {
      next = assignLock();
    } catch (error) {
      const first = error instanceof PlanLockChangeError
        ? error.diff.added[0]?.name ?? error.diff.renamed[0]?.to
        : error instanceof PlanLockAmbiguityError
        ? error.added[0]
        : undefined;
      fail(
        (first && nodeByPath.get(first)) || patternOrder()[0]?.call ||
          primaryFile,
        error,
        "PLAN-11",
      );
    }
    if (next) {
      lock = next;
      lockChanged = !options.lock ||
        serializePlanLock(initial) !== serializePlanLock(lock);
      emit();
    }
  }
  if (diagnostics.length) {
    lock = initial;
    lockChanged = false;
    for (
      const table of [
        relations,
        inputs,
        outputFields,
        policies,
        labels,
        relationByPath,
        rowByRelation,
        fieldByPath,
        inputByPath,
        handlerStateByPath,
        exportFieldByPath,
        exportQueryByPath,
        verbByPath,
        handlerBySymbol,
        handlerCalls,
        rowTypesByRelation,
        rowFieldNames,
        siteByPath,
        keptByPath,
      ]
    ) table.clear();
    tables.types.length = 0;
    tables.constants.length = 0;
    relationAliases.length = 0;
    relationSymbols.length = 0;
    inputAliases.length = 0;
  }
  diagnostics.sort((a, b) =>
    utf8Compare(a.file, b.file) || a.start.offset - b.start.offset ||
    a.end.offset - b.end.offset || utf8Compare(a.rule, b.rule) ||
    utf8Compare(a.message, b.message)
  );
  const primary =
    patternOrder().find(({ call }) => call.getSourceFile() === primaryFile) ??
      patternOrder()[0];
  return {
    types: tables.types,
    constants: tables.constants,
    inputs,
    outputFields,
    relations,
    policies,
    labels,
    lock,
    lockChanged,
    diagnostics,
    symbols: {
      authoring,
      contracts: interfaces,
      guards,
      patternCall: primary?.call,
      stateType: primary?.state.type,
      patterns,
      relationByName: uniqueNames(relationAliases),
      relationBySymbol: uniqueNames(relationSymbols),
      relationByPath,
      rowByRelation,
      fieldByPath,
      inputByName: uniqueNames(inputAliases),
      inputByPath,
      handlerStateByPath,
      policyById: policies,
      exportFieldByPath,
      exportQueryByPath,
      verbByPath,
      handlerBySymbol,
      handlerCalls,
      rowTypes: rowTypesByRelation,
      rowFieldNames,
      siteByPath,
      keptByPath,
    },
    internTypeDef: tables.addType,
    recordField: (type, name) => tables.recordFields.get(type)?.get(name),
    callerRequirements,
    eventType(call, event) {
      return lowerType(event, eventPaths.get(call)!);
    },
    eventRow,
    internType(
      type,
      location = type.aliasSymbol?.declarations?.[0] ??
        type.getSymbol()?.declarations?.[0] ?? primary?.call ?? primaryFile,
      scope = "<type>",
    ) {
      if (diagnostics.length) {
        throw new Error("Declaration lowering has errors.");
      }
      try {
        return lowerType({ type, node: location }, scope);
      } catch (error) {
        fail(location, error);
        throw error;
      }
    },
    internConstant(value) {
      if (diagnostics.length) {
        throw new Error("Declaration lowering has errors.");
      }
      return tables.addConstant(value);
    },
  };

  /** Preserves the event field names when converting its record to a row. */
  function eventRow(record: TypeId): TypeId {
    const prior = eventRows.get(record);
    if (prior !== undefined) return prior;
    const type = tables.types[record];
    if (type.variant !== "Record") {
      throw new TypeError("An event requires a record type.");
    }
    const row = tables.types.push({ variant: "Row", fields: type.fields }) -
      1;
    tables.recordFields.set(row, tables.recordFields.get(record)!);
    eventRows.set(record, row);
    return row;
  }

  /** Gathers stable paths before reconciling the lock. */
  function discover(): void {
    const calls: ts.CallExpression[] = [];
    for (const file of modules) {
      walk(file, (node) => {
        if (!ts.isCallExpression(node)) return;
        const kind = authoring.callName(node);
        if (kind === "hasIntegrity" && node.typeArguments?.length) {
          const type = node.typeArguments[0];
          guardTypes.set(
            node,
            modulePath(file) + "/integrity:" +
              checker.typeToString(checker.getTypeFromTypeNode(type)),
          );
        }
        if (kind !== "pattern" && kind !== "handler") return;
        checkerSchema.boundary(node, kind);
        if (kind === "pattern") {
          calls.push(node);
          return;
        }
        const name = bindingName(node);
        if (!name) return;
        const declaration = bindingDeclaration(node);
        const symbol = declaration && ts.isVariableDeclaration(declaration) &&
          symbolAt(checker, declaration.name);
        if (symbol) {
          const key = modulePath(file) + "#" + name;
          handlers.set(key, symbol);
          eventPaths.set(node, key + "/event");
          nodeByPath.set(key, node);
        }
      });
    }
    calls.sort((a, b) =>
      utf8Compare(
        modulePath(a.getSourceFile()) + "#" + bindingName(a),
        modulePath(b.getSourceFile()) + "#" + bindingName(b),
      )
    );
    for (const call of calls) at(call, () => discoverPattern(call));
    for (const row of sortedRows()) {
      registerNestedCollections(row);
    }
    for (const [path, { declaration, parameter }] of keptCandidates) {
      at(
        declaration.type!,
        () => discoverKept(path, declaration, parameter),
        "LANG-83",
      );
    }
    for (const row of sortedRows()) {
      if (row.subject) {
        const subject = row.subject;
        at(subject.node, () => resolveStatementSubject(row, subject));
      }
    }
    for (const row of sortedRows()) {
      discoverRowFields(row);
    }
    for (const [call, path] of eventPaths) {
      const event = handlerEventSource(checker, call);
      if (
        !event ||
        event.type.flags & (ts.TypeFlags.Void | ts.TypeFlags.Undefined)
      ) continue;
      at(event.node, () => discoverEvent(event, path), "LANG-27");
    }
    for (const output of outputShapes) {
      at(output.node, () => checkOutputArrays(output, output.path));
    }
    for (const field of stateFields.values()) {
      if (
        !discoveredFields.has(field.path) && !rowCollections.has(field.path)
      ) {
        at(field.node, () => collectPolicy(field, field.path), "LANG-27");
      }
    }
    for (const path of options.indexedFields ?? []) {
      if (
        !stateFields.has(path) &&
        !sortedRows().some((row) =>
          row.fields.some((field) => field.path === path) ||
          nestedByRow.get(row.path)?.has(path)
        )
      ) fail(primaryFile, new Error(`Unresolved indexed field \`${path}\`.`));
    }
    if (!calls.length) {
      report(
        primaryFile,
        "PLAN-61",
        "No authoring `pattern` declaration resolves in the supplied modules.",
        "Declare a pattern using `pattern` from `@commonfabric/pattern-language`.",
      );
    }
  }

  /** Registers collections owned by rows before resolving reference targets. */
  function registerNestedCollections(
    row: RowDeclaration,
    active: ReadonlySet<ts.Type> = new Set(),
  ): void {
    for (const field of row.fields) {
      const type = checker.getNonNullableType(field.type);
      if (active.has(type) || owners.has(field.path) || membersType(field)) {
        continue;
      }
      const element = collectionElement(type);
      if (!element) continue;
      at(field.node, () => {
        const seen = new Set(active).add(type);
        for (
          const nested of addCollection(
            field.path,
            field.name,
            field,
            element,
            scopeOf(field),
          )
        ) registerNestedCollections(nested, seen);
      });
    }
  }

  /** Discovers each row field against its own layout. */
  function discoverRowFields(row: RowDeclaration): void {
    for (const field of row.fields) {
      if (discoveredFields.has(field.path)) continue;
      discoveredFields.add(field.path);
      at(field.node, () => discoverField(field, field.path, row, field, {}));
    }
  }

  /** Inventories one pattern's state, exported names, and kept declarations. */
  function discoverPattern(call: ts.CallExpression): void {
    const name = bindingName(call);
    if (!name) {
      throw new Error("A pattern declaration requires a stable binding name.");
    }
    const path = modulePath(call.getSourceFile()) + "#" + name;
    if (patterns.has(path)) {
      throw new Error(`Ambiguous pattern declaration \`${path}\`.`);
    }
    const body = call.arguments[0] && bodyOf(checker, call.arguments[0]);
    const stateArgument = call.typeArguments?.[0];
    const binding = signatureTypeBindings(
      checker,
      checker.getResolvedSignature(call),
      new Map(),
    );
    const resolvedInput = [...binding.values()][0];
    const parameter = body?.parameters[0];
    const annotated = parameter && checker.getTypeAtLocation(parameter);
    const stateType = stateArgument
      ? checker.getTypeFromTypeNode(stateArgument)
      : (annotated && authoring.isType(annotated, "PatternState")
        ? typeArguments(annotated, checker)[0]
        : undefined) ??
        resolvedInput;
    if (
      !stateType ||
      !(stateType.flags & ts.TypeFlags.Object) && !stateType.isIntersection()
    ) {
      throw new Error("The pattern input must resolve to a declared record.");
    }
    if (!body) {
      throw new Error("The pattern body must resolve to an authored function.");
    }
    const state = {
      type: stateType,
      node: stateArgument ?? parameter?.type ?? parameter ?? call,
    };
    const outputs = new Map<string, "output" | "query" | "verb">();
    const outputBranches = new Map<string, FieldDeclaration[]>();
    let branchCount = 0;
    const addOutputs = (source: SourceType) => {
      branchCount++;
      for (const field of properties(source, authoring)) {
        const kind = brand(field.type, "verb", authoring)
          ? "verb"
          : field.type.getCallSignatures().length &&
              !authoring.isType(field.type, "PatternRef")
          ? "query"
          : "output";
        if (outputs.has(field.name) && outputs.get(field.name) !== kind) {
          fail(
            field.node,
            new Error(
              `Export \`${field.name}\` has conflicting declaration kinds.`,
            ),
          );
          continue;
        }
        outputs.set(field.name, kind);
        const key = childPath(path, field.name);
        exports.set(`${kind}:${key}`, { key, kind });
        nodeByPath.set(`${kind}:${key}`, field.node);
        if (kind === "output") {
          const record = checker.getNonNullableType(field.type);
          if (
            record.flags & ts.TypeFlags.Object && !arrayElement(record, checker)
          ) {
            for (
              const member of properties(
                { type: record, node: field.node },
                authoring,
              )
            ) {
              if (!brand(member.type, "verb", authoring)) continue;
              const nested = childPath(path, field.name + "." + member.name);
              exports.set("verb:" + nested, { key: nested, kind: "verb" });
              nodeByPath.set("verb:" + nested, member.node);
            }
          }
          const branches = outputBranches.get(key) ?? [];
          branches.push({
            ...field,
            node: outputPolicyNode(checker, field.node),
            path: childPath(`${path}/output`, field.name),
          });
          outputBranches.set(key, branches);
        }
      }
    };
    const explicitOutput = call.typeArguments?.[1] ?? body.type;
    const signature = checker.getSignatureFromDeclaration(body);
    const resolvedOutput = explicitOutput
      ? checker.getTypeFromTypeNode(explicitOutput)
      : signature && checker.getReturnTypeOfSignature(signature);
    if (explicitOutput) {
      for (
        const type of alternatives(checker.getTypeFromTypeNode(explicitOutput))
      ) {
        addOutputs({ type, node: explicitOutput });
      }
    } else {
      forEachReturnExpression(body, (expression) => {
        const type = checker.getTypeAtLocation(expression);
        for (const part of alternatives(type)) {
          addOutputs({ type: part, node: expression });
        }
      });
    }
    for (const [key, branches] of outputBranches) {
      const [field] = branches;
      for (const branch of branches) {
        at(branch.node, () => collectPolicy(branch, branch.path), "LANG-27");
        outputShapes.push(branch);
      }
      if (!policySites.has(field.path)) continue;
      const common = resolvedOutput?.getProperty(field.name);
      if (!common && branches.some(({ type }) => type !== field.type)) {
        fail(
          field.node,
          new Error(
            `Output \`${field.name}\` needs a shared type across the branches that declare it.`,
          ),
        );
        continue;
      }
      policyOutputs.set(key, {
        ...field,
        type: common ? checker.getTypeOfSymbol(common) : field.type,
        optional: branches.length < branchCount ||
          branches.some(({ optional }) => optional),
      });
    }
    patterns.set(path, { call, path, name, state, outputs });
    const singletons = new Map<string, FieldDeclaration[]>();
    for (const property of properties(state, authoring)) {
      const key = childPath(path, property.name);
      const field = { ...property, path: key };
      stateFields.set(key, field);
      exports.set(`input:${key}`, { key, kind: "input" });
      nodeByPath.set(`input:${key}`, field.node);
      at(field.node, () => {
        if (membersType(field)) return;
        const element = collectionElement(field.type);
        const scope = scopeOf(field);
        if (element) {
          addCollection(key, field.name, field, element, scope);
        } else if (
          !checker.getNonNullableType(field.type).getCallSignatures().length ||
          brand(checker.getNonNullableType(field.type), "verb", authoring)
        ) {
          const singleton = `${path}/${scope.variant}`;
          const fields = singletons.get(singleton) ?? [];
          fields.push(field);
          singletons.set(singleton, fields);
        }
      });
    }
    for (const [key, fields] of singletons) {
      const scope = scopeOf(fields[0]);
      addRow({
        path: key,
        name: scope.variant,
        source: state,
        fields,
        scope,
        storage: true,
      });
    }
    walk(body.body, (node) => {
      if (!ts.isVariableDeclaration(node) || !node.type || !isKept(node.type)) {
        return;
      }
      if (!ts.isIdentifier(node.name) || !constInitializer(node)) {
        fail(
          node.type,
          new Error(
            "Kept requires a named constant initialized with a derived collection.",
          ),
          "LANG-83",
        );
        return;
      }
      const key = `${path}/kept:${node.name.text}`;
      if (keptCandidates.has(key)) {
        fail(
          node.name,
          new Error(`Ambiguous kept declaration \`${key}\`.`),
          "LANG-83",
        );
        return;
      }
      keptCandidates.set(key, {
        declaration: node,
        parameter: body.parameters[0],
      });
    });
  }

  /** Classifies a kept declaration after its pattern's stored fields are known. */
  function discoverKept(
    path: string,
    declaration: ts.VariableDeclaration,
    parameter: ts.ParameterDeclaration | undefined,
  ): void {
    const node = declaration.type!;
    const type = checker.getTypeFromTypeNode(node);
    const element = arrayElement(type, checker);
    if (
      !element ||
      !(element.flags & ts.TypeFlags.Object) && !element.isUnionOrIntersection()
    ) {
      throw new Error("Kept requires a derived collection of records.");
    }
    const pattern = path.slice(0, path.lastIndexOf("/kept:"));
    const origin = statePath(declaration.initializer!, parameter, pattern);
    if (
      origin && (rowCollections.has(origin) ||
        stateFields.has(origin) && arrayElement(
            checker.getNonNullableType(stateFields.get(origin)!.type),
            checker,
          ))
    ) {
      throw new Error(
        "Kept cannot be used on a stored collection or collection input.",
      );
    }
    const name = (declaration.name as ts.Identifier).text;
    addCollection(
      path,
      name,
      { type, node },
      element,
      { variant: "PerSpace" },
      declaration,
    );
    nodeByPath.set(path, declaration);
  }

  /** Follows direct property reads and aliases back to the pattern's input. */
  function statePath(
    node: ts.Expression,
    parameter: ts.ParameterDeclaration | undefined,
    pattern: string,
    seen = new Set<ts.Node>(),
  ): string | undefined {
    const value = unwrap(node);
    if (
      ts.isPropertyAccessExpression(value) ||
      ts.isElementAccessExpression(value)
    ) {
      const base = statePath(value.expression, parameter, pattern, seen);
      const name = memberKey(value, checker);
      return base !== undefined && name !== undefined
        ? childPath(base, name)
        : undefined;
    }
    if (!ts.isIdentifier(value)) return undefined;
    const declaration = symbolAt(checker, value)?.valueDeclaration;
    const pathOfBinding = (
      binding: ts.Declaration | undefined,
    ): string | undefined => {
      if (!binding || seen.has(binding)) return undefined;
      seen.add(binding);
      if (binding === parameter) return pattern;
      if (
        ts.isBindingElement(binding) &&
        ts.isObjectBindingPattern(binding.parent) && !binding.dotDotDotToken
      ) {
        const name = binding.propertyName ?? binding.name;
        if (!ts.isIdentifier(name) && !ts.isStringLiteral(name)) {
          return undefined;
        }
        const base = pathOfBinding(binding.parent.parent);
        return base === undefined ? undefined : childPath(base, name.text);
      }
      const initializer = constInitializer(binding);
      return initializer && statePath(initializer, parameter, pattern, seen);
    };
    return pathOfBinding(declaration);
  }

  function modulePath(file: ts.SourceFile): string {
    return moduleIdentity(primaryFile, file);
  }

  function wishOf(source: SourceType): WishSpec | undefined {
    const payload = fieldBrand(source, "wish", authoring);
    if (!payload) return;
    const read = (key: string) => {
      const prop = payload.getProperty(key);
      return prop && checker.getTypeOfSymbol(prop);
    };
    const from = read("0");
    const name = read("1");
    if (
      !from?.isStringLiteral() || !["home", "space"].includes(from.value) ||
      !name?.isStringLiteral()
    ) throw new Error("Wish requires a literal source and export name.");
    if (from.value === "home" && fieldBrand(source, "scope", authoring)) {
      throw new Error("A home wish takes no scope.");
    }
    return {
      source: { variant: from.value === "home" ? "Home" : "Space" },
      name: name.value,
    };
  }

  function scopeOf(source: SourceType): Scope {
    if (wishOf(source)?.source.variant === "Home") {
      return { variant: "PerUser" };
    }
    const type = fieldBrand(source, "scope", authoring);
    if (!type) return { variant: "PerSpace" };
    if (type.isStringLiteral()) {
      switch (type.value) {
        case "space":
          return { variant: "PerSpace" };
        case "user":
          return { variant: "PerUser" };
        case "session":
          return { variant: "PerSession" };
      }
    }
    throw new Error(
      "The field's scope must resolve to PerSpace, PerUser, or PerSession.",
    );
  }

  /** Resolves aliases of the erased Kept declaration. */
  function isKept(node: ts.TypeNode, active = new Set<ts.Symbol>()): boolean {
    if (ts.isParenthesizedTypeNode(node)) return isKept(node.type, active);
    if (!ts.isTypeReferenceNode(node)) return false;
    const symbol = symbolAt(checker, node.typeName);
    if (authoring.isNamed(symbol, "Kept")) return true;
    if (!symbol || active.has(symbol)) return false;
    const alias = symbol.declarations?.find(ts.isTypeAliasDeclaration);
    return !!alias && isKept(alias.type, new Set(active).add(symbol));
  }

  /** Finds a row declaration in a type without treating a nested record as one. */
  function namesOf(type: ts.Type): ts.Symbol[] {
    const names = [type.aliasSymbol, type.getSymbol()].filter((
      symbol,
    ): symbol is ts.Symbol =>
      !!symbol?.declarations?.some((decl) =>
        !authoring.isAuthoringDeclaration(decl) &&
        (ts.isInterfaceDeclaration(decl) || ts.isTypeAliasDeclaration(decl))
      )
    );
    if (type.isUnionOrIntersection()) {
      for (const name of type.types.flatMap(namesOf)) names.push(name);
    }
    return [...new Set(names)];
  }

  function collectionElement(type: ts.Type): ts.Type | undefined {
    if (compositionKind(type)) return undefined;
    for (const part of alternatives(type)) {
      const item = arrayElement(part, checker);
      if (
        item && alternatives(item).every((entry) =>
          (entry.flags & ts.TypeFlags.Object || entry.isIntersection()) &&
          !terminal(entry)
        ) && (namesOf(item).length || authoring.isType(item, "Statement") ||
          authoring.isType(part, "Collection"))
      ) {
        return item;
      }
    }
  }

  /** Declares the fields of a collection, including the row shape of a tagged union. */
  function rowFields(source: SourceType, path: string): FieldDeclaration[] {
    const resolved = {
      ...source,
      type: checker.getNonNullableType(source.type),
    };
    const branches = alternatives(resolved.type);
    if (branches.length === 1) {
      return properties(resolved, authoring).map((property) => ({
        ...property,
        path: childPath(path, property.name),
      }));
    }
    const ordered = unionCases(branches, resolved, authoring);
    const sets = ordered.map(({ type }) =>
      properties({ ...resolved, type }, authoring)
    );
    const names = [
      ...new Set(sets.flatMap((fields) => fields.map((field) => field.name))),
    ].sort(utf8Compare);
    return names.map((name) => {
      const members = sets.flatMap((fields) =>
        fields.filter((field) => field.name === name)
      );
      const [field] = members;
      const common = resolved.type.getProperty(name);
      if (
        !common &&
        members.some((other) =>
          !checker.isTypeAssignableTo(field.type, other.type) ||
          !checker.isTypeAssignableTo(other.type, field.type)
        )
      ) {
        throw new Error(
          `Row field \`${name}\` needs a shared type across the cases that declare it. Put the alternatives in a tagged value field.`,
        );
      }
      return {
        ...field,
        type: common ? checker.getTypeOfSymbol(common) : field.type,
        optional: members.length !== sets.length ||
          members.some((field) => field.optional),
        path: childPath(path, name),
      };
    });
  }

  /** Adds a relation and records the symbols whose references can use its row. */
  function addRow(row: RowDeclaration, bindSymbol = false): void {
    if (rows.has(row.path)) {
      throw new Error(`Ambiguous relation declaration \`${row.path}\`.`);
    }
    rows.set(row.path, row);
    nodeByPath.set(row.path, row.source.node);
    for (const field of row.fields) nodeByPath.set(field.path, field.node);
    if (bindSymbol) {
      for (const symbol of namesOf(row.source.type)) {
        const paths = rowPathsBySymbol.get(symbol) ?? new Set();
        paths.add(row.path);
        rowPathsBySymbol.set(symbol, paths);
      }
    }
  }

  function addCollection(
    path: string,
    name: string,
    source: SourceType,
    element: ts.Type,
    scope: Scope,
    kept?: ts.VariableDeclaration,
  ): readonly RowDeclaration[] {
    const row = { ...source, type: element };
    const fields = rowFields(row, path);
    const statement = authoring.isType(element, "Statement");
    const candidates = statement
      ? fields.filter((field) =>
        field.name !== "issuer" && !field.optional &&
        namesOf(field.type).length &&
        !!(field.type.flags & ts.TypeFlags.Object ||
          field.type.isIntersection()) &&
        !arrayElement(field.type, checker)
      )
      : [];
    const subject = candidates.length === 1
      ? candidates[0]
      : candidates.find((field) => field.name === "subject");
    if (statement && !subject) {
      throw new Error(
        "Statement requires one unambiguous row reference as its subject.",
      );
    }
    const scoped = new Map<Scope["variant"], FieldDeclaration[]>();
    const core: FieldDeclaration[] = [];
    for (const field of fields) {
      const scopeBrand = fieldBrand(field, "scope", authoring);
      const fieldScope = scopeBrand ? scopeOf(field) : scope;
      if (fieldScope.variant === scope.variant) {
        core.push(field);
      } else {
        if (field === subject || statement && field.name === "issuer") {
          throw new Error(
            "A statement's subject and issuer must share the statement's scope.",
          );
        }
        const fields = scoped.get(fieldScope.variant) ?? [];
        fields.push(field);
        scoped.set(fieldScope.variant, fields);
      }
    }
    const collection = {
      path,
      name,
      source: row,
      fields: core,
      scope,
      subject,
      collection: source,
      kept,
      storage: true,
    };
    addRow(collection, !kept);
    const registered: RowDeclaration[] = [collection];
    for (const [variant, fields] of scoped) {
      if (kept) {
        throw new Error(
          "A kept row cannot declare separate writable scope state.",
        );
      }
      const key = `${path}/${variant}`;
      const owner = {
        ...fields[0],
        ...row,
        name: "@owner",
        path: childPath(key, "@owner"),
        optional: false,
      };
      owners.set(owner.path, path);
      const scopedRow: RowDeclaration = {
        path: key,
        name: key,
        source: row,
        fields: [owner, ...fields],
        scope: { variant },
        ownerPath: owner.path,
        storage: true,
      };
      addRow(scopedRow);
      registered.push(scopedRow);
    }
    rowCollections.add(path);
    at(source.node, () => collectPolicy(source, path), "LANG-27");
    return registered;
  }

  /** Binds the subject to the real relation when the pattern owns its rows. */
  function resolveStatementSubject(
    row: RowDeclaration,
    subject: FieldDeclaration,
  ): void {
    const target = rowPath(subject.type, subject.path, true);
    if (target) {
      statementTargets.set(subject.path, target);
      return;
    }
    // A statement can refer to a row supplied from outside the pattern.
    const path = `${subject.path}/row`;
    const external = {
      path,
      name: path,
      source: subject,
      fields: rowFields(subject, path),
      scope: row.scope,
      storage: true,
    };
    addRow(external, true);
    statementTargets.set(subject.path, path);
  }

  /** Records every authored policy declaration for the same plan path. */
  function collectPolicy(source: SourceType, path: string): void {
    if (policySources(source.type, authoring).length) {
      validatePolicyConstants(source.node, authoring);
      const sites = policySites.get(path) ?? [];
      if (
        !sites.some(({ type, node }) =>
          type === source.type && node === source.node
        )
      ) {
        sites.push(source);
        policySites.set(path, sites);
      }
    }
  }

  /** Rejects policies on individual array elements in a packed value. */
  function checkArrayPolicy(source: SourceType, path: string): void {
    if (
      policySources(source.type, authoring).length ||
      options.indexedFields?.has(path)
    ) {
      throw new PolicyError(
        `Nested field \`${path}\` crosses an array boundary that the plan cannot represent.`,
        source.node,
      );
    }
  }

  /** Keeps integrity requirements on event records and refuses unsupported roles. */
  function discoverEvent(
    source: SourceType,
    path: string,
    active = new Set<ts.Type>(),
  ): void {
    const type = checker.getNonNullableType(source.type);
    if (active.has(type)) return;
    if (
      policySources(source.type, authoring).some(({ role }) =>
        role !== "requirement"
      )
    ) {
      throw new PolicyError(
        "Only integrity requirements are portable on a handler event.",
        source.node,
      );
    }
    collectPolicy(source, path);
    if (terminal(type) || rowPath(type, path)) return;
    const seen = new Set(active).add(type);
    if (type.isUnion() || arrayElement(type, checker)) {
      checkOutputArrays(source, path, true);
      return;
    }
    for (const field of properties({ ...source, type }, authoring)) {
      discoverEvent(field, childPath(path, field.name), seen);
    }
  }

  /** Walks output value shapes, which have no stored row layout to discover. */
  function checkOutputArrays(
    source: SourceType,
    path: string,
    insideArray = false,
    active: ReadonlySet<ts.Type> = new Set(),
  ): void {
    const type = checker.getNonNullableType(source.type);
    if (active.has(type)) return;
    if (insideArray) checkArrayPolicy(source, path);
    const seen = new Set(active).add(type);
    if (type.isUnion()) {
      for (const part of type.types) {
        checkOutputArrays({ ...source, type: part }, path, insideArray, seen);
      }
      return;
    }
    if (
      terminal(type) || compositionKind(type) || membersType(source) ||
      type.getCallSignatures().length || authoring.isType(type, "Writable") ||
      rowPath(type, path)
    ) return;
    const item = arrayElement(type, checker);
    if (item) {
      checkOutputArrays({ ...source, type: item }, `${path}[]`, true, seen);
      return;
    }
    for (const field of properties({ ...source, type }, authoring)) {
      checkOutputArrays(field, childPath(path, field.name), insideArray, seen);
    }
  }

  /** Inspects field boundaries, collecting nested columns and reference targets. */
  function discoverField(
    source: SourceType,
    path: string,
    row: RowDeclaration,
    root: FieldDeclaration,
    context: {
      readonly members?: readonly NestedMember[];
      readonly optional?: boolean;
      readonly active?: ReadonlySet<ts.Type>;
      readonly insideArray?: boolean;
    },
  ): void {
    const {
      members = [],
      optional = root.optional,
      active = new Set<ts.Type>(),
      insideArray,
    } = context;
    if (active.has(source.type) || owners.has(path)) return;
    if (!stateFields.has(path) && wishOf(source)) {
      throw new Error("Wish belongs on an input field.");
    }
    if (members.length && fieldBrand(source, "scope", authoring)) {
      throw new Error(
        "A packed nested field cannot introduce a separate scope. Declare the field directly on the row.",
      );
    }
    const seen = new Set(active).add(source.type);
    at(source.node, () => {
      if (insideArray) checkArrayPolicy(source, path);
      collectPolicy(source, path);
    }, insideArray ? "PLAN-61" : "LANG-27");
    if (
      !insideArray &&
      members.length &&
      (policySites.has(path) || options.indexedFields?.has(path))
    ) {
      const nested = nestedByRow.get(row.path) ?? new Map();
      nested.set(path, { path, source, members, root, optional });
      nestedByRow.set(row.path, nested);
    }
    if (row.subject?.path === path) return;
    const type = checker.getNonNullableType(source.type);
    if (type.flags & ts.TypeFlags.Never) return;
    if (authoring.isType(type, "Writable")) {
      const value = type.getProperty("get") &&
        checker.getTypeOfSymbol(type.getProperty("get")!)
          .getCallSignatures()[0];
      if (!value) throw new Error("Writable requires a resolved value type.");
      const key = `${path}/target`;
      const field = {
        ...root,
        path: childPath(key, "value"),
        name: "value",
        type: checker.getReturnTypeOfSignature(value),
        optional: false,
      };
      addRow({
        path: key,
        name: key,
        source,
        fields: [field],
        scope: scopeOf(source),
        storage: false,
      });
      writableTargets.set(path, key);
      discoverField(field, field.path, row, root, {
        optional: false,
        active: seen,
        insideArray,
      });
      return;
    }
    if (brand(type, "verb", authoring)) {
      const signature = type.getCallSignatures()[0];
      const parameter = signature?.parameters[0];
      if (!parameter) throw new Error("Verb must have a resolved event type.");
      const event = { ...source, type: checker.getTypeOfSymbol(parameter) };
      const key = `${path}/event`;
      const fields = event.type.flags & ts.TypeFlags.Void
        ? []
        : rowFields(event, key);
      addRow({
        path: key,
        name: key,
        source: event,
        fields,
        scope: { variant: "PerSpace" },
        storage: false,
      });
      eventTargets.set(path, key);
      for (const field of fields) {
        discoverField(field, field.path, row, root, {
          optional: field.optional,
          active: seen,
          insideArray,
        });
      }
      return;
    }
    if (
      compositionKind(type) || membersType(source) || rowPath(type, path) ||
      rowCollections.has(path) || terminal(type)
    ) {
      return;
    }
    const item = arrayElement(type, checker);
    if (item) {
      discoverField(
        { ...source, type: item },
        `${path}[]`,
        row,
        root,
        { active: seen, insideArray: true },
      );
      return;
    }
    if (type.isUnion()) {
      if (
        type.types.every((part) =>
          part.flags &
            (ts.TypeFlags.BooleanLike | ts.TypeFlags.StringLiteral) ||
          part.isIntersection() && part.types.some((value) =>
              value.flags &
              (ts.TypeFlags.BooleanLike | ts.TypeFlags.StringLiteral)
            )
        )
      ) return;
      unionCases(type.types, { ...source, type }, authoring).forEach(
        (entry, tag) => {
          discoverField(
            entry,
            `${path}[${entry.key}]`,
            row,
            root,
            {
              members: [...members, { variant: "UnionCase", tag }],
              optional: true,
              active: seen,
              insideArray,
            },
          );
        },
      );
      return;
    }
    if (type.getCallSignatures().length) return;
    properties({ ...source, type }, authoring).forEach((field, slot) =>
      discoverField(
        field,
        childPath(path, field.name),
        row,
        root,
        {
          members: [...members, { variant: "RecordField", slot }],
          optional: optional || field.optional,
          active: seen,
          insideArray,
        },
      )
    );
  }

  function terminal(type: ts.Type): boolean {
    const parts = type.isIntersection() ? type.types : [type];
    return parts.some((part) =>
      !!(part.flags &
        (ts.TypeFlags.StringLike | ts.TypeFlags.NumberLike |
          ts.TypeFlags.BigIntLike |
          ts.TypeFlags.BooleanLike | ts.TypeFlags.Void | ts.TypeFlags.Never)) ||
      part.getSymbol()?.name === "Uint8Array" &&
        authoring.librarySymbol(part.getSymbol()) ||
      ["Principal", "Vector", "Opaque", "Time", "Date", "Decimal", "Int"].some((
        name,
      ) => authoring.isType(part, name))
    );
  }

  /** Matches a row reference in its pattern, or a unique row shared by modules. */
  function rowPath(
    type: ts.Type,
    path: string,
    statement = false,
  ): string | undefined {
    const names = namesOf(type);
    const matches = new Set(
      names.flatMap((name) => [...rowPathsBySymbol.get(name) ?? []]),
    );
    if (!statement && matches.has(path)) return path;
    const stored = [...matches].filter((candidate) =>
      rows.get(candidate)?.storage
    );
    const candidates = stored.length ? stored : [...matches];
    const pattern = [...patterns.keys()].find((key) =>
      path.startsWith(key + ".") || path.startsWith(key + "/")
    );
    const local = candidates.filter((candidate) =>
      pattern &&
      (candidate.startsWith(pattern + ".") ||
        candidate.startsWith(pattern + "/"))
    );
    const paths = local.length ? local : candidates;
    if (statement && paths.length) {
      const generic = type.aliasSymbol ?? type.getSymbol();
      const argumentsOfSubject = typeArguments(type, checker);
      const compatible = (left: ts.Type, right: ts.Type) =>
        checker.isTypeAssignableTo(left, right) &&
        checker.isTypeAssignableTo(right, left);
      const sameShape = paths.filter((candidate) => {
        const row = rows.get(candidate)!.source.type;
        if (!compatible(type, row)) return false;
        if (!generic || generic !== (row.aliasSymbol ?? row.getSymbol())) {
          return true;
        }
        const argumentsOfRow = typeArguments(row, checker);
        return argumentsOfSubject.length === argumentsOfRow.length &&
          argumentsOfSubject.every((argument, index) =>
            compatible(argument, argumentsOfRow[index])
          );
      });
      if (!sameShape.length) {
        throw new Error(
          `No compatible relation for statement subject \`${
            checker.typeToString(type)
          }\` among ${paths.toSorted(utf8Compare).join(", ")}.`,
        );
      }
      const exact = sameShape.filter((candidate) =>
        rows.get(candidate)?.source.type === type
      );
      const matching = exact.length ? exact : sameShape;
      if (matching.length === 1) return matching[0];
      throw new Error(
        `Ambiguous statement subject \`${
          checker.typeToString(type)
        }\`; matches ${matching.toSorted(utf8Compare).join(", ")}.`,
      );
    }
    if (paths.length > 1) {
      const sameShape = paths.filter((candidate) =>
        rows.get(candidate)?.source.type === type
      );
      if (sameShape.length === 1) return sameShape[0];
      const sameRow = paths.every((candidate) =>
        rows.get(candidate)?.source.type === rows.get(paths[0])?.source.type
      );
      if (!sameRow) {
        throw new Error(
          `Ambiguous row reference \`${checker.typeToString(type)}\`.`,
        );
      }
      return paths.sort(utf8Compare)[0];
    }
    return paths[0];
  }

  function assignLock(): PlanLock {
    if (initial.lineage !== options.lineage.toHex()) {
      throw new Error("The plan lock belongs to a different lineage.");
    }
    const declarations: LockDeclarations = {
      relations: sortedRows().map((row) => ({
        name: row.path,
        fields: [
          ...row.fields.map((field) => lockFieldName(row, field.path)),
          ...[...nestedByRow.get(row.path)?.keys() ?? []].map((path) =>
            lockFieldName(row, path)
          ),
        ],
      })),
      handlers: [...handlers.keys()],
      exports: [
        ...exports.keys(),
        ...(options.handlerState
          ? [...stateFields.keys()].filter((path) => !rowCollections.has(path))
            .map((path) => `state:${path}`)
          : []),
        ...Object.keys(initial.exports.active).filter((path) =>
          !/^(input|output|query|verb):/u.test(path) &&
          (!options.handlerState || !path.startsWith("state:"))
        ),
      ],
      policies: [
        ...new Set([
          ...guardTypes.values(),
          ...[...policySites].flatMap(([path, sources]) =>
            [...policyBindings(sources).keys()].map((role) => `${path}:${role}`)
          ),
        ]),
      ],
      views: Object.keys(initial.views.active),
      templates: Object.keys(initial.templates.active),
      derivedSites: [
        ...new Set([
          ...(options.sites
            ? options.sites.keys()
            : Object.keys(initial.derivedSites.active).filter((path) =>
              !path.includes("/kept:")
            )),
          ...sortedRows().filter((row) => row.kept).map((row) => row.path),
        ]),
      ],
    };
    const result = reconcilePlanLock(initial, declarations, {
      updateLock: options.updateLock ?? false,
      renames: options.renames,
      retire: options.retire,
    }).lock;
    if (!options.lock && !options.updateLock) {
      throw new Error(
        "PLAN-11 requires a lock update to initialize this pattern lineage.",
      );
    }
    return result;
  }

  function policyAt(path: string, role: PolicyRole): PolicyId | undefined {
    const key = `${path}:${role}`;
    return Object.hasOwn(lock.policies.active, key)
      ? lock.policies.active[key]
      : undefined;
  }

  function lowerType(
    source: SourceType,
    path: string,
    optional = true,
  ): TypeId {
    try {
      return tables.lower(source, path, optional);
    } catch (error) {
      at(source.node, () => {
        throw error;
      });
      throw error;
    }
  }

  /** Recognizes composition references by their resolved authoring symbol. */
  function compositionKind(
    type: ts.Type,
  ): "Members" | "Instance" | "PatternRef" | "PerRowRef" | undefined {
    if (authoring.isType(type, "Members")) return "Members";
    if (brand(type, "instance", authoring)) return "Instance";
    if (authoring.isType(type, "PerRowRef")) return "PerRowRef";
    if (
      authoring.isType(type, "PatternRef") || authoring.isType(type, "Pattern")
    ) return "PatternRef";
  }

  /** Finds the Members type through an alias that erases its authoring symbol. */
  function membersType(source: SourceType): ts.Type | undefined {
    const present = checker.getNonNullableType(source.type);
    if (authoring.isType(present, "Members")) return present;
    const active = new Set<ts.Symbol>();
    const visit = (node: ts.Node): ts.Type | undefined => {
      if (ts.isParenthesizedTypeNode(node)) return visit(node.type);
      if (ts.isUnionTypeNode(node)) {
        const members = node.types.filter((part) =>
          checker.getTypeFromTypeNode(part).flags !== ts.TypeFlags.Undefined
        );
        return members.length === 1 ? visit(members[0]) : undefined;
      }
      if (!ts.isTypeReferenceNode(node)) return undefined;
      const symbol = symbolAt(checker, node.typeName);
      if (authoring.isNamed(symbol, "Members")) {
        return checker.getTypeFromTypeNode(node);
      }
      if (
        ["PerSpace", "PerUser", "PerSession", "Default"].some((name) =>
          authoring.isNamed(symbol, name)
        )
      ) {
        const value = node.typeArguments?.[0];
        return value && visit(value);
      }
      if (!symbol || active.has(symbol)) return undefined;
      active.add(symbol);
      const alias = symbol.declarations?.find(ts.isTypeAliasDeclaration);
      return alias && !authoring.isAuthoringDeclaration(alias)
        ? visit(alias.type)
        : undefined;
    };
    return visit(source.node);
  }

  function reference(source: SourceType, path: string): RefKind | undefined {
    const type = source.type;
    const members = membersType(source);
    const variant = members ? "Members" : compositionKind(type);
    if (variant) {
      const contract: { id: number; owner?: number } | undefined =
        options.interfaceByType?.get(type) ??
          (members && options.interfaceByType?.get(members)) ??
          (options.linkReferences
            ? interfaces.resolve(members ?? type, source.node)
            : undefined);
      if (!contract) {
        throw new Error(
          `Unresolved minimum interface for \`${checker.typeToString(type)}\`.`,
        );
      }
      if (
        variant === "PerRowRef" && options.linkReferences &&
        !options.interfaceByType?.has(type)
      ) return { variant: "PatternRef", interface: contract.id };
      if (variant === "PerRowRef") {
        if (contract.owner === undefined) {
          throw new Error("PerRowRef requires a resolved owner row reference.");
        }
        return { variant, interface: contract.id, owner: contract.owner };
      }
      return { variant, interface: contract.id };
    }
    const owner = owners.get(path);
    if (owner) return { variant: "RowRef", rowType: rowTypes.get(owner)! };
    const writable = writableTargets.get(path);
    if (writable) {
      const rowType = rowTypes.get(writable)!;
      const field = lock.fields[relationByPath.get(writable)!].active.value;
      return { variant: "Writable", rowType, field };
    }
    const event = eventTargets.get(path);
    if (event) {
      return {
        variant: "Verb",
        signature: tables.addType({
          variant: "Signature",
          parameters: [rowTypes.get(event)!],
          result: tables.addType({ variant: "Unit" }),
        }),
      };
    }
    if (authoring.isType(type, "Writable") || brand(type, "verb", authoring)) {
      const target = sortedRows().filter((row) =>
        row.source.type === type && row.path.endsWith("/target")
      );
      if (target.length === 1) {
        return reference(source, target[0].path.slice(0, -7));
      }
      throw new Error(
        `No declared reference target for \`${checker.typeToString(type)}\`.`,
      );
    }
    if (arrayElement(type, checker)) {
      if (
        rowCollections.has(path) &&
        !(patterns.size > 1 && !stateFields.has(path))
      ) {
        return { variant: "Collection", rowType: rowTypes.get(path)! };
      }
    }
    const row = statementTargets.get(path) ?? rowPath(type, path);
    if (row) return { variant: "RowRef", rowType: rowTypes.get(row)! };
  }

  /** Groups the authored declarations that contribute to each policy role. */
  function policyBindings(sources: readonly SourceType[]) {
    const bindings = new Map<
      PolicyRole,
      { source: SourceType; policy: PolicySource }[]
    >();
    for (const source of sources) {
      for (const policy of policySources(source.type, authoring)) {
        const entries = bindings.get(policy.role) ?? [];
        entries.push({ source, policy });
        bindings.set(policy.role, entries);
      }
    }
    return new Map([...bindings].sort(([a], [b]) => utf8Compare(a, b)));
  }

  /** Emits rows before inputs so references and defaults share their type IDs. */
  function emit(): void {
    const handlerIds = new Map<ts.Node, VerbId>();
    for (
      const [key, symbol] of [...handlers].sort(([a], [b]) =>
        lock.handlers.active[a] - lock.handlers.active[b]
      )
    ) {
      const id = lock.handlers.active[key];
      handlerBySymbol.set(symbol, id);
      const call = nodeByPath.get(key) as ts.CallExpression;
      handlerIds.set(call, id);
      handlerCalls.set(id, call);
      const requirement = policyAt(eventPaths.get(call)!, "requirement");
      if (requirement !== undefined) callerRequirements.set(id, requirement);
    }
    /** Resolves a handler factory or a verb bound to that factory. */
    const resolveHandler = (query: ts.TypeQueryNode): VerbId | undefined => {
      const symbol = symbolAt(checker, query.exprName);
      const value = constInitializer(symbol?.valueDeclaration);
      if (!value) return;
      const binding = resolveValue(checker, value);
      const id = handlerIds.get(binding);
      if (id !== undefined || !ts.isCallExpression(binding)) return id;
      const factory = binding.expression;
      const factorySymbol = symbolAt(checker, factory);
      return (factorySymbol && handlerBySymbol.get(factorySymbol)) ??
        handlerIds.get(resolveValue(checker, factory));
    };
    const policyEntries: [PolicyId, PolicyDef][] = [];
    for (const [call, path] of guardTypes) {
      const id = lock.policies.active[path];
      const node = call.typeArguments![0];
      const type = checker.getTypeFromTypeNode(node);
      guards.set(call, id);
      at(
        node,
        () =>
          policies.set(
            id,
            lowerPolicy(
              { role: "requirement", values: [type] },
              { type, node },
              authoring,
              resolveHandler,
            ),
          ),
      );
    }
    for (
      const [path, sources] of [...policySites].sort(([a], [b]) =>
        utf8Compare(a, b)
      )
    ) {
      at(sources[0].node, () => {
        const bindings = policyBindings(sources);
        const definitions = new Map([...bindings].flatMap(([role, entries]) => {
          const lowered = entries.flatMap(({ source, policy }) => {
            const definition = at(
              source.node,
              () => lowerPolicy(policy, source, authoring, resolveHandler),
              "LANG-27",
            );
            return definition ? [definition] : [];
          });
          return lowered.length ? [[role, joinPolicies(lowered)] as const] : [];
        }));
        const firstFloor = (["authorship", "representedPrincipal"] as const)
          .find((role) => definitions.has(role));
        for (const [role, definition] of definitions) {
          if (role === (definitions.has("floor") ? "floor" : firstFloor)) {
            policyEntries.push([policyAt(path, role)!, {
              ...definition,
              authorship: definitions.get("authorship")?.authorship,
              representedPrincipal: definitions.get("representedPrincipal")
                ?.representedPrincipal,
            }]);
          } else if (
            role === "ceiling" ||
            !definitions.has("ceiling") && role === "authorizedWriters"
          ) {
            policyEntries.push([policyAt(path, role)!, {
              ...definition,
              authorizedWriters: definitions.get("authorizedWriters")
                ?.authorizedWriters,
            }]);
          } else {
            policyEntries.push([policyAt(path, role)!, definition]);
          }
        }
      }, "LANG-27");
    }
    for (const [id, definition] of policyEntries.sort(([a], [b]) => a - b)) {
      policies.set(id, definition);
    }
    const orderedRows = sortedRows().sort((a, b) =>
      lock.relations.active[a.path] - lock.relations.active[b.path]
    );
    for (const row of orderedRows) {
      const id = lock.relations.active[row.path];
      relationByPath.set(row.path, id);
      rowByRelation.set(id, row.source.type);
      relationAliases.push([row.name, id], [row.path, id]);
      if (!row.collection && row.storage) {
        for (const field of row.fields) relationAliases.push([field.name, id]);
      }
      const type = tables.reserveRow(row.fields.length);
      rowTypes.set(row.path, type);
      rowTypesByRelation.set(id, type);
    }
    for (const [symbol, paths] of rowPathsBySymbol) {
      for (const path of paths) {
        relationSymbols.push([symbol, relationByPath.get(path)!]);
      }
    }
    for (
      const [key, { key: path, kind }] of [...exports].sort(([a], [b]) =>
        lock.exports.active[a] - lock.exports.active[b]
      )
    ) {
      const id = lock.exports.active[key];
      switch (kind) {
        case "input":
          inputByPath.set(path, id);
          inputAliases.push([stateFields.get(path)!.name, id], [path, id]);
          break;
        case "output":
          exportFieldByPath.set(path, id);
          break;
        case "query":
          exportQueryByPath.set(path, id);
          break;
        case "verb":
          verbByPath.set(path, id);
          break;
      }
    }
    if (options.handlerState) {
      for (const [name, id] of Object.entries(lock.exports.active)) {
        if (name.startsWith("state:")) {
          handlerStateByPath.set(name.slice(6), id);
        }
      }
    }
    for (const path of Object.keys(lock.derivedSites.active)) {
      siteByPath.set(path, deriveSiteId(lock, path));
    }
    for (const row of orderedRows) at(row.source.node, () => emitRow(row));
    for (const path of inputByPath.keys()) {
      const field = stateFields.get(path)!;
      at(field.node, () => emitInput(field));
    }
    for (const [path, id] of exportFieldByPath) {
      const field = policyOutputs.get(path);
      if (!field) continue;
      at(field.node, () => {
        outputFields.set(id, {
          ty: lowerType(field, field.path, false),
          optional: field.optional,
          requiresIntegrity: policyAt(field.path, "requirement"),
        });
        labelsAt(
          field.path,
          (role) => ({ variant: "Output", field: id, role }),
        );
      });
    }
  }

  function labelsAt(
    path: string,
    target: (role: PolicyRole) => DeclarationLabelTarget,
  ): void {
    const sources = policySites.get(path);
    if (!sources) return;
    for (const role of policyBindings(sources).keys()) {
      labels.set(target(role), {
        variant: "Declared",
        policy: policyAt(path, role)!,
      });
    }
  }

  function emitRow(row: RowDeclaration): void {
    const relation = relationByPath.get(row.path)!;
    const rowType = rowTypes.get(row.path)!;
    const namespace = lock.fields[relation].active;
    const fieldId = (path: string) => namespace[lockFieldName(row, path)];
    const fields = new Map<number, FieldDef>();
    rowFieldNames.set(
      relation,
      new Map(row.fields.map((field) => [
        field.name,
        fieldId(field.path),
      ])),
    );
    const getShape = (
      source: SourceType,
      path: string,
      optional: boolean,
      nested: FieldDef["nestedPath"],
    ): FieldDef => {
      const ty = lowerType(source, path, false);
      const value = fieldBrand(source, "defaultValue", authoring);
      const floor = policyAt(path, "floor") ?? policyAt(path, "authorship") ??
        policyAt(path, "representedPrincipal");
      const writeCeiling = policyAt(path, "ceiling") ??
        policyAt(path, "authorizedWriters");
      return {
        ty: { ty, optional, requiresIntegrity: policyAt(path, "requirement") },
        nestedPath: nested,
        storage: {
          variant:
            nested || floor !== undefined || writeCeiling !== undefined ||
              options.indexedFields?.has(path)
              ? "Column"
              : "Packed",
        },
        default: value ? tables.defaultConstant(source, ty, value) : undefined,
        floor,
        writeCeiling,
      };
    };
    for (
      const field of row.fields.toSorted((a, b) =>
        fieldId(a.path) - fieldId(b.path)
      )
    ) {
      at(field.node, () => {
        const id = fieldId(field.path);
        fields.set(id, getShape(field, field.path, field.optional, undefined));
        const use = { relation, field: id };
        fieldByPath.set(field.path, use);
        labelsAt(
          field.path,
          (role) => ({ variant: "Field", field: use, role }),
        );
      });
    }
    tables.setRow(
      rowType,
      new Map([...fields].map(([id, field]) => [id, field.ty])),
    );
    for (
      const nested of [...nestedByRow.get(row.path)?.values() ?? []].sort(
        (a, b) => fieldId(a.path) - fieldId(b.path),
      )
    ) {
      at(nested.source.node, () => {
        const id = fieldId(nested.path);
        fields.set(
          id,
          getShape(nested.source, nested.path, nested.optional, {
            root: fieldId(nested.root.path),
            members: nested.members,
          }),
        );
        const use = { relation, field: id };
        fieldByPath.set(nested.path, use);
        labelsAt(
          nested.path,
          (role) => ({ variant: "Field", field: use, role }),
        );
      });
    }
    if (!row.storage) return;
    const floor = row.collection && policyAt(row.path, "floor");
    const policy = (role: PolicyRole) =>
      row.collection && policyAt(row.path, role);
    const schema: Omit<RelationDef, "source"> = {
      rowType,
      kind: row.subject
        ? { variant: "Statement", subject: fieldId(row.subject.path) }
        : { variant: "Record" },
      scope: row.scope,
      fields,
      ownerColumn: row.subject
        ? fieldId(row.fields.find((field) => field.name === "issuer")!.path)
        : row.ownerPath === undefined
        ? undefined
        : fieldId(row.ownerPath),
      policies: {
        existence: floor,
        declaredFloor: floor,
        writeCeiling: policy("ceiling"),
        authorship: policy("authorship"),
        representedPrincipal: policy("representedPrincipal"),
        authorizedWriters: policy("authorizedWriters"),
      },
      allowSkip: false,
      indexes: new Map(),
    };
    if (row.kept) {
      keptByPath.set(row.path, {
        relation,
        row: schema,
        site: siteByPath.get(row.path)!,
        declaration: row.kept,
      });
    } else {
      relations.set(relation, { ...schema, source: { variant: "Stored" } });
    }
    if (row.collection) {
      labelsAt(row.path, (role) => ({ variant: "Relation", relation, role }));
    }
  }

  function emitInput(field: FieldDeclaration): void {
    const value = fieldBrand(field, "defaultValue", authoring);
    const collection = rowCollections.has(field.path);
    let ty: TypeId;
    let kind: InputDef["kind"] = { variant: "Value" };
    if (collection) {
      const rowType = rowTypes.get(field.path)!;
      const reference = tables.addType({
        variant: "Reference",
        kind: { variant: "RowRef", rowType },
      });
      ty = wishOf(field)
        ? tables.addType({ variant: "Array", element: rowType })
        : value
        ? tables.addType({ variant: "Array", element: reference })
        : tables.addType({
          variant: "Reference",
          kind: { variant: "Collection", rowType },
        });
      if (!value && !wishOf(field)) {
        kind = { variant: "Reference", reads: new Set(), writes: new Set() };
      }
    } else {
      ty = lowerType(field, field.path, field.optional && !value);
      const base = tables.types[ty];
      const type = base.variant === "Optional"
        ? tables.types[base.value]
        : base;
      if (
        type.variant === "Reference" &&
        (base.variant !== "Optional" ||
          (type.kind.variant !== "RowRef" && type.kind.variant !== "Instance"))
      ) {
        if (base.variant === "Optional") ty = base.value;
        kind = { variant: "Reference", reads: new Set(), writes: new Set() };
      } else if (type.variant === "Signature") {
        const result = tables.types[type.result];
        const signatureType = result.variant === "Array"
          ? tables.addType({ ...type, result: result.element })
          : base.variant === "Optional"
          ? base.value
          : ty;
        ty = tables.addType({
          variant: "Reference",
          kind: {
            variant: "Query",
            signature: signatureType,
          },
        });
        const signature =
          checker.getNonNullableType(field.type).getCallSignatures()[0];
        kind = {
          variant: "Query",
          parameters: type.parameters.map((ty, id) => {
            const parameter = signature.parameters[id];
            const declaration = parameter.valueDeclaration;
            return {
              id,
              ty,
              optional: !!(parameter.flags & ts.SymbolFlags.Optional) ||
                !!(declaration && ts.isParameter(declaration) &&
                  (declaration.questionToken || declaration.initializer)),
              source: { variant: "Caller" },
            };
          }),
        };
      }
    }
    const id = inputByPath.get(field.path)!;
    const wish = wishOf(field);
    inputs.set(id, {
      ...(wish && { wish, scope: scopeOf(field) }),
      ty,
      kind,
      default: value ? tables.defaultConstant(field, ty, value) : undefined,
      requiresIntegrity: policyAt(field.path, "requirement"),
    });
    labelsAt(field.path, (role) => ({ variant: "Input", input: id, role }));
  }
}

/** Keeps a short lookup only when its name identifies one declaration. */
function uniqueNames<K, V>(entries: Iterable<readonly [K, V]>): Map<K, V> {
  const names = new Map<K, V>();
  const ambiguous = new Set<K>();
  for (const [key, value] of entries) {
    if (ambiguous.has(key)) continue;
    if (names.has(key) && names.get(key) !== value) {
      names.delete(key);
      ambiguous.add(key);
    } else names.set(key, value);
  }
  return names;
}

/** Resolves a field's lock name relative to its containing row or scope. */
function lockFieldName(row: RowDeclaration, path: string): string {
  const root = path.startsWith(row.path + ".")
    ? row.path
    : row.path.slice(0, row.path.lastIndexOf("/"));
  return path.slice(root.length + 1);
}
