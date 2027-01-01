/** Runs T-LANG-20 against the strict TypeScript oracle and the native checker. */

import ts from "typescript";

import { authoringMatrix } from "./authoring-matrix.ts";
import { generatedPrograms } from "./generated.ts";
import type { HarnessFixture } from "./fixtures.ts";
import { createHarnessProgram } from "./program.ts";
import { stdlibContexts, stdlibMatrix } from "./stdlib-matrix.ts";
import { surveyFixtures } from "./survey.ts";
import { syntaxMatrix } from "./syntax-matrix.ts";

import typing from "../../../../runtime/core/compiler/tests/fixtures/typing.json" with {
  type: "json",
};

const jsx = Deno.readTextFileSync(
  new URL("../../src/dom.d.ts", import.meta.url),
);
function planKind(c: ts.TypeChecker, t: ts.Type): string {
  const f = ts.TypeFlags;
  // A generic local can retain T even when T's constraint has members.
  if (t.flags & f.TypeParameter) return "Type parameter";
  const alias = t.aliasSymbol?.name ?? t.getSymbol()?.name;
  if (c.isTupleType(t)) return "Record";
  if (alias === "CurrentPrincipal") return "CurrentPrincipal";
  if (alias === "PerRowRef" || alias === "PatternRef" || alias === "Pattern") {
    return "PatternRef";
  }
  if (alias === "Available") return "Available";
  const brand = (name: string) =>
    t.getProperties().some((p) => p.name.startsWith("__@" + name + "@"));
  if (alias === "Verb" || brand("verb")) return "Verb";
  if (alias === "InstanceRef" || brand("instance")) return "InstanceRef";
  if (t.isIntersection() && brand("scope")) {
    const base = t.types.find((x) => c.isArrayType(x));
    if (base) return "Array";
  }
  if (
    alias === "Collection" ||
    t.isIntersection() && t.getProperty("moveBefore") && t.getProperty("remove")
  ) return "Collection";
  if (alias === "Writable") return "FieldRef";
  if (alias === "Principal") return "Principal";
  if (alias === "Vector") return "Vector";
  if (alias === "JSXElement" || alias === "Element") return "Template";
  if (alias === "Map" || alias === "Set" || alias === "RegExp") return alias;
  if (alias === "RegExpMatchArray" || alias === "RegExpExecArray") {
    return "RegExp match";
  }
  if (alias === "Uint8Array") return "Bytes";
  if (t.flags & f.StringLike) return "String";
  if (t.flags & f.NumberLike) return "Number";
  if (t.flags & f.BooleanLike) return "Bool";
  if (t.flags & f.BigIntLike) return "Int";
  if (t.flags & (f.Void | f.Undefined)) return "Unit";
  if (t.flags & f.Null) return "Nullable";
  if (t.flags & f.Unknown) return "Opaque";
  if (t.isUnion()) {
    if (t.types.some((x) => x.flags & f.Undefined)) return "Optional";
    if (t.types.some((x) => x.flags & f.Null)) return "Nullable";
    return t.types.every((x) => x.isStringLiteral()) ? "Enum" : "Union";
  }
  if (c.isArrayType(t)) return "Array";
  const sig = t.getCallSignatures()[0];
  if (sig) {
    return sig.getReturnType().getProperties().some((p) =>
        p.name.startsWith("__@verb")
      )
      ? "Handler"
      : "Function";
  }
  if (
    t.getSymbol()?.declarations?.some((d) =>
      ts.isInterfaceDeclaration(d) &&
      !["/search.ts", "/authoring.ts"].includes(d.getSourceFile().fileName)
    )
  ) {
    return "Row";
  }
  return "Record";
}
// Scope, default, and policy markers describe storage, including on
// individual members of a distributed union. Compare the underlying values.
function valueType(t: ts.Type): ts.Type {
  if (!t.isIntersection()) return t;
  const values = t.types.filter((member) =>
    !member.getProperties().some((p) =>
      p.name === "__ct_cfc__" || p.name.startsWith("__@scope@") ||
      p.name.startsWith("__@wish@") ||
      p.name.startsWith("__@defaultValue@")
    )
  );
  return values.length === 1 ? values[0] : t;
}

