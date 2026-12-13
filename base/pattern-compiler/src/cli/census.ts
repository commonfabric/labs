/**
 * Counts the compiler's results on trusted local sources. Run with --cfcheck
 * for the repository corpus, or pass files and directories. --json retains
 * the source locations of all refusals. Plain evaluation runs authored JS.
 */

import { assertEquals } from "@std/assert";
import { parseArgs } from "@std/cli/parse-args";
import { dirname, fromFileUrl, join, relative, resolve } from "@std/path";

import ts from "typescript";

import { utf8Compare } from "@commonfabric/text/utf8";

import { runNativePlan } from "../../test/harness/native.ts";
import { fixtureView, runPlainProbe } from "../../test/harness/plain-module.ts";
import {
  containingBody,
  isBody,
  resolveValue,
  symbolAt,
  Symbols,
  walk,
} from "../check/symbols.ts";
import { createPatternProgram } from "../lower/source.ts";
import {
  type CheckDiagnostic,
  type CompiledPattern,
  compilePattern,
  type EffectSummary,
  encodeExecutablePlan,
  type FlowDecider,
  loadFlowDecider,
  type TemplateNode,
} from "../mod.ts";

const root = fromFileUrl(new URL("../../../../", import.meta.url));

/** Reads the same registered trees and exclusions as the repository task. */
async function corpus() {
  // The task loads the runtime. Keep it outside the compiler's module graph.
  const command = new Deno.Command(Deno.execPath(), {
    cwd: root,
    args: [
      "eval",
      `
      import { collectAllPatternFiles, PATTERN_TREES, REPO_ROOT } from "./tasks/pattern-files.ts";
      console.log(JSON.stringify({
        files: await collectAllPatternFiles(REPO_ROOT),
        roots: PATTERN_TREES.map(tree => tree.directory)
      }));
    `,
    ],
    stderr: "inherit",
  });
  const result = await command.output();
  if (!result.success) throw new Error("Cannot enumerate the cfcheck corpus.");
  const manifest: { files: string[]; roots: string[] } = JSON.parse(
    new TextDecoder().decode(result.stdout),
  );
  return manifest;
}

/** Includes relative imports even when the caller selected only an entry. */
function sources(paths: string[]) {
  const files: Record<string, string> = {};
  function visit(path: string) {
    if (Object.hasOwn(files, path)) return;
    const text = files[path] = Deno.readTextFileSync(path);
    for (const { fileName } of ts.preProcessFile(text, true).importedFiles) {
      if (!fileName.startsWith(".")) continue;
      const base = resolve(dirname(path), fileName);
      for (const suffix of ["", ".ts", ".tsx", "/index.ts", "/index.tsx"]) {
        const candidate = base + suffix;
        try {
          if (!Deno.statSync(candidate).isFile) continue;
        } catch (error) {
          if (error instanceof Deno.errors.NotFound) continue;
          throw error;
        }
        if (/\.tsx?$/.test(candidate)) visit(candidate);
        break;
      }
    }
  }
  for (const path of paths) visit(path);
  return files;
}

/** Loads the compiler's flow decision from the pinned kernel build. */
async function kernel() {
  const result = await new Deno.Command("cargo", {
    cwd: join(root, "runtime/core"),
    args: [
      "build",
      "--locked",
      "--quiet",
      "--release",
      "--target",
      "wasm32-unknown-unknown",
      "-p",
      "commonfabric-core-wasm",
      "--message-format=json",
    ],
    stderr: "inherit",
  }).output();
  if (!result.success) throw new Error("Kernel build failed.");
  for (
    const line of new TextDecoder().decode(result.stdout).trim().split("\n")
  ) {
    const artifact = JSON.parse(line);
    if (artifact.target?.name === "commonfabric_core_wasm") {
      const path = artifact.filenames.find((file: string) =>
        file.endsWith(".wasm")
      );
      if (path) return loadFlowDecider(await Deno.readFile(path));
    }
  }
  throw new Error("Missing flow kernel.");
}

