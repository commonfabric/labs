/** Compiles checked pattern modules into canonical executable and debug frames. */

import ts from "typescript";

import { sha256 } from "@commonfabric/content-hash";
import { utf8Compare } from "@commonfabric/text/utf8";

import { analyzeFlows, type FlowSite, type Projection } from "../flow/mod.ts";
import type { FlowDecider } from "../flow/abi.ts";
import { attachInfluences } from "../flow/debug.ts";
import type { CheckDiagnostic } from "../check/diagnostic.ts";
import { checkPattern } from "../check/mod.ts";
import {
  bodyOf,
  resolveValue,
  symbolAt,
  Symbols,
  unwrap,
  walk,
} from "../check/symbols.ts";
import {
  encodeDebugFrame,
  encodeExecutablePlan,
  encodePlan,
} from "../plan/codec.ts";
import { type PlanLock, serializePlanLock } from "../plan/lock.ts";
import type {
  CollectionRead,
  ContractField,
  DebugFrame,
  ExecutablePlan,
  ExportName,
  ExportOutput,
  ExportQuery,
  ExportVerb,
  FieldType,
  LabelExpr,
  MinimumInterface,
  SiteId,
  ViewDef,
  WorkCounts,
} from "../plan/schema.ts";
import {
  addPresenceInputs,
  bindProviderTypes,
  specialize,
} from "./composition/mod.ts";
import { assembly, queryWork, verbWork } from "./assembly.ts";
import {
  lowerDeclarations,
  type LowerDeclarationsOptions,
} from "./declarations/mod.ts";
import { authoredModules, bindingName } from "./declarations/source.ts";
import { childPath } from "./declarations/types.ts";
import { LoweringError, refuse } from "./expressions/context.ts";
import { lowerQuery } from "./expressions/mod.ts";
import { buildProjection } from "./expressions/query.ts";
import { nameOf, singleResult } from "./expressions/syntax.ts";
import { lowerHandlers } from "./handlers/mod.ts";
import { CompileSites } from "./sites.ts";
import { createPatternProgram } from "./source.ts";
import { assembleViews } from "./views/assemble.ts";

/** Selects the authored modules, lineage, lock, and execution profile. */
export interface CompilePatternOptions
  extends Omit<LowerDeclarationsOptions, "lineage" | "sites" | "handlerState"> {
  readonly lineage?: Uint8Array;
  readonly pattern?: string;
  readonly flowDecider?: FlowDecider;
}

/** A source-based estimate of the work declared at an executable site. */
export interface CompileWork {
  readonly site: SiteId;
  readonly read?: CollectionRead;
  readonly work: WorkCounts;
}

/** An accepted compile includes independently verifiable frames and a stable lock. */
export interface CompiledPattern {
  readonly accepted: true;
  readonly flows: readonly FlowSite[];
  readonly name: string;
  readonly children: ReadonlyMap<string, CompiledPattern>;
  readonly links: ReadonlyMap<number, string>;
  readonly plan: ExecutablePlan;
  readonly debug: DebugFrame;
  readonly bytes: Uint8Array<ArrayBuffer>;
  readonly planBytes: Uint8Array<ArrayBuffer>;
  readonly debugBytes: Uint8Array<ArrayBuffer>;
  readonly planHash: Uint8Array;
  readonly debugHash: Uint8Array;
  readonly lock: PlanLock;
  readonly lockChanged: boolean;
  readonly work: readonly CompileWork[];
  readonly diagnostics:
    readonly (CheckDiagnostic & { readonly severity: "notice" })[];
}

/** A source-located refusal carries no executable artifact. */
export interface RejectedPattern {
  readonly accepted: false;
  readonly diagnostics:
    readonly (CheckDiagnostic & { readonly severity: "error" | "notice" })[];
}

/** The complete result of checking and lowering an authored pattern. */
export type CompilePatternResult = CompiledPattern | RejectedPattern;

