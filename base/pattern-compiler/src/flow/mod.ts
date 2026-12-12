/** Derives value, destination and control influences from resolved authoring symbols. */
import ts from "typescript";
import { type CheckDiagnostic, diagnostic } from "../check/diagnostic.ts";
import {
  type Body,
  bodyOf,
  forEachReturnExpression,
  resolveValue,
  symbolAt,
  unwrap,
  walk,
} from "../check/symbols.ts";
import { parameterPath } from "../lower/bindings.ts";
import {
  lowerDeclarations,
  type LoweredDeclarations,
} from "../lower/declarations/mod.ts";
import { specialize } from "../lower/composition/mod.ts";
import { LoweringError } from "../lower/expressions/context.ts";
import { nameOf } from "../lower/expressions/syntax.ts";
import { brand } from "../lower/declarations/source.ts";
import { childPath } from "../lower/declarations/types.ts";
import { atomKinds } from "../plan/schema.ts";
import type {
  AtomParameter,
  ExecutablePlan,
  InfluenceKind,
  InstructionSite,
  LabelExpr,
  Operation,
} from "../plan/schema.ts";
import type { FlowDecider, FlowPair } from "./abi.ts";
import { instructionSites } from "./debug.ts";
export { explainRefusal } from "./debug.ts";

/** One-based source positions and end-exclusive UTF-16 offsets. */
export type Location = Pick<CheckDiagnostic, "file" | "start" | "end">;

/** The read and helper path responsible for one label term. */
export interface FlowRead {
  readonly kind: InfluenceKind["variant"];
  readonly label: LabelExpr;
  readonly location: Location;
  readonly calls: readonly Location[];
  readonly callChain: readonly InstructionSite[];
}

/** Compile report for a single write or projection. */
export interface FlowSite {
  readonly site?: InstructionSite;
  readonly location: Location;
  readonly kind: "Write" | "Query" | "View";
  readonly reads: readonly FlowRead[];
  readonly pairs: readonly FlowPair[];
  readonly verdict: "Allowed" | "Refused" | "DecideAtRuntime" | "Notice";
}

/** Data supplied by expression lowering for correlating a refusal with its source. */
export interface FlowInput {
  readonly modules: readonly ts.SourceFile[];
  readonly plan?: ExecutablePlan;
  readonly origins: ReadonlyMap<Operation, ts.Node>;
  readonly pattern: { path: string };
  readonly body: Body;
  readonly selected: LoweredDeclarations;
  readonly projections: readonly Projection[];
}

/** Sources projected into an exported result or a template row. */
export interface Projection {
  readonly node: ts.Expression;
  readonly values: readonly ts.Expression[];
  readonly controls?: readonly ts.Expression[];
  readonly query?: number;
  readonly output?: number;
}

const dynamic: LabelExpr = { variant: "Dynamic" };
function join(terms: LabelExpr[]): LabelExpr {
  const unique = [...new Set(terms)];
  return unique.length === 1 ? unique[0] : { variant: "Join", terms: unique };
}
function location(node: ts.Node): Location {
  const { file, start, end } = diagnostic(
    node.getSourceFile(),
    node.getStart(),
    node.getEnd(),
    "",
    "",
    "",
  );
  return { file, start, end };
}
function describe({ file, start, end }: Location) {
  return file + ":" + start.line + ":" + start.column + "-" + end.line + ":" +
    end.column;
}