/** Groups compiler diagnostics by rule and syntax at the reported span. */
function breakdown(
  program: ts.Program,
  file: ts.SourceFile,
  diagnostics: readonly CheckDiagnostic[],
) {
  const counts: Record<string, number> = {};
  const members: Record<string, number> = {};
  const symbols = new Symbols(program);
  const { checker } = symbols;
  const spans = new Map<string, ts.Node>();
  const passed = new Set<ts.Node>();
  const authority = new Set<ts.Node>();
  let keys = 0, lists = 0, bodies = 0;
  walk(file, (node) => {
    if (isBody(node)) bodies++;
    spans.set(node.getStart() + ":" + node.getEnd(), node);
    if (!ts.isCallExpression(node)) return;
    const member = symbols.libraryMember(
      symbolAt(checker, resolveValue(checker, node.expression)),
    );
    if (member === "Array.join" || member === "ReadonlyArray.join") lists++;
    if (
      member === "JSON.stringify" && node.arguments[0] &&
      checker.isArrayType(checker.getTypeAtLocation(node.arguments[0]))
    ) lists++;
  });
  for (const d of diagnostics) {
    if (d.file !== file.fileName) continue;
    const node = spans.get(d.start.offset + ":" + d.end.offset);
    const key = node ? d.rule + "/" + ts.SyntaxKind[node.kind] : d.rule;
    counts[key] = (counts[key] ?? 0) + 1;
    if (!node) continue;
    if (d.rule === "PLAN-63") {
      const member = symbols.libraryMember(symbolAt(checker, node));
      if (!member) {
        throw new Error("Missing compiler library symbol at " + d.file);
      }
      members[member] = (members[member] ?? 0) + 1;
    }
    if (d.rule === "LANG-32") {
      const call = ts.findAncestor(
        node,
        (n) => ts.isCallExpression(n) && symbols.callName(n) === "handler",
      );
      authority.add(call ?? node);
    }
    if (d.rule === "LANG-16") passed.add(containingBody(node) ?? node);
    if (d.rule === "LANG-9" || d.rule === "LANG-53") {
      const value = ts.isJsxAttribute(node)
        ? node.initializer
        : ts.isComputedPropertyName(node)
        ? node.expression
        : node;
      const expression = value && ts.isJsxExpression(value)
        ? value.expression
        : value;
      if (
        expression &&
        checker.getTypeAtLocation(expression).flags & ts.TypeFlags.StringLike
      ) keys++;
    }
  }
  return {
    counts,
    members,
    bodies,
    keys,
    lists,
    authority: authority.size,
    passed: passed.size,
  };
}

/** Counts redirections and applications only where lowering produced evidence. */
function loweredSites(artifacts: CompiledPattern[]) {
  if (!artifacts.length) {
    return { redirected: null, derived: null, through: null };
  }
  const redirected = new Set<string>(),
    through = new Set<number>(),
    derived = new Set<string>();
  const children = new Map(artifacts.map((a) => [a.name, a]));
  for (const { plan, links } of artifacts) {
    for (const [id, h] of plan.handlers) {
      if (h.effects.writesThroughParameters.size) through.add(id);
    }
    for (const query of plan.queries.values()) {
      for (const input of query.inputs) {
        if (input.variant !== "Override") {
          continue;
        }
        const { relation, field } = input.field;
        const type = plan.relations.get(relation)?.fields.get(field)?.ty.ty;
        if (
          type !== undefined && plan.types[type].variant !== "Reference"
        ) redirected.add(relation + "." + field);
      }
    }
    for (const [id, application] of plan.subPlans) {
      if (application.mode.variant !== "PerRow") continue;
      const child = children.get(links.get(id) ?? "");
      const query = plan.queries.get(application.mode.query)!;
      if (
        child && [...child.plan.handlers.values()].some((h) => h.state.size) &&
        query.nodes[query.output.node].operator.variant !== "Scan"
      ) derived.add(application.site.toHex());
    }
  }
  return {
    redirected: redirected.size,
    derived: derived.size,
    through: through.size,
  };
}

