/**
 * Checks the runtime's production sources for application names
 * (SERVER-6) and host adapters for signs of interpreting executable plans.
 * The rules match source text, including comments and string literals.
 */

import { walkSync } from "@std/fs";
import { join, relative } from "@std/path";

const root = join(import.meta.dirname!, "..");
const crates = [
  "cf",
  "client",
  "address",
  "fetch",
  "cose",
  "identity",
  "kernel",
  "ir",
  "oplib",
  "verify",
  "compiler",
  "reference",
  "store",
  "exec",
  "abi",
  "protocol",
  "wasm",
  "server",
];
const packageRoots = [
  ...crates.map((crate) => `runtime/core/${crate}/src`),
  "runtime/client/src",
];
const shellRoots = ["runtime/lib-shell/src/row", "runtime/shell/src/row"];

// A pattern reference's home and a renderer's list are generic concepts.
// Match the distinctive names and literal application keys.
const names = [
  /lunch[-_ ]?poll|topics|fabri[-_ ]?chat|mixed[-_ ]?(?:board|list)/i,
  /Home[A-Z]|\bHOME\b/,
  /home[-_ ]?(?:overview|item[-_ ]?shelf|favorites)/i,
  /votes|voters|favorites|showSummaries|defaultAppUrl|discoveryTags|userTags/i,
  /\b(?:PROFILES|OPTIONS|CONTROL|COMMENTS|LINKS|MENTIONS|COUNTERS|MESSAGES)\b/,
  /["'`](?:home|profiles|options|control|comments|links|mentions|counters|messages)["'`]/i,
  /["'`](?:managed|shared|selection|directory|titles|reactions)["'`]/i,
];

const commonRules = [
  ...names,
  /ssa[-_ ]?slots?|\bslots?\s*(?:\[\s*\d|[!=]==?\s*\d|\.get\(\s*\d)/i,
];

// The verifier, evaluator and scalar ABI projection work with instructions
// directly. Hosts receive handles and must leave function bodies to the core.
const host =
  /^runtime\/(?:client|(?:lib-)?shell\/src\/row|core\/(?:cf|client|address|identity|server|wasm|protocol|abi\/src\/browser))\//;
const hostRules = [
  ...commonRules,
  /(?:interpret|evaluate|execute)_?plan\b|\bssa\b/i,
  /\b(?:ValueId|Instruction|Operation|Exit|Op)\s*(?:\(|::)/,
  /\.\s*(?:instructions|opcode|op|ops|blocks)\b/,
  /\.\s*functions\s*(?:\[|\.\s*(?:get|iter|values|entries|at)\b)/,
  /\b(?:match|switch)\s*\(?\s*(?:slot|instruction|opcode|op)\b/,
];

/** Reads the selected host trees, failing if any is missing or empty. */
export function* hostSources(
  roots: readonly string[] = packageRoots,
): Generator<[string, string]> {
  for (const directory of roots) {
    let found = false;
    for (
      const entry of walkSync(join(root, directory), { includeDirs: false })
    ) {
      if (!entry.isFile) {
        throw new Error(`Unexpected source link ${entry.path}`);
      }
      found = true;
      yield [
        relative(root, entry.path).replaceAll("\\", "/"),
        Deno.readTextFileSync(entry.path),
      ];
    }
    if (!found) throw new Error(`Empty source directory ${directory}`);
  }
}

/** Throws with the location and matched text of a host boundary violation. */
export function checkHostBoundary(sources: Iterable<[string, string]>): number {
  let count = 0;
  for (const [path, text] of sources) {
    count++;
    // The compiler manifest lists linked artifacts under "links". Match every
    // other occurrence, including a second literal in the same file.
    let source = path === "runtime/core/compiler/src/cli.rs"
      ? text.replace(/^([ \t]*)"links": links,$/m, "$1links: links,")
      : text;
    // The CLI locates files under the operating system home directory.
    if (path.startsWith("runtime/core/cf/src/")) {
      source = source.replaceAll('env::var_os("HOME")', "env::var_os()")
        .replaceAll('"Missing HOME"', '"Missing environment variable"');
    }
    // An HTTP method shares its spelling with an application key.
    if (path === "runtime/core/server/src/http.rs") {
      source = source.replaceAll("Method::OPTIONS", "Method::PREFLIGHT");
    }
    // The wire operation to create a personal space carries a boolean flag.
    if (path === "runtime/core/client/src/calls.rs") {
      source = source.replace('"home":home,', "home:home,");
    }
    // A session request to create a space carries the same flag.
    if (path === "runtime/core/cf/src/session.rs") {
      source = source.replace('flag(message, "home")', "flag(message)");
    }
    // Only the numeric index in the cf-map declaration shares this workload key.
    if (path === "runtime/core/compiler/src/table.rs") {
      source = source.replace(
        /("cf-map",\s*"CFMap",\s*vec!\[\s*)\("selection", "\?number"\)/,
        '$1("", "?number")',
      );
    }
    // The cf-code-editor component binds display labels through its `profiles` prop.
    if (path === "runtime/core/compiler/src/types/jsx.rs") {
      source = source.replace('"profiles".into(),', '"".into(),');
    }
    if (path === "runtime/core/verify/src/plan/viewer.rs") {
      source = source.replace('b"highlights" | b"profiles"', 'b"highlights"');
    }
    // Retirement reads the home space's lists that SPACE-24 names.
    if (path === "runtime/core/cf/src/retire.rs") {
      source = source
        .replace('first_texts(client, home, "profiles")', "first_texts()")
        .replace("a row of `profiles`", "a row of the other");
    }
    // The patterns of these tests wish for a value of the person's Home, and the
    // language names that source with the same word (LANG-113).
    if (path === "runtime/core/server/src/directory/remote/tests.rs") {
      source = source.replaceAll('Wish<string,"home",', "Wish<string,,");
    }
    if (path === "runtime/client/src/bindings/collaborative.ts") {
      source = source.replace('case "profiles":', 'case "":');
    }
    const rules = host.test(path) ? hostRules : commonRules;
    for (const rule of rules) {
      const match = rule.exec(source);
      if (!match) continue;
      const line = source.slice(0, match.index).split("\n").length;
      const reason = names.includes(rule)
        ? "workload name"
        : "plan interpretation";
      throw new Error(`${path}:${line} forbidden ${reason} \`${match[0]}\``);
    }
  }
  return count;
}

if (import.meta.main) {
  const roots = [...packageRoots, ...shellRoots];
  const count = checkHostBoundary(hostSources(roots));
  console.log(
    `Checked ${count} files in ${roots.length} source trees for SERVER-6.`,
  );
}