/** A field label is static only if all of its terms are declarations. */
function constant(parameter: AtomParameter): boolean {
  switch (parameter.variant) {
    case "Parameter":
    case "Context":
    case "Input":
    case "Field":
    case "Policy":
    case "Time":
      return false;
    case "Tuple":
      return parameter.values.every(constant);
    default:
      return true;
  }
}
function declared(
  plan: Pick<ExecutablePlan, "policies">,
  term: LabelExpr,
): boolean {
  if (term.variant === "Join") {
    return term.terms.every((part) => declared(plan, part));
  }
  if (term.variant !== "Declared") return false;
  const policy = plan.policies.get(term.policy);
  if (
    !policy || policy.authorizedWriters || policy.authorship ||
    policy.representedPrincipal || policy.integrity.variant !== "None"
  ) return false;
  for (const clause of policy.confidentiality.clauses) {
    for (const atom of clause.alternatives) {
      if (
        atom.kind === atomKinds.Expires || atom.kind === atomKinds.TTL ||
        atom.guards.size || atom.evidence.size ||
        !atom.parameters.every(constant)
      ) {
        return false;
      }
    }
  }
  return true;
}
function readers(
  plan: Pick<ExecutablePlan, "policies">,
  term: LabelExpr,
): string {
  if (term.variant === "Join") {
    return term.terms.map((part) => readers(plan, part)).filter((name) =>
      name !== "everyone"
    ).join(" and ") ||
      "everyone";
  }
  if (term.variant !== "Declared") return "runtime readers";
  return [...plan.policies.get(term.policy)!.confidentiality.clauses].map(
    (clause) =>
      [...clause.alternatives].map((atom) => {
        const name = Object.entries(atomKinds).find(([, id]) =>
          id === atom.kind
        )?.[0];
        return name + "(" + atom.parameters.map((p) =>
          "value" in p ? String(p.value) : p.variant
        ).join(", ") + ")";
      }).join(" or "),
  ).join(" and ") || "everyone";
}

const writes = new Set([
  "RowSet",
  "FieldSet",
  "RowCreate",
  "RowRemove",
  "RowMoveAfter",
  "CollectionAppend",
  "CollectionRemove",
  "CollectionMove",
  "CollectionInsert",
  "Send",
  "Enqueue",
  "SendVerb",
  "SendMember",
  "InstanceCreate",
  "InstanceCreateRef",
]);

/** Enumerates writes before instruction selection, retaining source locations. */
function sourceWrites(owner: Body, selected: LoweredDeclarations) {
  const { authoring } = selected.symbols;
  const { checker } = authoring;
  const result: ts.Node[] = [];
  walk(owner.body, (node) => {
    if (
      (ts.isPrefixUnaryExpression(node) || ts.isPostfixUnaryExpression(node)) &&
      (node.operator === ts.SyntaxKind.PlusPlusToken ||
        node.operator === ts.SyntaxKind.MinusMinusToken) &&
      parameterPath(checker, node.operand, owner.parameters[1])
    ) {
      result.push(node);
    } else if (
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind >= ts.SyntaxKind.FirstAssignment &&
      node.operatorToken.kind <= ts.SyntaxKind.LastAssignment
    ) {
      if (
        ts.isPropertyAccessExpression(node.left) ||
        ts.isElementAccessExpression(node.left)
      ) result.push(node);
    } else if (ts.isCallExpression(node)) {
      const callee = node.expression;
      if (brand(checker.getTypeAtLocation(callee), "verb", authoring)) {
        result.push(node);
      } else if (
        ts.isPropertyAccessExpression(callee) &&
        [
          "push",
          "set",
          "remove",
          "insert",
          "move",
          "moveAfter",
          "send",
          "enqueue",
        ].includes(callee.name.text)
      ) {
        if (parameterPath(checker, callee.expression, owner.parameters[1])) {
          result.push(node);
        }
      }
    }
  });
  return result;
}