/** Checks each authored module once even when multiple roots import it. */
export async function census(
  files: Readonly<Record<string, string>>,
  entries = Object.keys(files),
  flowDecider?: FlowDecider,
) {
  const paths = [...new Set(entries)].sort(utf8Compare);
  if (!paths.length) {
    throw new Error("The census requires at least one source file.");
  }
  const modules = [];
  for (const path of paths) {
    const program = createPatternProgram(files, path);
    const file = program.getSourceFile(
      path.startsWith("/") ? path : "/" + path,
    )!;
    const compiled = compilePattern(program, { flowDecider });
    const errors = compiled.diagnostics.filter((d) => d.severity === "error");
    const { counts, members, bodies, ...sites } = breakdown(
      program,
      file,
      errors,
    );
    const dependencies = new Set(
      errors.filter((d) => d.file !== file.fileName).map((d) => d.file),
    );
    const imported: Record<string, number> = {};
    for (const dependency of dependencies) {
      const source = program.getSourceFile(dependency);
      if (!source) throw new Error("Missing diagnostic source " + dependency);
      const { counts: classes } = breakdown(program, source, errors);
      for (const [key, value] of Object.entries(classes)) {
        imported[key] = (imported[key] ?? 0) + value;
      }
    }
    if (dependencies.size) counts["dependency"] = dependencies.size;
    const artifacts = compiled.accepted
      ? [compiled, ...compiled.children.values()]
      : [];
    let verified = 0, compared = 0;
    const failures: string[] = [];
    for (const artifact of artifacts) {
      let stage = "verify";
      try {
        await runNativePlan({ plan: artifact.planBytes.toHex(), runs: [] });
        verified++;
        stage = "plain";
        await compare(program, file.fileName, artifact);
        compared++;
      } catch (error) {
        counts[stage] = (counts[stage] ?? 0) + 1;
        failures.push(artifact.name + " " + stage + " " + String(error));
      }
    }
    const accepted = artifacts.length > 0 && compared === artifacts.length;
    modules.push({
      path,
      bodies,
      imported,
      accepted,
      plans: artifacts.length,
      verified,
      compared,
      counts,
      members,
      sites: { ...sites, ...loweredSites(artifacts) },
      errors,
      failures,
    });
  }
  return modules;
}

/** Renders reproducible counts independently of checkout and output paths. */
export function report(
  modules: Awaited<ReturnType<typeof census>>,
  directories: string[],
) {
  const lines = ["## Compiler results", ""];
  const totals: Record<string, number> = {};
  const table = [];
  let bodies = 0, accepted = 0, compiled = 0, verified = 0, compared = 0;
  for (const m of modules) {
    bodies += m.bodies;
    accepted += Number(m.accepted);
    compiled += Number(m.plans > 0);
    verified += Number(m.plans > 0 && m.verified === m.plans);
    compared += Number(m.plans > 0 && m.compared === m.plans);
    for (const [kind, count] of Object.entries(m.counts)) {
      const rule = kind.split("/")[0];
      totals[rule] = (totals[rule] ?? 0) + count;
    }
    const counts = (values: Record<string, number>) =>
      Object.entries(values).sort(([a], [b]) => utf8Compare(a, b)).map((
        [k, v],
      ) => k + "=" + v).join(", ") || "-";
    const { keys, lists, authority, redirected, passed, through, derived } =
      m.sites;
    table.push(
      [
        relative(root, m.path),
        m.accepted ? "accepted" : "rejected",
        m.bodies,
        m.plans,
        m.verified,
        m.compared,
        keys,
        lists,
        authority,
        redirected ?? "n/a",
        passed,
        through ?? "n/a",
        derived ?? "n/a",
        counts(m.members),
        counts(m.counts),
        counts(m.imported),
      ].join("\t"),
    );
  }
  return [
    ...lines,
    `Of ${modules.length} modules with ${bodies} executable bodies, ${compiled} compiled, ${verified} passed verification, ${compared} passed plain evaluation, ${accepted} were accepted and ${
      modules.length - accepted
    } were rejected.`,
    "",
    "### Diagnostics by rule",
    "",
    "```text",
    ...Object.entries(totals).sort(([a, x], [b, y]) =>
      y - x || utf8Compare(a, b)
    ).map(([k, v]) => k + " " + v),
    "```",
    "",
    "### Modules",
    "",
    "Body counts come from the checker for each source file alone. The compiler checks relative dependencies when lowering an entry. Diagnostics count errors in the module itself. Dependency counts give the number of imported files reporting errors. The last column breaks down those errors separately so the rule totals count local diagnostics once. V and JS count plans that passed Rust verification and plain evaluation respectively. Acceptance requires both checks for every emitted plan.",
    "",
    "Keys count string-typed key expressions reported by LANG-9 or LANG-53. Lists count calls resolved to Array.join, ReadonlyArray.join or JSON.stringify on arrays. These include display formatting. Authority counts handler sites reported by LANG-32. Passed counts bodies reported by LANG-16. Unsupported members come from PLAN-63.",
    "",
    "Redirected counts distinct override inputs on fields without reference types. Through counts emitted handlers with writes through parameters. Derived counts applications with child handler state over a per-row query ending in an operator other than Scan. These plan counts are unavailable (n/a) when lowering emitted no plan. The figures describe compiler evidence. The checker cannot infer the purpose of arbitrary strings or detect runtime redirections from source alone.",
    "",
    "```text",
    "Module\tVerdict\tBodies\tPlans\tV\tJS\tKeys\tLists\tAuthority\tRedirected\tPassed\tThrough\tDerived\tUnsupported members\tDiagnostic/syntax counts\tImported diagnostics",
    ...table,
    "```",
    "",
    "## Directories read",
    "",
    "```text",
    ...directories,
    "```",
  ].join("\n");
}