function shape(
  c: ts.TypeChecker,
  t: ts.Type,
  seen = new Set<ts.Type>(),
  tagged = false,
): string {
  t = valueType(t);
  const kind = planKind(c, t);
  // A recursive row can recur through the same optional wrapper. Preserve
  // that wrapper and stop at the row, as the native shape does.
  if (seen.has(t) && kind !== "Optional") return kind;
  const part = (child: ts.Type) => shape(c, child, new Set(seen).add(t));
  if (c.isTupleType(t)) {
    const fields = c.getTypeArguments(t as ts.TypeReference).map((item, i) =>
      `"${i}":${part(item)}`
    );
    return `Record{${fields.join(",")}}`;
  }
  if (kind === "Array" || kind === "Collection") {
    return kind + "<" + part(t.getNumberIndexType()!) + ">";
  }
  if (kind === "Record" && t.getSymbol()?.name === "Headers") {
    // The plan keeps the listed headers as fields that `get` reads.
    const [names] = c.getTypeArguments(t as ts.TypeReference);
    const fields = (names.isUnion() ? names.types : [names]).flatMap((name) =>
      name.isStringLiteral() ? [name.value] : []
    );
    return `Record{${
      fields.sort().map((name) => JSON.stringify(name) + ":Optional<String>")
        .join(",")
    }}`;
  }
  if (kind === "Record" || kind === "Row") {
    const fields = t.getProperties().filter((x) => !x.name.startsWith("__@"))
      .sort((a, b) => a.name < b.name ? -1 : a.name > b.name ? 1 : 0)
      .map((p) => {
        const ty = c.getTypeOfSymbol(p);
        return JSON.stringify(p.name) + ":" +
          (tagged && ty.isStringLiteral()
            ? JSON.stringify(ty.value)
            : part(ty));
      });
    return kind + "{" + fields.join(",") + "}";
  }
  if (t.isUnion() && (kind === "Optional" || kind === "Nullable")) {
    const value = c.getNonNullableType(t);
    const nullable = t.types.some((x) => x.flags & ts.TypeFlags.Null)
      ? value.flags & ts.TypeFlags.Never
        ? "Nullable"
        : "Nullable<" + part(value) + ">"
      : part(value);
    return kind === "Optional" ? "Optional<" + nullable + ">" : nullable;
  }
  if (t.isUnion() && (kind === "Union" || kind === "Enum")) {
    const types = t.types.map(valueType);
    if (types.every((x) => x.isStringLiteral())) {
      return "Enum<" + types.map((x) =>
        JSON.stringify(x.value)
      ).sort().join(",") + ">";
    }
    // TypeScript expands boolean into true and false inside a union.
    const members = new Set(
      types.map((x) =>
        x.isStringLiteral()
          ? JSON.stringify(x.value)
          : shape(c, x, new Set(seen).add(t), true)
      ),
    );
    if (members.size === 1 && members.has("Bool")) return "Bool";
    return kind + "<" + [...members].sort().join(",") + ">";
  }
  if (["FieldRef", "Set", "Map"].includes(kind)) {
    return kind + "<" +
      c.getTypeArguments(t as ts.TypeReference).map(part).join(",") + ">";
  }
  return kind;
}
const cases = new Map<string, HarnessFixture>();
for (const [name, fixture] of Object.entries(surveyFixtures)) {
  cases.set(name, fixture);
}
for (
  const file of [
    "survey/topics/ui.tsx",
    "test/authoring-types.tsx",
    "test/authoring-controls.tsx",
    "test/authoring-patterns.tsx",
  ]
) {
  cases.set(file, {
    file: "/" + file,
    source: Deno.readTextFileSync(
      new URL("../../" + file, import.meta.url),
    ),
  });
}
for (const [i, c] of syntaxMatrix.entries()) {
  cases.set("syntax-" + i, c.test.fixture);
}
for (const [i, c] of authoringMatrix.entries()) {
  cases.set("authoring-" + i, c.test.fixture);
}
for (const c of stdlibMatrix) {
  cases.set(c.owner + "." + c.member, c.test.fixture);
}
for (const [n, c] of Object.entries(stdlibContexts)) {
  cases.set("stdlib-" + n, c.fixture);
}
for (const [i, c] of [...generatedPrograms()].entries()) {
  cases.set("generated-" + i, c.fixture);
}
for (const [group, tests] of Object.entries(typing)) {
  for (const [i, [, source]] of tests.entries()) {
    cases.set("typing-" + group + "-" + i, { source });
  }
}
const child = new Deno.Command("cargo", {
  args: [
    "run",
    "--offline",
    "--locked",
    "--quiet",
    "--example",
    "agreement",
  ],
  cwd: new URL("../../../../runtime/core/", import.meta.url),
  stdin: "piped",
  stdout: "piped",
}).spawn();
const writer = child.stdin.getWriter();
const output = child.output();
const enc = new TextEncoder();
for (const { file = "/fixture.tsx", source, modules } of cases.values()) {
  const inputs = Object.fromEntries(
    Object.entries({ ...modules, [file]: source }).map((
      [k, v],
    ) => [k.replace(/^\//, ""), v]),
  );
  await writer.write(
    enc.encode(JSON.stringify([file.replace(/^\//, ""), inputs]) + "\n"),
  );
}
await writer.close();
const result = await output;
if (!result.success) throw new Error("native checker failed");
const responses = new TextDecoder().decode(result.stdout).trim().split("\n");
const unresolved: string[] = [];
// These probes deliberately use operators, arities, mutations or regular
// expressions that strict TypeScript allows. A new rejection anywhere else requires review.
const typeErrors = new Set([
  "syntax-18",
  "syntax-43",
  // It compares a value of type `unknown` (LANG-142).
  "syntax-60",
  "stdlib-array length assignment",
  "stdlib-number bitwise operator",
  "stdlib-parseInt without radix",
  "stdlib-JSON replacer",
  "stdlib-a computed group number",
  "stdlib-regexp backreference",
  "stdlib-regexp lookbehind",
]);
// TypeScript consumes the @ts-expect-error directives of the controls and
// patterns fixtures. The native checker stops at the first error in each: the
// invalid tone, and the row without an issuer. The board survey, the loop over
// property names, the label and the mutating collection probe also have specific
// native diagnostics.
const rejections = new Map([
  ["test/authoring-controls.tsx", {
    rule: "Type error",
    message: "String is not assignable to Enum",
    line: 65,
    column: 16,
  }],
  ["test/authoring-patterns.tsx", {
    rule: "Type error",
    message: "missing required row field `issuer`",
    line: 25,
    column: 15,
  }],
  ["mixed-board", {
    rule: "Unresolved type",
    message: "object is outside LANG-100, write a record type or JSX.Element",
    line: 399,
    column: 32,
  }],
  ["syntax-48", {
    rule: "LANG-35",
    message: "`for … in` is not supported",
    line: 1,
    column: 41,
  }],
  ["syntax-50", {
    rule: "LANG-35",
    message: "a label is not supported",
    line: 1,
    column: 19,
  }],
  ["stdlib-bulk collection rewrites", {
    rule: "EFFECT-21",
    message: "`.reverse()` mutates in place.",
    line: 2,
    column: 79,
  }],
]);
let compared = 0;
let accepted = 0, strict = 0, bad = 0;
for (const [name, { file = "/fixture.tsx", source, modules }] of cases) {
  const p = createHarnessProgram(source, file, {
    ...modules,
    "/jsx.d.ts": jsx,
  });
  const errors = [...p.getSyntacticDiagnostics(), ...p.getSemanticDiagnostics()]
    .filter((d) =>
      d.file?.fileName === file ||
      Object.hasOwn(modules ?? {}, d.file?.fileName ?? "")
    );
  const response = JSON.parse(responses.shift()!);
  if (!errors.length) strict++;
  if (response.Analyzed) {
    accepted++;
    const checker = p.getTypeChecker();
    for (
      const [filename, m] of Object.entries<{ types: Record<string, string> }>(
        response.Analyzed.analysis,
      )
    ) {
      const sf = p.getSourceFile("/" + filename)!;
      const compare = (node: ts.Node) => {
        const offset = enc.encode(sf.text.slice(0, node.getStart())).length;
        const actual = m.types[offset];
        if (!actual) {
          bad++;
          console.error("MISSING", name, node.getText());
          return;
        }
        const type = checker.getTypeAtLocation(node);
        const expected = shape(checker, type);
        if (actual !== expected) {
          bad++;
          console.error(
            "MISMATCH",
            name,
            node.getText().slice(0, 60),
            actual,
            expected,
            checker.typeToString(type).slice(0, 100),
          );
        }
        compared++;
      };
      const visit = (n: ts.Node) => {
        if (ts.isVariableDeclaration(n) && ts.isIdentifier(n.name)) {
          compare(n.name);
        }
        if (
          ts.isFunctionDeclaration(n) || (ts.isInterfaceDeclaration(n) ||
              ts.isTypeAliasDeclaration(n)) && !n.typeParameters
        ) compare(n.name ?? n);
        if (
          ts.isCallExpression(n) && n.typeArguments &&
          checker.getResolvedSignature(n)?.declaration?.getSourceFile()
              .fileName === "/authoring.ts"
        ) n.typeArguments.forEach(compare);
        if (
          ts.isExpressionWithTypeArguments(n) && ts.isHeritageClause(n.parent)
        ) compare(n);
        ts.forEachChild(n, visit);
      };
      visit(sf);
    }

    if (errors.length) {
      bad++;
      console.error(
        "FALSE ACCEPT",
        name,
        errors.map((d) => d.code),
        source.slice(0, 200),
      );
    }
  } else if (!errors.length) {
    for (const d of response.Rejected) {
      const expected = rejections.get(name);
      if (
        expected && d.rule === expected.rule &&
        d.message.startsWith(expected.message) && d.line === expected.line &&
        d.column === expected.column && d.file === file.replace(/^\//, "")
      ) {
        rejections.delete(name);
      } else if (d.rule === "Unresolved type") {
        unresolved.push([name, d.file, d.line, d.column, d.message].join("\t"));
      } else if (
        d.rule !== "Type error" ||
        !(name.startsWith("typing-") || typeErrors.delete(name))
      ) {
        console.error("Unexpected rejection", name, d);
        bad++;
      }
    }
  } else if (file.includes("survey") || file.includes("authoring-")) {
    console.error(name, errors.map((d) => [d.code, d.messageText]));
    bad++;
  }
  if (name.startsWith("generated-") && !response.Analyzed) bad++;
}
const record = new URL(
  "../../../../runtime/core/compiler/tests/fixtures/unresolved.tsv",
  import.meta.url,
);
const report = ["case\tfile\tline\tcolumn\tUnresolved type", ...unresolved, ""]
  .join("\n");
if (Deno.args.includes("--record")) Deno.writeTextFileSync(record, report);
else {
  const recorded = Deno.readTextFileSync(record);
  if (report !== recorded) {
    const [then, now] = [recorded, report].map((text) =>
      new Set(text.split("\n"))
    );
    throw new Error(
      [
        "Review the changed Unresolved type list with --record",
        ...[...then.difference(now)].map((line) => `- ${line}`),
        ...[...now.difference(then)].map((line) => `+ ${line}`),
      ].join("\n"),
    );
  }
}
console.log({
  unresolved: unresolved.length,
  total: cases.size,
  compared,
  strict,
  accepted,
  bad,
});
const missing = [...typeErrors, ...rejections.keys()];
if (missing.length) console.error("Missing expected rejection", missing);
if (bad || responses.length || missing.length) {
  throw new Error("T-LANG-20 disagreement");
}