/** Derives sink terms using declaration labels even when a sibling cannot emit. */
export function checkFlows(
  program: ts.Program,
  modules: readonly ts.SourceFile[],
  decide: FlowDecider,
  lineage: Uint8Array,
) {
  const declarations = lowerDeclarations(program, {
    modules,
    lineage,
    updateLock: true,
    handlerState: true,
    linkReferences: true,
  });
  const flows: FlowSite[] = [];
  const diagnostics: ReturnType<typeof analyzeFlows>["diagnostics"] = [];
  const checker = program.getTypeChecker();
  for (const pattern of declarations.symbols.patterns.values()) {
    const body = bodyOf(checker, pattern.call.arguments[0]);
    if (!body) continue;
    let selected;
    try {
      selected = specialize(declarations, pattern.path);
    } catch (error) {
      if (!(error instanceof LoweringError)) throw error;
      continue;
    }
    const projections: Projection[] = [];
    const controls: ts.Expression[] = [];
    forEachReturnExpression(body, (value) => {
      const branches = [...controls];
      for (
        let part: ts.Node = value;
        part !== body.body && part.parent;
        part = part.parent
      ) {
        if (ts.isIfStatement(part.parent)) {
          branches.push(part.parent.expression);
          controls.push(part.parent.expression);
        }
      }
      const record = resolveValue(checker, value);
      if (!ts.isObjectLiteralExpression(record)) return;
      for (const property of record.properties) {
        if (
          !ts.isPropertyAssignment(property) &&
          !ts.isShorthandPropertyAssignment(property)
        ) continue;
        const node = ts.isPropertyAssignment(property)
          ? property.initializer
          : property.name;
        const key = nameOf(property.name);
        const path = key === undefined
          ? undefined
          : childPath(pattern.path, key);
        if (path && selected.symbols.verbByPath.has(path)) continue;
        const output = path === undefined
          ? undefined
          : selected.symbols.exportFieldByPath.get(path) ??
            selected.symbols.exportQueryByPath.get(path);
        projections.push({ node, values: [node], controls: branches, output });
      }
    });
    const report = analyzeFlows({
      modules,
      body,
      pattern,
      selected,
      projections,
      origins: new Map(),
    }, decide);
    for (const flow of report.flows) flows.push(flow);
    for (const diagnostic of report.diagnostics) diagnostics.push(diagnostic);
  }
  return { flows, diagnostics };
}