/** Collects explicit input trees or the complete cfcheck selection. */
async function main() {
  const { _, cfcheck, json } = parseArgs(Deno.args, {
    boolean: ["cfcheck", "json"],
  });
  const directories = new Set<string>();
  const paths = new Set<string>();
  function scan(path: string, include: boolean) {
    directories.add(relative(root, path) || ".");
    for (const entry of Deno.readDirSync(path)) {
      const file = join(path, entry.name);
      if (entry.isDirectory) scan(file, include);
      if (include && entry.isFile && /\.tsx?$/.test(file)) paths.add(file);
    }
  }
  if (cfcheck) {
    if (_.length) throw new Error("Choose --cfcheck or explicit paths.");
    const manifest = await corpus();
    for (const path of manifest.roots) scan(join(root, path), false);
    for (const path of manifest.files) paths.add(join(root, path));
  }
  for (const arg of _) {
    const path = resolve(String(arg));
    if (Deno.statSync(path).isDirectory) scan(path, true);
    else paths.add(path);
  }
  if (!paths.size) {
    throw new Error("The census requires at least one source file.");
  }
  const files = sources([...paths]);
  for (const path of Object.keys(files)) {
    directories.add(relative(root, dirname(path)) || ".");
  }
  const dirs = [...directories].sort(utf8Compare);
  const modules = await census(files, [...paths], await kernel());
  console.log(
    json
      ? JSON.stringify({ directories: dirs, modules })
      : report(modules, dirs),
  );
}

/** Supplies deterministic values on both sides of the probe boundary. */
function sample(artifact: CompiledPattern, ty: number) {
  const type = artifact.plan.types[ty];
  switch (type.variant) {
    case "Array":
      return [];
    case "Number":
      return 7;
    case "Bool":
      return true;
    case "String":
      return "sample";
    case "Principal":
      return "fixture-owner";
    case "Optional":
    case "Unit":
      return null;
    case "Enum":
      return type.cases.keys().next().value;
    default:
      throw new Error("Missing probe for " + type.variant);
  }
}

/**
 * Runs the emitted queries with the native fixture's full library and viewer
 * context. Its handler mode reports every query after a turn. A separate
 * read-only probe turn leaves each authored row and query intact.
 */
async function execute(
  artifact: CompiledPattern,
  inputs: Record<number, unknown>,
) {
  const { plan, lock, name } = artifact;
  if (!plan.queries.size) throw new Error("No executable query to compare.");
  const bindings: Record<number, object> = {};
  const rows = [];
  for (const [path, relation] of Object.entries(lock.relations.active)) {
    if (
      !path.startsWith("entry#" + name + "/") || !plan.relations.has(relation)
    ) continue;
    const fields: Record<number, unknown> = {};
    for (const [key, field] of Object.entries(lock.fields[relation].active)) {
      const input = lock.exports.active["input:entry#" + name + "." + key];
      if (!(input in inputs)) continue;
      if (inputs[input] != null) fields[field] = inputs[input];
      bindings[input] = { relation, id: 1, field };
    }
    rows.push({ relation, id: 1, fields });
  }
  for (const query of plan.queries.values()) {
    for (const { source } of query.parameters) {
      if (source.variant === "Viewer" || source.variant === "CurrentDate") {
        continue;
      }
      if (source.variant !== "Input" || !(source.input in bindings)) {
        throw new Error("Missing probe for query parameter " + source.variant);
      }
    }
  }
  const types = [...plan.types],
    functions = [...plan.functions],
    handlers = new Map(plan.handlers);
  const argumentRowType = types.push({ variant: "Row", fields: new Map() }) - 1;
  const result = types.push({ variant: "Unit" }) - 1;
  const parameters = [argumentRowType];
  const signature = types.push({ variant: "Signature", parameters, result }) -
    1;
  const effects: EffectSummary = {
    reads: {
      queries: new Set(),
      relations: new Set(),
      fields: new Set(),
      throughParameters: new Map(),
      inputs: new Set(),
    },
    writes: new Set(),
    writesThroughParameters: new Map(),
    creates: new Set(),
    createsInstances: new Set(),
    removes: new Set(),
    sends: new Set(),
    effects: new Set(),
    context: new Set(),
  };
  const index = functions.push({
    kind: { variant: "Handler" },
    signature,
    locals: [],
    body: {
      parameters,
      result: undefined,
      instructions: [],
      exit: { variant: "Return", value: undefined },
    },
    effects,
    calls: new Set(),
    resultLabel: { variant: "Dynamic" },
  }) - 1;
  let handler = 0;
  while (handlers.has(handler)) handler++;
  handlers.set(handler, {
    argumentRowType,
    result,
    function: index,
    effects,
    state: new Map(),
    exportedVerb: undefined,
    bound: false,
  });
  const bytes =
    encodeExecutablePlan({ ...plan, types, functions, handlers }).bytes;
  const [answer] = await runNativePlan<
    {
      queries: Record<number, Record<number, unknown>[]>;
      fault: string | null;
    }[]
  >({
    plan: bytes.toHex(),
    rows,
    handlerRuns: [{ handler, args: [{}], bindings, ingress: 1 }],
  }, "exec");
  if (answer.fault !== null) throw new Error(answer.fault);
  return new Map(
    [...plan.queries.keys()].map((id) => [id, answer.queries[id]]),
  );
}