/** Compiles virtual source files from their entry, using the pinned authoring surface. */
export function compilePatternSource(
  files: Readonly<Record<string, string>>,
  entry: string,
  options?: CompilePatternOptions,
): CompilePatternResult {
  return compilePattern(createPatternProgram(files, entry), options);
}

/** Checks, lowers, reconciles IDs, and encodes a single compiled-row pattern entry. */
export function compilePattern(
  program: ts.Program,
  options: CompilePatternOptions = {},
): CompilePatternResult {
  const modules = options.modules ??
    authoredModules(program, program.getTypeChecker());
  const checked = checkPattern(program, modules);
  if (!checked.accepted) return rejected(checked.diagnostics);
  const entry = modules[0] ?? program.getSourceFiles()[0];
  if (!entry) {
    throw new TypeError("A pattern program needs an authored entry module.");
  }
  const lineage = options.lineage ??
    (options.lock
      ? Uint8Array.fromHex(options.lock.lineage)
      : defaultLineage(program, modules));
  const declarationOptions = {
    ...options,
    modules,
    lineage,
    handlerState: true,
    linkReferences: true,
    updateLock: options.updateLock ?? !options.lock,
  };
  const initial = lowerDeclarations(program, {
    ...declarationOptions,
    renames: options.renames?.filter(({ kind }) => kind !== "derivedSites"),
    retire: options.retire?.filter(({ kind }) => kind !== "derivedSites"),
  });
  if (initial.diagnostics.length) return rejected(initial.diagnostics);

  const first = new CompileSites(initial.lock, entry);
  let active = initial;
  try {
    const batch = (decl: typeof initial, sites: CompileSites) => {
      if (decl.symbols.patterns.size > 1) bindProviderTypes(decl);
      addPresenceInputs(decl);
      const installed = new Map<
        ts.Expression,
        { hash: Uint8Array; id: number }
      >();
      const results: ReturnType<typeof lower>[] = [];
      const patterns = [...decl.symbols.patterns.values()];
      const active = new Set<ts.CallExpression>();
      const dependencies = new Set<string>();
      const compile = (target: typeof patterns[number]) => {
        if (installed.has(target.call)) return;
        if (active.has(target.call)) {
          refuse(target.call, "A pattern cannot depend on its own plan hash.");
        }
        active.add(target.call);
        walk(target.call, (part) => {
          if (!ts.isIdentifier(part)) return;
          const value = resolveValue(program.getTypeChecker(), part);
          const child = patterns.find((p) => p.call === value);
          if (child) {
            dependencies.add(child.name);
            compile(child);
          }
        });
        const result = lower(
          program,
          decl,
          sites,
          entry,
          target.path,
          installed,
        );
        results.push(result);
        installed.set(target.call, {
          id: result.contract,
          hash: encodeExecutablePlan(result.plan).planHash,
        });
        active.delete(target.call);
      };
      patterns.forEach(compile);
      const roots = results.filter((result) => !dependencies.has(result.name));
      return {
        results,
        entryName: roots.length === 1 ? roots[0].name : undefined,
      };
    };
    const discovery = batch(initial, first);
    // The discovery artifact stays internal until all source sites have permanent IDs.
    const declarations = lowerDeclarations(program, {
      ...declarationOptions,
      sites: first.nodes,
    });
    if (declarations.diagnostics.length) {
      return rejected(declarations.diagnostics);
    }
    active = declarations;
    const sites = new CompileSites(declarations.lock, entry);
    const { results, entryName } =
      serializePlanLock(declarations.lock) === serializePlanLock(initial.lock)
        ? discovery
        : batch(declarations, sites);
    const children = new Map<string, CompiledPattern>();
    for (const result of results) {
      const { name, plan, diagnostics, work, links } = result;
      const analysis = options.flowDecider &&
        analyzeFlows({ ...result, modules }, options.flowDecider);
      if (analysis?.diagnostics.some((d) => d.severity === "error")) {
        return { accepted: false, diagnostics: analysis.diagnostics };
      }
      for (const d of analysis?.diagnostics ?? []) {
        diagnostics.push({ ...d, severity: "notice" });
      }
      const frame = debugFrame(modules, diagnostics, declarations);
      const debug = analysis
        ? attachInfluences(frame, modules, analysis.graph)
        : frame;
      const encoded = encodeExecutablePlan(plan);
      const encodedDebug = encodeDebugFrame(debug, encoded.planHash);
      children.set(name, {
        name,
        children: new Map(),
        links,
        flows: analysis?.flows ?? [],
        accepted: true,
        plan,
        debug,
        bytes: encodePlan({ executable: plan, debug }).bytes,
        planBytes: encoded.bytes,
        debugBytes: encodedDebug.bytes,
        planHash: encoded.planHash,
        debugHash: encodedDebug.debugHash,
        lock: declarations.lock,
        lockChanged: declarations.lockChanged,
        work,
        diagnostics,
      });
    }
    const root = options.pattern ?? entryName ??
      [...declarations.symbols.patterns.values()].find((p) =>
        p.call === declarations.symbols.patternCall
      )?.name;
    const compiled = root && children.get(root);
    if (!compiled) refuse(entry, "No matching pattern entry.");
    children.delete(compiled.name);
    return { ...compiled, children };
  } catch (error) {
    if (error instanceof LoweringError) return rejected([error.diagnostic]);
    if (active.diagnostics.length) return rejected(active.diagnostics);
    throw error;
  }
}

