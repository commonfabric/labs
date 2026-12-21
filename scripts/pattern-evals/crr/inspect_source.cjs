// Parse submitted code as data. Never resolve a package from the submission.
const fs = require("node:fs");
const path = require("node:path");
const { fileURLToPath, pathToFileURL } = require("node:url");
const ts = require(process.argv[2]);
const { files, evaluate } = JSON.parse(fs.readFileSync(0, "utf8"));
const language = "@commonfabric/pattern-language";
const available = new Set(files);
const errors = [];
const graph = new Map();
const tests = [];
const printer = ts.createPrinter({ removeComments: true });

function localFile(file, spec) {
  if (!/^\.\.?\//.test(spec) || /[\\\0\r\n]/.test(spec)) return;
  let rel;
  try {
    const url = new URL(spec, pathToFileURL(path.resolve(file)));
    rel = path.relative(process.cwd(), fileURLToPath(url));
  } catch {
    return;
  }
  if (rel === ".." || rel.startsWith("../") || path.isAbsolute(rel)) return;
  return [rel, rel + ".ts", rel + ".tsx", rel + "/index.ts", rel + "/index.tsx"]
    .find((name) => available.has(name));
}

function bindings(source, moduleNames) {
  const names = new Map();
  for (const st of source.statements) {
    if (
      !ts.isImportDeclaration(st) ||
      !moduleNames.includes(st.moduleSpecifier.text)
    ) continue;
    const clause = st.importClause;
    if (!clause || clause.isTypeOnly) continue;
    if (clause.name) names.set(clause.name.text, "default");
    const named = clause.namedBindings;
    if (!named) continue;
    if (ts.isNamespaceImport(named)) names.set(named.name.text, "*");
    else {for (const entry of named.elements) {
        if (!entry.isTypeOnly) {
          names.set(entry.name.text, (entry.propertyName ?? entry.name).text);
        }
      }}
  }
  return names;
}

function imported(expr, names) {
  if (ts.isIdentifier(expr)) return names.get(expr.text);
  if (
    ts.isPropertyAccessExpression(expr) && ts.isIdentifier(expr.expression) &&
    names.get(expr.expression.text) === "*"
  ) return expr.name.text;
}

// LANG-133 resolves a literal script from the declaring module. The file must
// exist under that exact name, without an extension or index lookup.
function guestScripts(source, names) {
  const scripts = [];
  for (const st of source.statements) {
    if (!ts.isVariableStatement(st)) continue;
    for (const decl of st.declarationList.declarations) {
      const call = decl.initializer &&
        ts.skipOuterExpressions(decl.initializer);
      if (
        !call || !ts.isCallExpression(call) || call.arguments.length !== 1 ||
        imported(call.expression, names) !== "guest"
      ) continue;
      const options = ts.skipOuterExpressions(call.arguments[0]);
      if (!ts.isObjectLiteralExpression(options)) continue;
      const props = options.properties;
      if (
        props.some((p) =>
          !ts.isPropertyAssignment(p) || ts.isComputedPropertyName(p.name)
        )
      ) continue;
      const paths = props.filter((p) => p.name.text === "script");
      if (paths.length !== 1) continue;
      const script = ts.skipOuterExpressions(paths[0].initializer);
      if (
        !ts.isStringLiteral(script) || !/^\.\.?\//.test(script.text) ||
        /[\\\0\r\n:#?]|\/\//.test(script.text)
      ) continue;
      const file = path.join(path.dirname(source.fileName), script.text);
      if (available.has(file) && !/\.tsx?$/.test(file)) scripts.push(file);
    }
  }
  return scripts;
}

function inspect(file) {
  if (graph.has(file)) return;
  const source = ts.createSourceFile(
    file,
    fs.readFileSync(file, "utf8"),
    ts.ScriptTarget.Latest,
    true,
  );
  const names = bindings(source, [language]);
  const info = {
    dependencies: [],
    imports: [],
    runtime: [],
    staticRuntime: [],
    guest: false,
    scripts: guestScripts(source, names),
  };
  graph.set(file, info);
  function error(at, message) {
    const { line, character } = source.getLineAndCharacterOfPosition(at);
    errors.push(`${file}:${line + 1}:${character + 1} ${message}`);
  }
  function check(at, spec) {
    if (
      spec === language || spec === language + "/test" ||
      spec === language + "/guest"
    ) return;
    const local = spec && localFile(file, spec);
    if (!local) {
      return error(
        at,
        "Disallowed import: " + (spec ?? "nonliteral specifier"),
      );
    }
    if (/\.[cm]?[jt]sx?$/i.test(local)) {
      info.dependencies.push(local);
      return local;
    }
  }
  for (const d of source.parseDiagnostics) {
    error(d.start, ts.flattenDiagnosticMessageText(d.messageText, " "));
  }
  // Deno also discovers dependencies from directives in comments.
  const comments = new Set();
  function comment(range) {
    if (comments.has(range.pos)) return;
    comments.add(range.pos);
    const text = source.text.slice(range.pos, range.end);
    for (
      const m of text.matchAll(
        /@(?:jsxImportSource(?:Types)?|deno-types|ts-types)\s*=?\s*["']?([^\s*"'\x60]+)/gi,
      )
    ) {
      check(range.pos, m[1]);
    }
    if (/@import\b|\bimport\s*\(/.test(text) && text.startsWith("/**")) {
      for (
        const m of text.matchAll(/(?:\bfrom\s*|\bimport\s*\(\s*)["']([^"']+)/g)
      ) check(range.pos, m[1]);
    }
  }
  for (
    const ref of [...source.referencedFiles, ...source.typeReferenceDirectives]
  ) check(ref.pos, ref.fileName);
  function visit(node) {
    for (
      const range of ts.getLeadingCommentRanges(source.text, node.pos) ?? []
    ) comment(range);
    for (
      const range of ts.getTrailingCommentRanges(source.text, node.end) ?? []
    ) comment(range);
    let spec;
    if (ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) {
      spec = node.moduleSpecifier;
    } else if (ts.isExternalModuleReference(node)) spec = node.expression;
    else if (ts.isImportTypeNode(node)) {
      spec = node.argument.literal ?? node.argument;
    } else if (ts.isCallExpression(node)) {
      if (node.expression.kind === ts.SyntaxKind.ImportKeyword) {
        spec = node.arguments[0] ?? node;
      }
      if (imported(node.expression, names) === "guest") info.guest = true;
    }
    if (spec) {
      const local = check(
        node.getStart(source),
        ts.isStringLiteralLike(spec) ? spec.text : undefined,
      );
      if (
        local && (ts.isImportDeclaration(node) || ts.isExportDeclaration(node))
      ) {
        info.imports.push(local);
        const clause = node.importClause;
        const items = (clause?.namedBindings ?? node.exportClause)?.elements;
        const onlyTypes = clause?.isTypeOnly || node.isTypeOnly ||
          (!clause?.name && items?.length && items.every((n) => n.isTypeOnly));
        if (!onlyTypes) {
          info.runtime.push(local);
          info.staticRuntime.push(local);
        }
      } else if (local && ts.isCallExpression(node)) {
        // Report guests reached by import() even when native compilation
        // rejects the expression. Keep these modules in the browser check.
        info.runtime.push(local);
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(source);
  if (evaluate && file === "eval.test.tsx") inspectTests(source);
  for (const dep of info.dependencies) inspect(dep);
}

function methods(step, actors) {
  const chain = [];
  while (
    ts.isCallExpression(step) && ts.isPropertyAccessExpression(step.expression)
  ) {
    chain.unshift(step.expression.name.text);
    step = step.expression.expression;
  }
  return { chain, actor: actors.get(step.text) };
}

function inspectTests(source) {
  const main = bindings(source, ["./main.tsx", "./main.ts"]);
  const helpers = bindings(source, [language + "/test"]);
  if (!main.size) {
    errors.push(
      "Evaluator must import a pattern binding from ./main.tsx or ./main.ts",
    );
  }
  for (const st of source.statements) {
    if (
      !ts.isVariableStatement(st) ||
      !st.modifiers?.some((m) => m.kind === ts.SyntaxKind.ExportKeyword)
    ) continue;
    for (const decl of st.declarationList.declarations) {
      const name = decl.name.getText(source);
      const call = decl.initializer;
      if (
        !call || !ts.isCallExpression(call) ||
        imported(call.expression, helpers) !== "test" ||
        call.arguments[0]?.text !== name
      ) {
        errors.push(name + ": expected a matching exported test");
        continue;
      }
      const fn = call.arguments[1];
      const body = fn &&
        (ts.isArrowFunction(fn) || ts.isFunctionExpression(fn)) && fn.body;
      const statements = body && ts.isBlock(body) ? body.statements : [];
      const actors = new Map();
      let applied = false;
      for (const s of statements) {
        if (!ts.isVariableStatement(s)) continue;
        for (const d of s.declarationList.declarations) {
          const init = d.initializer;
          if (!init || !ts.isCallExpression(init)) continue;
          const expr = init.expression;
          if (imported(expr, main)) applied = true;
          if (!ts.isPropertyAccessExpression(expr)) continue;
          if (expr.name.text === "session") {
            actors.set(d.name.text, actors.get(expr.expression.text));
          } else if (
            ["owner", "reader", "writer", "sender", "stranger"].includes(
              expr.name.text,
            )
          ) {
            actors.set(d.name.text, init.arguments[0]?.text);
          }
        }
      }
      if (!applied) errors.push(name + ": must apply the imported pattern");
      const last = statements.at(-1);
      const array = last && ts.isReturnStatement(last) && last.expression &&
        ts.skipParentheses(last.expression);
      const steps = array && ts.isArrayLiteralExpression(array)
        ? array.elements.map((e) => methods(ts.skipParentheses(e), actors))
        : [];
      const observation = ({ chain }) =>
        chain.some((m) => ["sees", "lacks", "returns", "refused"].includes(m));
      if (!steps.some(observation)) {
        errors.push(name + ": return steps with at least one assertion");
      }
      const lastObservation = steps.map(observation).lastIndexOf(true);
      const replayActors = steps.slice(0, lastObservation + 1)
        .filter(({ chain }) =>
          !chain.includes("refused") &&
          chain.some((m) =>
            ["sends", "reviews", "presses", "fills"].includes(m)
          )
        )
        .map((step) => step.actor);
      tests.push({
        name,
        replayActors,
        body: body && printer.printNode(ts.EmitHint.Unspecified, body, source),
      });
    }
  }
  if (!tests.length) errors.push("No exported evaluator tests");
}

function reachable(roots, edges = "imports") {
  const seen = new Set(roots);
  for (const file of seen) {
    for (const dep of graph.get(file)[edges]) seen.add(dep);
  }
  return seen;
}

const modules = files.filter((file) => /\.(?:[cm]?[jt]s|[jt]sx)$/.test(file));
for (const file of modules) inspect(file);
const entry = graph.has("main.tsx") ? "main.tsx" : "main.ts";
const roots = graph.has(entry) ? [entry] : [];
const testFiles = new Set(modules.filter((file) => /\.test\.tsx?$/.test(file)));
const native = reachable([...roots, ...testFiles]);
const contracts = new Set();
for (const file of reachable(roots, "staticRuntime")) {
  if (testFiles.has(file)) continue;
  for (const script of graph.get(file).scripts) {
    contracts.add(path.join(path.dirname(script), "contract.ts"));
  }
}
function shared(file) {
  return contracts.has(file) ||
    (path.basename(file) === "contract.ts" &&
      available.has(path.join(path.dirname(file), "guest.js")));
}
// A submission has one pattern entry. Keep auxiliary modules that neither
// the pattern nor its tests load under the offline workspace check.
// Evaluation removes the builder's tests. Their private helpers no longer
// have an importer, and there is no browser check in the evaluator phase.
const browser = evaluate
  ? []
  : modules.filter((file) => !native.has(file) || shared(file));
for (const file of reachable(browser, "dependencies")) {
  if (native.has(file) && !shared(file)) {
    const hint = path.basename(file) === "contract.ts"
      ? "Place contract.ts beside the declared guest script."
      : "Share contract.ts instead.";
    errors.push(`Browser code imports native module ${file}. ${hint}`);
  }
}
console.log(
  JSON.stringify({
    errors,
    guest: [...reachable(roots, "runtime")].some((file) =>
      graph.get(file).guest
    ),
    browser,
    tests,
  }),
);