/** Compares exported results and rendered text on the same empty collections. */
async function compare(
  program: ts.Program,
  entry: string,
  artifact: CompiledPattern,
) {
  const { name, plan, lock } = artifact;
  const state: Record<string, unknown> = {};
  const inputs: Record<number, unknown> = {};
  const prefix = "input:entry#" + name + ".";
  const decode = (ty: number, value: unknown) => {
    const type = plan.types[ty];
    return type.variant === "Enum"
      ? type.cases.get(Number(value))
      : value === null
      ? undefined
      : value;
  };
  for (const [path, id] of Object.entries(lock.exports.active)) {
    const input = plan.inputs.get(id);
    if (!path.startsWith(prefix) || !input || input.kind.variant !== "Value") {
      continue;
    }
    const value = inputs[id] = sample(artifact, input.ty);
    state[path.slice(prefix.length)] = decode(input.ty, value);
  }
  const expected = runPlainProbe(program, entry, {
    name,
    inputs: () => ({ args: [state, { viewer: "fixture-owner", utcDay: 0 }] }),
  });
  if (!expected || typeof expected !== "object") {
    throw new Error("Missing authored result.");
  }
  const actual = await execute(artifact, inputs);
  let observations = 0;
  for (const [id, output] of plan.interface.outputs) {
    const rows = actual.get(plan.views.get(id)!.query)!;
    const field = output.fields.get(id)!;
    assertEquals(rows.length, 1);
    assertEquals(
      decode(field.ty.ty, rows[0][field.field]),
      Reflect.get(expected, output.name.current),
    );
    observations++;
  }
  for (const { query, name } of plan.interface.queries.values()) {
    assertEquals(actual.get(query), Reflect.get(expected, name.current));
    observations++;
  }
  const rootView = plan.views.get(0);
  if (rootView?.template !== undefined) {
    const rows = actual.get(rootView.query)!;
    assertEquals(rows.length, 1);
    const render = (id: number, row: Record<number, unknown>): string => {
      const { root, holes } = plan.templates.get(id)!;
      const hole = (key: number) => {
        const h = holes.get(key)!;
        return decode(h.ty, row[h.field]);
      };
      function visit(node: TemplateNode): string {
        switch (node.variant) {
          case "Text":
            return node.value;
          case "Hole":
            return text(hole(node.hole));
          case "Element":
          case "Component":
          case "Fragment":
            return node.children.map(visit).join("");
          case "Region": {
            const arm = node.arms.get(Number(hole(node.selector))) ??
              node.default;
            return arm === undefined ? "" : render(arm, row);
          }
          case "List":
            return actual.get(plan.views.get(node.view)!.query)!.map((item) =>
              render(node.item, item)
            ).join("");
          default:
            throw new Error("Missing comparison for " + node.variant);
        }
      }
      return visit(root);
    };
    assertEquals(
      render(rootView.template, rows[0]),
      text(fixtureView(expected)),
    );
    observations++;
  }
  if (!observations) throw new Error("No public observation to compare.");
}

/** Projects a plain JSX tree onto its visible text. */
function text(value: unknown): string {
  if (Array.isArray(value)) return value.map(text).join("");
  if (value && typeof value === "object" && "props" in value) {
    const props = value.props;
    if (props && typeof props === "object") {
      return text(Reflect.get(props, "children"));
    }
  }
  if (typeof value === "boolean" || value == null) return "";
  return String(value);
}
if (import.meta.main) await main();