function lower(
  program: ts.Program,
  declarations: ReturnType<typeof lowerDeclarations>,
  sites: CompileSites,
  entry: ts.SourceFile,
  name: string,
  installed: ReadonlyMap<ts.Expression, { id: number; hash: Uint8Array }>,
) {
  const checker = program.getTypeChecker();
  const pattern = [...declarations.symbols.patterns.values()].find((p) =>
    name ? p.path === name : p.call === declarations.symbols.patternCall
  );
  if (!pattern) {
    refuse(entry, "The entry contains no matching pattern declaration.");
  }
  declarations = specialize(declarations, pattern.path);
  const body = bodyOf(checker, pattern.call.arguments[0]);
  if (!body) {
    refuse(pattern.call, "Expected a statically resolved pattern function.");
  }
  const last = ts.isBlock(body.body) ? body.body.statements.at(-1) : undefined;
  const expression = singleResult(body.body) ??
    (last && ts.isReturnStatement(last) ? last.expression : undefined);
  if (!expression) refuse(body.body, "A pattern body must return a record.");
  let gate: { condition: ts.Expression; fallback: ts.Expression } | undefined;
  if (ts.isBlock(body.body)) {
    checkInitializers(checker, body.body, expression);
    for (const statement of body.body.statements.slice(0, -1)) {
      if (
        ts.isIfStatement(statement) && !statement.elseStatement &&
        ts.isReturnStatement(statement.thenStatement) &&
        statement.thenStatement.expression
      ) {
        const fallback = unwrap(statement.thenStatement.expression);
        const test = statement.expression;
        if (
          ts.isObjectLiteralExpression(fallback) &&
          ts.isBinaryExpression(test) &&
          test.operatorToken.kind === ts.SyntaxKind.EqualsEqualsEqualsToken &&
          test.right.getText() === "undefined"
        ) {
          const actions = resolveValue(checker, test.left);
          const ui = fallback.properties.find((p) =>
            ts.isPropertyAssignment(p) && ts.isComputedPropertyName(p.name) &&
            declarations.symbols.authoring.isNamed(
              symbolAt(checker, p.name.expression),
              "UI",
            )
          );
          if (
            ui && ts.isPropertyAssignment(ui) &&
            ts.isConditionalExpression(actions) &&
            actions.whenFalse.getText() === "undefined" &&
            ts.isObjectLiteralExpression(actions.whenTrue)
          ) {
            gate = { condition: actions.condition, fallback: ui.initializer };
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
  const exports = new Map<string, ts.Expression>();
  let ui: ts.Expression | undefined;
  for (const property of record.properties) {
    if (
      !ts.isPropertyAssignment(property) &&
      !ts.isShorthandPropertyAssignment(property)
    ) {
      refuse(property, "Pattern exports require statically named properties.");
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
    const resolved = resolveValue(checker, value);
    if (
      gate && ts.isConditionalExpression(resolved) &&
      resolved.condition === gate.condition
    ) continue;
    exports.set(name, value);
  }

  const kept = declarations.symbols.keptByPath.values().next().value;
  if (kept) {
    refuse(
      kept.declaration,
      "Kept requires an executable projection with a verified relation key.",
      "Kept",
    );
  }

  const state = assembly(
    program,
    declarations,
    pattern.path,
    body,
    sites,
    installed,
  );
  const { context } = state;
  const projections: Projection[] = [];
  const notices: CompiledPattern["diagnostics"][number][] = [];
  const collect: Parameters<typeof buildProjection>[3] = [];
  const loweredHandlers = lowerHandlers({
    expressions: context,
    declarations,
    pattern: pattern.path,
    body,
    exports,
  });
  if (!loweredHandlers.value) {
    throw new LoweringError(loweredHandlers.diagnostics[0]);
  }
  const handlers = loweredHandlers.value;
  for (const diagnostic of loweredHandlers.diagnostics) {
    collect.push(diagnostic);
  }

  const views = new Map<number, ViewDef>();
  const outputs = new Map<number, ExportOutput>();
  const queries = new Map<number, ExportQuery>();
  const verbs = new Map<number, ExportVerb>();
  const exportName = (name: string): ExportName => ({
    current: name,
    former: new Set(),
  });
  const verbNames = new Map(
    [...declarations.symbols.verbByPath].map(([path, id]) => [id, path]),
  );
  for (const [handlerId, handler] of handlers) {
    const id = handler.exportedVerb;
    if (id === undefined) continue;
    const path = verbNames.get(id)!;
    const name = [...exports.keys()].find((key) =>
      childPath(pattern.path, key) === path
    )!;
    verbs.set(id, {
      name: exportName(name),
      handler: handlerId,
      argumentRowType: handler.argumentRowType,
      result: handler.result,
      effects: handler.effects,
      callerRequirements: declarations.callerRequirements.get(handlerId),
      work: verbWork(state.plan, handler.function),
    });
  }

  for (
    const [name, value] of [...exports].sort(([a], [b]) => utf8Compare(a, b))
  ) {
    const path = childPath(pattern.path, name);
    if (declarations.symbols.verbByPath.has(path)) continue;
    const field = declarations.symbols.exportFieldByPath.get(path);
    const queryId = declarations.symbols.exportQueryByPath.get(path) ?? field;
    if (queryId === undefined) {
      refuse(value, "The export has no declaration-assigned ID.");
    }
    const explicit = declarations.symbols.exportQueryByPath.has(path);
    const callable = explicit ? bodyOf(checker, value) : undefined;
    const target = callable
      ? singleResult(callable.body)
      : explicit
      ? undefined
      : value;
    if (!target) {
      refuse(
        value,
        "An exported query requires a single return expression.",
      );
    }
    const source = unwrap(target);
    const authoredType = declarations.internType(
      checker.getTypeAtLocation(source),
      source,
    );
    const def = context.typeDef(authoredType);
    if (def.variant === "Array" || explicit) {
      const lowered = lowerQuery(
        callable
          ? {
            ...context,
            resolveInput(node) {
              if (ts.isIdentifier(node)) {
                const param = callable.parameters.find((p) =>
                  symbolAt(checker, p.name) === symbolAt(checker, node)
                );
                if (param) {
                  return {
                    input: callable.parameters.indexOf(param),
                    singleton: true,
                    source: { variant: "Caller" },
                    element: context.internType(
                      checker.getTypeAtLocation(param),
                    ),
                  };
                }
              }
              return context.resolveInput?.(node);
            },
          }
          : context,
        source,
      );
      for (const diagnostic of lowered.diagnostics) collect.push(diagnostic);
      if (!lowered.value) throw new LoweringError(lowered.diagnostics[0]);
      const { query, definition, arguments: arguments_ } = lowered.value;
      if (arguments_.size && !callable) {
        refuse(value, "An exported query has unbound caller arguments.");
      }
      projections.push({
        node: value,
        values: [source],
        query,
        output: queryId,
      });
      queries.set(queryId, {
        name: exportName(name),
        query,
        parameters: definition.parameters,
        rowType: definition.output.rowType,
        work: queryWork(definition, state.plan),
      });
      continue;
    }
    const shape: FieldType = declarations.outputFields.get(queryId) ?? {
      ty: def.variant === "Optional" ? def.value : authoredType,
      optional: def.variant === "Optional",
      requiresIntegrity: undefined,
    };
    const rowType = context.internTypeDef({
      variant: "Row",
      fields: new Map([[0, shape]]),
    });
    const expected = shape.optional
      ? context.internTypeDef({ variant: "Optional", value: shape.ty })
      : shape.ty;
    const definition = buildProjection(context, source, {
      sources: gate ? [source, gate.condition] : [source],
      type: rowType,
      emit(scope) {
        const value = gate && shape.optional
          ? scope.when(
            scope.condition(gate.condition),
            expected,
            () => scope.expression(source, expected),
            () => scope.emit({ variant: "OptionalNone" }, expected),
          )
          : scope.expression(source, expected);
        return scope.emit({
          variant: "RecordNew",
          fields: [{ field: 0, value: scope.slot(value) }],
        }, rowType);
      },
    }, collect);
    if (
      definition.parameters.some(({ source }) => source.variant === "Caller")
    ) {
      refuse(value, "A scalar output has unbound caller arguments.");
    }
    const query = context.addQuery(definition);
    const terms = [...declarations.labels].flatMap(([target, label]) =>
      target.variant === "Output" && target.field === queryId ? [label] : []
    );
    const label: LabelExpr = terms.length > 1
      ? { variant: "Join", terms }
      : terms[0] ?? { variant: "Dynamic" };
    projections.push({
      node: value,
      values: [source],
      controls: gate ? [gate.condition] : [],
      query,
      output: queryId,
    });
    views.set(queryId, {
      query,
      rowType,
      inputs: definition.inputs,
      demand: { variant: "Cold" },
      kept: undefined,
      template: undefined,
      label,
    });
    outputs.set(queryId, {
      name: exportName(name),
      rowType,
      label,
      fields: new Map([[queryId, {
        name: exportName(name),
        field: 0,
        ty: shape,
      }]]),
    });
  }

  const uiArtifact = ui &&
    assembleViews(
      state,
      declarations,
      handlers,
      ui,
      body.parameters[0],
      collect,
      gate,
      projections,
    );
  if (uiArtifact) {
    for (const [id, definition] of uiArtifact.views) {
      if (views.has(id)) {
        refuse(ui!, "The UI and an output have the same locked view ID.");
      }
      views.set(id, definition);
    }
  }
  const labels: ExecutablePlan["labels"] = new Map(
    state.plan.functions.map((
      fn,
      id,
    ) => [
      { variant: "FunctionResult", function: id } as const,
      fn.resultLabel,
    ]),
  );
  for (const message of collect) {
    if (message.severity === "error") throw new LoweringError(message);
    notices.push({ ...message, severity: "notice" });
  }
  const provides = new Map<number, MinimumInterface>();
  let contract = 0;
  if (declarations.symbols.patterns.size > 1) {
    const fields = new Map<number, ContractField>();
    for (const [path, id] of declarations.symbols.inputByPath) {
      if (!path.startsWith(pattern.path + ".")) continue;
      const input = declarations.inputs.get(id)!;
      const presence = declarations.symbols.handlerStateByPath.get(path);
      const bit = presence !== undefined && declarations.inputs.get(presence);
      if (bit && bit.kind.variant === "Value" && presence !== undefined) {
        fields.set(presence, {
          name: exportName(path.slice(pattern.path.length + 1) + ".present"),
          ty: { ty: bit.ty, optional: true, requiresIntegrity: undefined },
        });
      }
      fields.set(id, {
        name: exportName(path.slice(pattern.path.length + 1)),
        ty: {
          ty: input.ty,
          optional: input.default !== undefined ||
            !!((pattern.state.type.getProperty(
              path.slice(pattern.path.length + 1),
            )?.flags ?? 0) & ts.SymbolFlags.Optional),
          requiresIntegrity: input.requiresIntegrity,
        },
      });
    }
    contract = [...declarations.symbols.patterns.keys()].indexOf(pattern.path) +
      0x40000000;
    const minimum = {
      inputs: fields,
      outputs: new Map([...outputs].map(([id, o]) => [id, o.fields.get(id)!])),
      queries,
      verbs,
      allowSkip: false,
    };
    provides.set(contract, minimum);
    declarations.symbols.contracts.table.set(contract, minimum);
    declarations.symbols.contracts.register(
      checker.getTypeAtLocation(pattern.call),
      contract,
    );
  }
  const plan: ExecutablePlan = {
    ...state.plan,
    handlers,
    views,
    templates: uiArtifact ? uiArtifact.templates : new Map(),
    labels,
    interface: {
      ...state.plan.interface,
      provides,
      outputs,
      queries,
      verbs,
      collectionReadSites: new Map(
        [...state.reads.values()].map(({ site, read }) => [site, read]),
      ),
      relationWorkSites: new Map(
        [...state.work.values()].map(({ site, work }) => [site, work]),
      ),
    },
  };
  const work = [...state.work.values()].map((entry) => ({
    ...entry,
    read: state.reads.get(entry.site.toHex())?.read,
  })).sort((a, b) => utf8Compare(a.site.toHex(), b.site.toHex()));
  return {
    name: pattern.name,
    contract,
    pattern,
    body,
    projections,
    selected: declarations,
    origins: state.origins,
    links: state.links,
    plan: { ...plan, types: [...plan.types], constants: [...plan.constants] },
    diagnostics: notices,
    work,
  };
}

function rejected(diagnostics: readonly CheckDiagnostic[]): RejectedPattern {
  return {
    accepted: false,
    diagnostics: diagnostics.map((entry) => ({ ...entry, severity: "error" })),
  };
}

/** Seeds a new lock from the declared pattern, independent of its location. */
function defaultLineage(
  program: ts.Program,
  modules: readonly ts.SourceFile[],
) {
  const symbols = new Symbols(program);
  const names: string[] = [];
  for (const file of modules) {
    walk(file, (node) => {
      if (ts.isCallExpression(node) && symbols.callName(node) === "pattern") {
        names.push(bindingName(node) ?? "default");
      }
    });
  }
  return sha256(
    new TextEncoder().encode(JSON.stringify(names.sort(utf8Compare))),
  );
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
    if (ts.isForOfStatement(statement)) trace(statement);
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

function debugFrame(
  modules: readonly ts.SourceFile[],
  diagnostics: CompiledPattern["diagnostics"],
  declarations: ReturnType<typeof lowerDeclarations>,
): DebugFrame {
  const files = modules.map(({ fileName }) => fileName).sort(utf8Compare);
  const spans = diagnostics.map(({ file, start, end }) => ({
    file: files.indexOf(file),
    start: start.offset,
    length: end.offset - start.offset,
  }));
  return {
    compilerVersion: "1",
    files,
    spans,
    diagnostics: diagnostics.map(({ message }, span) => ({
      severity: { variant: "Notice" },
      message,
      span,
      related: [],
    })),
    authorNames: new Map(
      [...declarations.symbols.relationByPath].flatMap(([name, relation]) =>
        declarations.relations.has(relation)
          ? [[{ variant: "Relation" as const, relation }, name]]
          : []
      ),
    ),
    influences: new Map(),
  };
}