/** Computes verdicts without modifying executable tables or their label derivations. */
export function analyzeFlows(input: FlowInput, decide: FlowDecider) {
  const { plan: executable, origins, body, pattern, selected, projections } =
    input;
  const plan = executable ?? selected;
  const { symbols } = selected;
  const { checker } = symbols.authoring;
  const sites = executable
    ? instructionSites(executable, origins)
    : new Map<InstructionSite, { operation: Operation; node: ts.Node }>();
  const graph = new Map<
    InstructionSite,
    { location: Location; reads: FlowRead[] }
  >();
  const flows: FlowSite[] = [];
  const diagnostics: (CheckDiagnostic & { severity: "error" | "notice" })[] =
    [];
  const calls = new Map<ts.Node, InstructionSite>();
  for (const [id, { operation, node }] of sites) {
    if (operation.variant === "Call") calls.set(node, id);
  }
  const labels = (input: number | undefined, write = false) => {
    const terms: LabelExpr[] = [];
    const def = input === undefined ? undefined : plan.inputs.get(input);
    const type = def && plan.types[def.ty];
    if (
      !def || def.kind.variant === "Query" ||
      type?.variant === "Reference" && type.kind.variant !== "Collection" ||
      def.default === undefined && type?.variant === "Array"
    ) terms.push(dynamic);
    for (const [target, label] of selected.labels) {
      if (target.variant !== "Input" || target.input !== input) continue;
      if (target.role === "floor" || write && target.role === "ceiling") {
        terms.push(label);
      }
      if (
        !write && target.role === "ceiling" ||
        target.role === "authorizedWriters" || target.role === "requirement"
      ) terms.push(dynamic);
    }
    return join(terms);
  };
  const named = (name: string) =>
    symbols.inputByPath.get(childPath(pattern.path, name));
  const fieldLabels = new Map<ts.Declaration, LabelExpr[]>();
  for (const [target, label] of selected.labels) {
    if (target.variant !== "Field") continue;
    const { relation, field } = target.field;
    const name = [...symbols.rowFieldNames.get(relation) ?? []].find((
      [, slot],
    ) => field === slot)?.[0];
    const property = name &&
      symbols.rowByRelation.get(relation)?.getProperty(name);
    if (!property) continue;
    for (const declaration of property.declarations ?? []) {
      const terms = fieldLabels.get(declaration) ?? [];
      terms.push(target.role === "floor" ? label : dynamic);
      fieldLabels.set(declaration, terms);
    }
  }
  const trace = (
    root: ts.Node,
    kind: FlowRead["kind"],
    owner: Body,
    handler?: number,
  ) => {
    const reads: FlowRead[] = [];
    const active = new Set<ts.Node>();
    const visit = (
      node: ts.Node,
      chain: ts.CallExpression[],
      aliases: Map<ts.Symbol, ts.Expression>,
      observation?: ts.Node,
    ) => {
      if (active.has(node)) return;
      active.add(node);
      const incoming = kind;
      const add = (label: LabelExpr, at = observation ?? node) => {
        const callChain = chain.flatMap((call) => {
          const id = calls.get(call);
          if (!id) return [];
          graph.set(id, { location: location(call), reads: [] });
          return [id];
        });
        reads.push({
          label,
          kind,
          location: location(at),
          calls: chain.map(location),
          callChain,
        });
      };
      try {
        if (ts.isCallExpression(node)) {
          const fn = bodyOf(checker, node.expression);
          if (
            fn && input.modules.includes(fn.getSourceFile()) &&
            !active.has(fn.body)
          ) {
            const next = new Map(aliases);
            fn.parameters.forEach((p, i) => {
              const symbol = symbolAt(checker, p.name);
              if (symbol && node.arguments[i]) {
                next.set(symbol, node.arguments[i]);
              }
            });
            visit(fn.body, [...chain, node], next);
            return;
          }
          if (ts.isPropertyAccessExpression(node.expression)) {
            const member = node.expression;
            const reveal = [
              "find",
              "findIndex",
              "some",
              "every",
              "filter",
              "toSorted",
              "sort",
              "slice",
              "at",
              "includes",
              "reduce",
            ].includes(member.name.text);
            if (handler === undefined) {
              if (
                ["filter", "some", "every", "find", "findIndex"].includes(
                  member.name.text,
                )
              ) kind = "Branch";
              if (["sort", "toSorted"].includes(member.name.text)) {
                kind = "Destination";
              }
            }
            const predicate = node.arguments[0];
            const key = predicate &&
                (ts.isArrowFunction(predicate) ||
                  ts.isFunctionExpression(predicate))
              ? predicate.body
              : node;
            visit(
              member.expression,
              chain,
              aliases,
              reveal ? key : observation,
            );
            for (const arg of node.arguments) visit(arg, chain, aliases);
            return;
          }
        }
        if (ts.isExpression(node)) {
          const state = owner.parameters[handler === undefined ? 0 : 1];
          const path = parameterPath(checker, node, state);
          if (path?.length === 1) {
            const name = handler === undefined
              ? path[0]
              : symbols.selected?.get(handler)?.get(path[0]) ?? path[0];
            const id = named(name);
            add(id === undefined ? dynamic : labels(id));
            return;
          }
          if (
            parameterPath(
              checker,
              node,
              owner.parameters[handler === undefined ? 1 : 2],
            ) ||
            handler !== undefined &&
              parameterPath(checker, node, owner.parameters[0])
          ) {
            add(dynamic);
            return;
          }
          if (ts.isPropertyAccessExpression(node)) {
            for (
              const declaration of symbolAt(checker, node.name)?.declarations ??
                []
            ) {
              const terms = fieldLabels.get(declaration);
              if (terms) add(join(terms), node);
            }
            if (ts.isIdentifier(node.expression)) {
              const symbol = symbolAt(checker, node.expression);
              const actual = symbol && aliases.get(symbol);
              if (
                actual && parameterPath(checker, actual, state)?.length === 0
              ) {
                add(labels(named(node.name.text)));
                return;
              }
            }
            visit(
              node.expression,
              chain,
              aliases,
              node.name.text === "length" ? node : observation,
            );
            return;
          }
          if (ts.isIdentifier(node)) {
            const symbol = symbolAt(checker, node);
            if (!symbol) return;
            const actual = aliases.get(symbol);
            if (actual) {
              visit(actual, chain, aliases, observation ?? node);
              return;
            }
            const decl = symbol.valueDeclaration;
            if (decl && ts.isVariableDeclaration(decl) && decl.initializer) {
              visit(decl.initializer, chain, aliases, observation);
            }
            if (
              decl && ts.isParameter(decl) && ts.isArrowFunction(decl.parent) &&
              decl.parent !== owner && decl.parent.parent &&
              ts.isPropertyAssignment(decl.parent.parent)
            ) add(dynamic);
            return;
          }
        }
        if (ts.isPropertyAssignment(node)) {
          visit(node.initializer, chain, aliases);
          return;
        }
        ts.forEachChild(node, (part) => {
          visit(part, chain, aliases);
        });
      } finally {
        kind = incoming;
        active.delete(node);
      }
    };
    visit(root, [], new Map());
    return reads;
  };
  const report = (
    node: ts.Node,
    kind: FlowSite["kind"],
    site: InstructionSite | undefined,
    paths: FlowRead[][],
    destination: LabelExpr,
  ) => {
    const pairs = paths.map((path) => ({
      source: join(path.map((read) => read.label)),
      destination,
    }));
    const verdicts = decide(plan.policies, pairs);
    if (verdicts.length !== pairs.length) {
      throw new Error("Flow decision count mismatch.");
    }
    const answers = pairs.map(({ source, destination }, i) =>
      declared(plan, source) && declared(plan, destination)
        ? verdicts[i]
        : "NotStatic"
    );
    const refused = answers.indexOf("Refused");
    const verdict = answers.every((v) => v === "Refused")
      ? "Refused"
      : refused >= 0
      ? "Notice"
      : answers.every((v) => v === "Allowed")
      ? "Allowed"
      : "DecideAtRuntime";
    const reads = [
      ...new Map(
        paths.flat().map(
          (r) => [
            r.kind + describe(r.location) + r.calls.map(describe).join(),
            r,
          ],
        ),
      ).values(),
    ];
    const at = location(node);
    flows.push({ location: at, site, kind, verdict, reads, pairs });
    if (site) graph.set(site, { location: at, reads });
    if (refused < 0) return;
    const detail = paths[refused].map((read) =>
      read.kind + " read " + describe(read.location) +
      read.calls.map((call) => " via " + describe(call)).join("")
    ).join(", ");
    diagnostics.push({
      ...at,
      severity: verdict === "Refused" ? "error" : "notice",
      rule: "PLAN-80",
      message: kind + " at " + describe(at) + " refused on " +
        (verdict === "Refused" ? "every path" : "one path") + " because of " +
        detail + ". Source readers include " +
        readers(plan, pairs[refused].source) +
        ". Destination readers include " + readers(plan, destination) + ".",
      rewrite:
        "Choose a destination with the source's readers or decide from a value the destination's readers may read.",
    });
  };
  for (const [handler, factory] of symbols.handlerCalls) {
    const owner = bodyOf(checker, factory.arguments[0]);
    if (!owner) continue;
    const entry = executable?.handlers.get(handler);
    const sinks: {
      site?: InstructionSite;
      node: ts.Node;
      operation?: Operation;
    }[] = entry
      ? [...sites].flatMap(([site, { node, operation }]) =>
        site.function === entry.function && writes.has(operation.variant)
          ? [{ site, node, operation }]
          : []
      )
      : sourceWrites(owner, selected).map((node) => ({ node }));
    for (const { site, node, operation } of sinks) {
      const target =
        ts.isPrefixUnaryExpression(node) || ts.isPostfixUnaryExpression(node)
          ? node.operand
          : ts.isBinaryExpression(node)
          ? node.left
          : ts.isCallExpression(node) &&
              ts.isPropertyAccessExpression(node.expression)
          ? node.expression.expression
          : undefined;
      const path = target &&
        parameterPath(checker, target, owner.parameters[1]);
      const field = path?.[0];
      const input = field
        ? named(symbols.selected?.get(handler)?.get(field) ?? field)
        : undefined;
      let destination = input === undefined ? dynamic : labels(input, true);
      const common: FlowRead[] = [];
      const include = (part: ts.Node, kind: FlowRead["kind"]) => {
        for (const read of trace(part, kind, owner, handler)) common.push(read);
      };
      const branch = (part: ts.Node) => include(part, "Branch");
      for (
        let part = node;
        part !== owner.body && part.parent;
        part = part.parent
      ) {
        const parent = part.parent;
        if (ts.isIfStatement(parent) && parent.expression !== part) {
          branch(parent.expression);
        }
        if (ts.isConditionalExpression(parent) && parent.condition !== part) {
          branch(parent.condition);
        }
        if (
          ts.isForOfStatement(parent) || ts.isSwitchStatement(parent) ||
          ts.isWhileStatement(parent)
        ) branch(parent.expression);
        if (ts.isForStatement(parent) && parent.condition) {
          branch(parent.condition);
        }
        if (
          ts.isBinaryExpression(parent) && parent.right === part &&
          [ts.SyntaxKind.AmpersandAmpersandToken, ts.SyntaxKind.BarBarToken]
            .includes(parent.operatorToken.kind)
        ) branch(parent.left);
        if (ts.isBlock(parent)) {
          for (const prev of parent.statements) {
            if (prev === part) break;
            if (ts.isIfStatement(prev)) {
              let exits = false;
              walk(prev, (child) => {
                if (
                  ts.isReturnStatement(child) || ts.isThrowStatement(child) ||
                  ts.isContinueStatement(child) || ts.isBreakStatement(child)
                ) exits = true;
              });
              if (exits) branch(prev.expression);
            }
            if (
              ts.isExpressionStatement(prev) &&
              ts.isCallExpression(prev.expression)
            ) {
              const helper = bodyOf(checker, prev.expression.expression);
              if (helper) {
                walk(helper.body, (child) => {
                  if (ts.isThrowStatement(child)) branch(prev.expression);
                });
              }
            }
          }
        }
      }
      if (target && input === undefined) {
        include(target, "Destination");
        if (operation?.variant === "RowSet" && entry) {
          const use = [...entry.effects.writes].find((w) =>
            w.field === operation.field
          );
          if (use) {
            destination = join(
              [...selected.labels].flatMap(([t, l]) =>
                t.variant === "Field" && t.field.relation === use.relation &&
                    t.field.field === use.field ||
                  t.variant === "Relation" && t.relation === use.relation
                  ? [l]
                  : []
              ),
            );
          }
        }
      }
      if (
        ts.isBinaryExpression(node) &&
        node.operatorToken.kind !== ts.SyntaxKind.EqualsToken
      ) include(node.left, "Value");
      if (
        ts.isPrefixUnaryExpression(node) || ts.isPostfixUnaryExpression(node)
      ) include(node.operand, "Value");
      const value = ts.isBinaryExpression(node) ? node.right : undefined;
      const values = ts.isCallExpression(node) ? node.arguments : [];
      const read = (v: ts.Node) => trace(v, "Value", owner, handler);
      if (
        operation?.variant === "RowRemove" ||
        operation?.variant === "CollectionMove" ||
        operation?.variant === "CollectionRemove" ||
        operation?.variant === "RowMoveAfter"
      ) { for (const arg of values) include(arg, "Destination"); }
      const alternatives = (
        expr: ts.Expression,
        prefix: FlowRead[],
      ): FlowRead[][] => {
        const actual = unwrap(expr);
        if (!ts.isConditionalExpression(actual)) {
          return [[...prefix, ...read(actual)]];
        }
        const next = [
          ...prefix,
          ...trace(actual.condition, "Branch", owner, handler),
        ];
        return [actual.whenTrue, actual.whenFalse].flatMap((arm) =>
          alternatives(arm, next)
        );
      };
      const paths = value
        ? alternatives(value, common)
        : [[...common, ...values.flatMap(read)]];
      report(node, "Write", site, paths, destination);
    }
  }
  for (const projection of projections) {
    const query = projection.query === undefined
      ? undefined
      : executable?.queries.get(projection.query);
    let site: InstructionSite | undefined;
    for (const { operator: op } of query?.nodes.toReversed() ?? []) {
      const id = "function" in op
        ? op.function
        : op.variant === "Filter"
        ? op.predicate
        : op.variant === "Sort"
        ? op.compare
        : undefined;
      if (id === undefined) continue;
      site = [...sites].findLast(([s]) =>
        s.function === id && !s.blockPath.length
      )?.[0];
      if (site) break;
    }
    const dest = projection.output === undefined
      ? dynamic
      : join([...selected.labels].flatMap(([t, l]) =>
        t.variant === "Output" && t.field === projection.output ? [l] : []
      ));
    const reads = [
      ...projection.values.flatMap((value) => trace(value, "Value", body)),
      ...(projection.controls ?? []).flatMap((value) =>
        trace(value, "Branch", body)
      ),
    ];
    report(
      projection.node,
      projection.output === undefined ? "View" : "Query",
      site,
      [reads],
      dest,
    );
  }
  return { flows, diagnostics, graph };
}
