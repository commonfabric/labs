#!/usr/bin/env -S deno run --allow-read --allow-run=git

/**
 * Fails when the runtime's claim about which Contextual Flow Control
 * specification it implements stops being true.
 *
 * The specification lives in the private `commonfabric/specs` repository, and
 * what this public repository commits of it is the spec snapshot at
 * `tasks/spec-snapshot.json`: the specs commit,
 * every section number, and one hash per pseudocode function. Against that
 * snapshot, and against the runner kernel manifest, this holds six things:
 *
 * 1. **The manifest matches the snapshot.** Every manifest row names a
 *    function the snapshot defines in the section the row says, and every
 *    function the snapshot defines in a section some row names is a row or a
 *    recorded companion. A manifest row that is `exact` or `adapted` names a
 *    kernel file that exports the function under a `@spec` header agreeing
 *    with the row and the snapshot; a `missing` row names a function the
 *    kernel does not export.
 * 2. **The kernel is pinned and pure.** Every function a file under
 *    `runtime/runner/src/cfc/kernel/` exports carries a `@spec` header whose
 *    hash is the snapshot's for that function, and the file's value imports
 *    reach only other kernel files: a type import is erased before anything
 *    runs and is allowed from anywhere, and nothing else from outside the
 *    kernel executes. The ledger files, {@link KERNEL_LEDGER_FILES}, are
 *    exempt from the header rule and held to the import rule.
 * 3. **Every `§` citation in the CFC sources, {@link CITATION_SOURCE}, names
 *    a section the snapshot has.** A citation written on purpose to something else is
 *    recorded in {@link EXEMPTIONS}, naming the file, the citation and why;
 *    an entry whose file no longer writes its citation is reported too.
 * 4. **`SPEC-PENDING` markers stay under budget and name their ruling.** At
 *    most {@link SPEC_PENDING_BUDGET} markers across the files the CFC rule
 *    governs, {@link GOVERNED_SOURCE}, each on a line naming a
 *    `commonfabric/specs` pull request.
 * 5. **A `missing` row's runtime symbols are there.** Every symbol a row's
 *    `decidedToday` names is declared at the top level of the file it
 *    names, so a function that moves takes its row with it.
 *
 * 6. **Rust kernel decisions have pinned headers and confined imports.**
 *    Public functions under `runtime/core/kernel/src/decisions/` name the
 *    same functions and digests as the snapshot. Those modules may import
 *    the kernel's label data types and use the Rust prelude.
 *
 * What it does not check: that a kernel function's body matches its block,
 * which is equivalence the hash makes reviewable and review decides; that a
 * citation names the section its comment means, since a renumbering that
 * lands on another existing section passes; and the second number of a
 * range such as `§7.3-7`, which is not written with its own `§`.
 *
 * The exemption list is in this file rather than in the sources because an
 * exemption a scanned file could state is one that file could forge.
 *
 * Usage: deno task check-cfc-correspondence
 */

import { dirname, fromFileUrl } from "@std/path";
import ts from "typescript";
import {
  type Companion,
  COMPANIONS,
  CRITICAL_SECTIONS,
  MANIFEST,
  type ManifestRow,
} from "@commonfabric/runner/cfc/kernel/manifest";
import {
  parseSpecHeaders,
  type SpecHeader,
} from "@commonfabric/runner/cfc/kernel/spec-header";

import { SNAPSHOT_PATH, type SpecSnapshot } from "./cfc-spec-snapshot.ts";
import { repositoryFiles } from "./repository-files.ts";

const REPO_ROOT = dirname(dirname(fromFileUrl(import.meta.url)));

/** The kernel directory, repository-relative, with its trailing slash. */
export const KERNEL_DIR = "runtime/runner/src/cfc/kernel/";

const RUST_HARNESS = /^runtime\/core\/harness\/[^/]+\/(?:src|tests)\/.*\.rs$/;

const RUST_DECISIONS = /^runtime\/core\/kernel\/src\/decisions\/.*\.rs$/;

/**
 * The files under the kernel directory that are the ledger rather than kernel
 * functions: the manifest, the header format, and the snapshot. They carry no
 * `@spec` header, and are held to the import rule like any kernel file.
 */
export const KERNEL_LEDGER_FILES: ReadonlySet<string> = new Set([
  `${KERNEL_DIR}manifest.ts`,
  `${KERNEL_DIR}spec-header.ts`,
]);

/**
 * The most `SPEC-PENDING` markers the governed files may hold at once. Set
 * by the CFC owner (2026-10-30: three was too low to let labs changes land
 * while their rulings wait).
 */
export const SPEC_PENDING_BUDGET = 40;

/**
 * The memory package's CFC sources: the release authority and the label-field
 * table, which the store and the runtime both decide by, and the store's
 * envelope admission.
 */
const MEMORY_CFC_SOURCE: readonly RegExp[] = [
  /^runtime\/memory\/v2\/cfc-[^/]*\.ts$/,
  /^runtime\/memory\/v2\/envelope-admission\.ts$/,
];

/**
 * Sources governed by the correspondence procedure, including the Rust
 * kernel and its store, executor, ABI and reference interpreter callers. The TypeScript
 * paths follow the CFC rule in `.claude/rules/cfc.md`.
 */
export const GOVERNED_SOURCE: readonly RegExp[] = [
  RUST_HARNESS,
  /^(?:base\/pattern-compiler|runtime\/row-client)\/src\/.*\.tsx?$/,
  /^runtime\/core\/(?:(?:kernel|server|compiler|verify)\/src|store\/src\/labels)\/.*\.rs$/,
  /^runtime\/core\/(?:reference|exec|abi)\/.*\.rs$/,
  /^runtime\/runner\/src\/cfc\/.*\.tsx?$/,
  /^runtime\/runner\/src\/cfc\.ts$/,
  /^runtime\/runner\/test\/cfc[^/]*\.test\.tsx?$/,
  /^runtime\/runner\/test\/cfc\/.*\.tsx?$/,
  /^runtime\/html\/src\/worker\/(?:reconciler|display-fit|display-fit-atoms)\.ts$/,
  /^runtime\/cf-harness\/src\/cfc-[^/]*\.ts$/,
  /^runtime\/cf-harness\/src\/contracts\/cfc-[^/]*\.ts$/,
  /^runtime\/cf-harness\/src\/sandbox\/runsc-cfc-result\.ts$/,
  /^runtime\/cf-harness\/console\/display-ceiling\.ts$/,
  ...MEMORY_CFC_SOURCE,
  /^runtime\/memory\/test\/v2-(?:cfc-[^/]*|envelope-admission)\.test\.ts$/,
];

/**
 * The CFC sources whose `§` citations are held to the snapshot: the runner's
 * CFC sources, the Rust kernel decisions and the memory package sources the store
 * shares with the runtime.
 */
export const CITATION_SOURCE: readonly RegExp[] = [
  RUST_HARNESS,
  RUST_DECISIONS,
  /^runtime\/runner\/src\/cfc\/.*\.tsx?$/,
  /^runtime\/runner\/src\/cfc\.ts$/,
  ...MEMORY_CFC_SOURCE,
];

/** Whether `path` is one the CFC rule governs. */
export function isGovernedSource(path: string): boolean {
  return GOVERNED_SOURCE.some((pattern) => pattern.test(path));
}

/** The pull request a marker has to name. */
const SPECS_PULL_REQUEST =
  /https:\/\/github\.com\/commonfabric\/specs\/pull\/\d+/;

/** One citation a named file writes on purpose to something other than a spec section. */
export interface Exemption {
  /** Repository-relative path of the file that writes it. */
  file: string;

  /** The citation as written, `§` included. */
  citation: string;

  /** Why that file writes a citation the snapshot does not resolve. */
  reason: string;
}

/**
 * Every `§` citation in {@link CITATION_SOURCE} that names something other
 * than a section of the specification, on purpose.
 */
export const EXEMPTIONS: readonly Exemption[] = [
  {
    file: "runtime/memory/v2/cfc-anchors-label.ts",
    citation: "§7.7.4",
    reason: "cites the memory-v2 specification, " +
      "docs/history/specs/memory-v2/07-op-views-and-annotations.md, where the " +
      "engine's labeling of moved anchors is arranged",
  },
  {
    file: "runtime/runner/src/cfc/schema-merge.ts",
    citation: "§8.15.13",
    reason: "the write-policy merge cites the section " +
      "https://github.com/commonfabric/specs/pull/52 adds, and the merge in it " +
      "https://github.com/commonfabric/specs/pull/96 adds, neither of which " +
      "the pinned snapshot (specs#88's head) holds; its SPEC-PENDING marker " +
      "names specs#96",
  },
  {
    file: "runtime/runner/src/cfc/schema-merge.ts",
    citation: "§8.15.6.1",
    reason: "the write-policy merge cites the section " +
      "https://github.com/commonfabric/specs/pull/96 adds, which the pinned " +
      "snapshot (specs#88's head) does not hold; its SPEC-PENDING marker names " +
      "that pull request",
  },
  {
    file: "runtime/runner/src/cfc/claim-preservation.ts",
    citation: "§8.15.6.1",
    reason: "the keep rule's matching of write-policy alternatives cites the " +
      "section https://github.com/commonfabric/specs/pull/96 adds, which the " +
      "pinned snapshot (specs#88's head) does not hold; its SPEC-PENDING " +
      "marker names that pull request",
  },
  {
    file: "runtime/runner/src/cfc/claim-preservation.ts",
    citation: "§8.15.13",
    reason: "the keep rule's write-policy admission cites the section " +
      "https://github.com/commonfabric/specs/pull/52 adds, and the carve-out " +
      "in it https://github.com/commonfabric/specs/pull/96 adds, neither of " +
      "which the pinned snapshot (specs#88's head) holds; its SPEC-PENDING " +
      "marker names specs#96",
  },
];

/** A file this check reads. */
export interface SourceFile {
  /** Repository-relative path. */
  path: string;

  /** The file as written. */
  text: string;
}

/** Something the check reports. */
export interface Finding {
  /** Repository-relative path of the file the finding is about. */
  file: string;

  /** 1-based line within that file, where the finding has one. */
  line?: number;

  /** What is wrong. */
  message: string;
}

/**
 * Everything the check reads, gathered by `gatherInput` and given to the pure
 * core.
 */
export interface CheckInput {
  snapshot: SpecSnapshot;
  manifest: readonly ManifestRow[];
  companions: readonly Companion[];

  /** The sections whose every function is a row or a companion. */
  criticalSections: readonly { file: string; section: string }[];

  /** Every TypeScript file under the kernel directory. */
  kernelFiles: readonly SourceFile[];

  /** Rust modules with pinned pure decisions. */
  rustDecisionFiles?: readonly SourceFile[];

  /** Every source file whose `§` citations are held to the snapshot. */
  citationFiles: readonly SourceFile[];
  exemptions: readonly Exemption[];

  /** Every governed file a marker may sit in. */
  markerFiles: readonly SourceFile[];
  budget: number;

  /**
   * Each file a `missing` row's `decidedToday` names, by its path under
   * `runtime/runner/src/`, as the row writes it; `undefined` text for one
   * that does not exist.
   */
  decidedFiles: ReadonlyMap<string, string | undefined>;
}

/** The 1-based line number holding `index` in `text`. */
function lineAt(text: string, index: number): number {
  let line = 1;
  for (
    let i = text.indexOf("\n");
    i !== -1 && i < index;
    i = text.indexOf("\n", i + 1)
  ) {
    line++;
  }
  return line;
}

/** Keys a snapshot function, row or companion by file, section and name. */
export function functionKey(
  entry: { file: string; section: string; name: string },
): string {
  return JSON.stringify([entry.file, entry.section, entry.name]);
}

/** Keys a section by file and number. */
function sectionKey(entry: { file: string; section: string }): string {
  return JSON.stringify([entry.file, entry.section]);
}

//
// Reading a kernel file
//

/** One function a kernel file exports, with the doc comment above it. */
export interface ExportedFunction {
  name: string;

  /** The text of the doc comment directly above the declaration, or `null`. */
  comment: string | null;

  /** Offset of the declaration in the file. */
  at: number;
}

/**
 * An exported function declaration at the start of a line: `export function`,
 * `export async function`, or an `export const` whose initializer is an arrow
 * function, with or without `async`. A parameter list may nest parentheses
 * one deep, and a return type may sit between it and the `=>`; a `const`
 * whose initializer merely opens with a parenthesis, such as a cast, is not a
 * function.
 */
const EXPORTED_FUNCTION =
  /^export\s+(?:async\s+)?function\s*\*?\s+([A-Za-z_$][\w$]*)|^export\s+const\s+([A-Za-z_$][\w$]*)(?::[^\n]*?)?\s*=\s*(?:async\s*)?(?:\((?:[^()]|\([^()]*\))*\)(?:\s*:[^=\n]*?)?|[A-Za-z_$][\w$]*)\s*=>/gm;

/**
 * An `export { … }` list with no `from` clause, which exports declarations
 * of this module under their own or another name.
 */
const EXPORT_LIST = /^export\s*\{([^}]*)\}\s*;?[ \t]*$/gm;

/** The doc comment ending directly above offset `at` in `source`, or `null`. */
function docCommentAbove(source: string, at: number): string | null {
  const before = source.slice(0, at).replace(/\s+$/, "");
  if (!before.endsWith("*/")) return null;
  const open = before.lastIndexOf("/**");
  return open === -1 ? null : before.slice(open + 3, before.length - 2);
}

/**
 * Every function `source` exports, each with the doc comment that ends on the
 * line above its declaration. Two shapes are seen: the declarations
 * `EXPORTED_FUNCTION` states, and a name in an `export { … }` list whose
 * declaration in this file is a `function` or an arrow `const`, under the
 * name the list exports it as. A `const` whose arrow sits behind a cast, or
 * a name re-exported from another module, is not seen.
 */
export function exportedFunctions(source: string): ExportedFunction[] {
  const found: ExportedFunction[] = [];
  for (const match of source.matchAll(EXPORTED_FUNCTION)) {
    const name = match[1] ?? match[2];
    found.push({
      name,
      comment: docCommentAbove(source, match.index),
      at: match.index,
    });
  }
  for (const list of source.matchAll(EXPORT_LIST)) {
    for (const entry of list[1].split(",")) {
      const binding =
        /^\s*(?:type\s+)?([A-Za-z_$][\w$]*)(?:\s+as\s+([A-Za-z_$][\w$]*))?\s*$/
          .exec(entry);
      if (binding === null || /^\s*type\s/.test(entry)) continue;
      const [, local, alias] = binding;
      const declaration = new RegExp(
        `^(?:async\\s+)?function\\s*\\*?\\s+${local}\\b|^const\\s+${local}\\b(?:[^\\n]*?)=\\s*(?:async\\s*)?(?:\\((?:[^()]|\\([^()]*\\))*\\)(?:\\s*:[^=\\n]*?)?|[A-Za-z_$][\\w$]*)\\s*=>`,
        "m",
      ).exec(source);
      if (declaration === null) continue;
      found.push({
        name: alias ?? local,
        comment: docCommentAbove(source, declaration.index),
        at: declaration.index,
      });
    }
  }
  return found.sort((a, b) => a.at - b.at);
}

/**
 * The three ways a module reaches another for its value: an `import`
 * declaration that is not `import type` and whose bindings are not all
 * marked `type` inline, bare imports included; an `export` list or
 * `export *` with a `from` clause, under the same two conditions; and an
 * `import(...)` expression, wherever it sits. Each pattern captures the
 * bindings clause, where there is one, and then the specifier.
 */
const VALUE_IMPORTS = [
  /^import\s+(?!type\s)(?:([^"']*?)\s+from\s+)?["']([^"'\n]+)["']/gm,
  /^export\s+(?!type\s)(\*(?:\s+as\s+[\w$]+)?|\{[^}]*\})\s+from\s+["']([^"'\n]+)["']/gm,
  /\bimport\s*\(()\s*["']([^"'\n]+)["']\s*\)/g,
];

/**
 * Whether a bindings clause is a braces list every one of whose bindings
 * carries an inline `type`, which TypeScript erases whole.
 */
function allBindingsTyped(clause: string | undefined): boolean {
  if (clause === undefined) return false;
  const list = /^\{([^}]*)\}$/.exec(clause.trim());
  if (list === null) return false;
  const bindings = list[1].split(",").map((b) => b.trim()).filter((b) =>
    b !== ""
  );
  return bindings.length > 0 && bindings.every((b) => /^type\s/.test(b));
}

/** Every specifier a file reaches for its value, with where, in file order. */
export function valueImports(
  source: string,
): { specifier: string; at: number }[] {
  const found: { specifier: string; at: number }[] = [];
  for (const pattern of VALUE_IMPORTS) {
    for (const match of source.matchAll(pattern)) {
      if (allBindingsTyped(match[1])) continue;
      found.push({ specifier: match[2], at: match.index });
    }
  }
  return found.sort((a, b) => a.at - b.at);
}

/**
 * Whether `specifier` stays inside the kernel directory.
 *
 * The specifier is percent-decoded before its segments are read, so an
 * encoded `..` (`./%2e%2e/prepare.ts`) is the parent reference it resolves
 * to, not a sibling whose name happens to contain a percent sign. A specifier
 * that does not decode, or that uses a backslash as a separator, is treated
 * as leaving the kernel: the rule errs toward reporting.
 */
function staysInKernel(specifier: string): boolean {
  let decoded: string;
  try {
    decoded = decodeURIComponent(specifier);
  } catch {
    return false;
  }
  if (decoded.includes("\\")) return false;
  return decoded.startsWith("./") &&
    !decoded.split("/").some((segment) => segment === "..");
}

//
// The check
//

/** One function the kernel exports, by its header. */
interface KernelExport {
  /** Repository-relative path of the exporting file. */
  file: string;

  header: SpecHeader;
}

/**
 * The header rule over one kernel file, against the snapshot. `seen` is
 * keyed by the header's chapter file, section and name, so that two
 * functions sharing a name in different sections are two exports and the
 * same block exported twice is a finding.
 */
function kernelFileFindings(
  file: SourceFile,
  byKey: ReadonlyMap<string, SpecSnapshot["functions"][number]>,
  seen: Map<string, KernelExport>,
): Finding[] {
  const findings: Finding[] = [];
  for (const { specifier, at } of valueImports(file.text)) {
    if (staysInKernel(specifier)) continue;
    findings.push({
      file: file.path,
      line: lineAt(file.text, at),
      message: `imports \`${specifier}\`, which is outside the kernel; a ` +
        "kernel function takes no transaction, reads no dial and calls no " +
        "hook, and a value it needs from outside is declared inside the kernel",
    });
  }
  if (KERNEL_LEDGER_FILES.has(file.path)) return findings;
  for (const { name, comment, at } of exportedFunctions(file.text)) {
    const line = lineAt(file.text, at);
    const headers = comment === null ? [] : parseSpecHeaders(comment);
    if (headers.length !== 1) {
      findings.push({
        file: file.path,
        line,
        message: headers.length === 0
          ? `\`${name}()\` carries no \`@spec\` header`
          : `\`${name}()\` carries ${headers.length} \`@spec\` headers`,
      });
      continue;
    }
    const header = headers[0];
    if (header.name !== name) {
      findings.push({
        file: file.path,
        line,
        message: `\`${name}()\` carries a header for \`${header.name}\``,
      });
      continue;
    }
    const recorded = byKey.get(functionKey(header));
    if (recorded === undefined) {
      findings.push({
        file: file.path,
        line,
        message: `\`${name}()\` names ${header.file} §${header.section}, ` +
          "where the snapshot defines no such function",
      });
    } else if (recorded.sha256 !== header.sha256) {
      findings.push({
        file: file.path,
        line,
        message: `\`${name}()\` was derived from a block whose hash is now ` +
          `${recorded.sha256.slice(0, 12)}…; re-derive it from ` +
          `${header.file} §${header.section} and update the header`,
      });
    }
    const elsewhere = seen.get(functionKey(header));
    if (elsewhere !== undefined) {
      findings.push({
        file: file.path,
        line,
        message: `\`${name}()\` is also exported by ${elsewhere.file}; a ` +
          "kernel function has one home",
      });
      continue;
    }
    seen.set(functionKey(header), { file: file.path, header });
  }
  return findings;
}

/** Check pinned exports and the narrow lexical dependency boundary of Rust decisions. */
function rustDecisionFindings(
  files: readonly SourceFile[],
  byKey: ReadonlyMap<string, SpecHeader>,
): Finding[] {
  const findings: Finding[] = [];
  const dataType =
    "(?:Atom|Clause|Confidentiality|IntegrityAtom|IntegrityCheck|IntegrityPattern|Label|Principal|Writer)";
  const dataImport = new RegExp(
    String
      .raw`^use super::(?:${dataType}|\{\s*${dataType}(?:,\s*${dataType})*,?\s*\});$`,
  );
  for (const file of files) {
    const lines = file.text.split("\n");
    let doc: string[] = [];
    for (const [offset, raw] of lines.entries()) {
      const line = raw.trimStart();
      if (line.startsWith("///")) {
        doc.push(line.slice(3).trim());
        continue;
      }
      const code = line.split("//", 1)[0].trimEnd();
      if (
        /^(?:pub(?:\([^)]*\))?\s+)?(?:use|extern\s+crate)\b/.test(code)
          ? !dataImport.test(code)
          : /\b(?:std|crate)\s*::/.test(code) ||
            (file.path.endsWith("/decisions/mod.rs") &&
              /\bsuper\s*::/.test(code))
      ) {
        findings.push({
          file: file.path,
          line: offset + 1,
          message:
            "A Rust kernel decision reaches outside its allowed data types",
        });
      }
      const declaration = /^pub(?:\([^)]+\))? (?:const )?fn (\w+)/.exec(line);
      if (declaration) {
        const [_, name] = declaration;
        const headers = parseSpecHeaders(doc.join("\n"));
        const normalize = (name: string) =>
          name.replaceAll("_", "").toLowerCase();
        const header = headers[0];
        if (
          headers.length !== 1 ||
          normalize(header.name) !== normalize(name) ||
          byKey.get(functionKey(header))?.sha256 !== header.sha256
        ) {
          findings.push({
            file: file.path,
            line: offset + 1,
            message:
              `Rust kernel decision \`${name}()\` needs one matching pinned \`@spec\` header`,
          });
        }
      }
      if (!line.startsWith("#[")) doc = [];
    }
  }
  return findings;
}

/** Every finding over `input`. Pure: all reading happens in `gatherInput`. */
export function collectFindings(input: CheckInput): Finding[] {
  const findings: Finding[] = [];
  const byKey = new Map(
    input.snapshot.functions.map((entry) => [functionKey(entry), entry]),
  );
  const sections = new Set(input.snapshot.sections);
  for (
    const finding of rustDecisionFindings(input.rustDecisionFiles ?? [], byKey)
  ) {
    findings.push(finding);
  }

  // The kernel directory: headers against the snapshot, and imports.
  const exported = new Map<string, KernelExport>();
  for (const file of input.kernelFiles) {
    for (const finding of kernelFileFindings(file, byKey, exported)) {
      findings.push(finding);
    }
  }
  const exportedByName = new Map<string, KernelExport[]>();
  for (const entry of exported.values()) {
    const held = exportedByName.get(entry.header.name) ?? [];
    held.push(entry);
    exportedByName.set(entry.header.name, held);
  }

  // The manifest against the snapshot and the kernel.
  const manifestPath = `${KERNEL_DIR}manifest.ts`;
  const critical = new Set(input.criticalSections.map(sectionKey));
  const rowKeys = new Set<string>();
  for (const row of input.manifest) {
    const key = functionKey(row);
    if (rowKeys.has(key)) {
      findings.push({
        file: manifestPath,
        message: `two rows name ${row.file} §${row.section} \`${row.name}\``,
      });
    }
    rowKeys.add(key);
    if (!critical.has(sectionKey(row))) {
      findings.push({
        file: manifestPath,
        message: `the row for \`${row.name}\` names ${row.file} ` +
          `§${row.section}, which CRITICAL_SECTIONS does not list`,
      });
    }
    const recorded = byKey.get(key);
    if (recorded === undefined) {
      findings.push({
        file: manifestPath,
        message: `the row for \`${row.name}\` names ${row.file} ` +
          `§${row.section}, where the snapshot defines no such function`,
      });
      continue;
    }
    const kernel = exported.get(key);
    if (row.relation === "missing") {
      if (kernel !== undefined) {
        findings.push({
          file: manifestPath,
          message: `the row for \`${row.name}\` reads \`missing\`, and ` +
            `${kernel.file} exports it`,
        });
      }
      continue;
    }
    const expectedFile = `${KERNEL_DIR}${row.kernelFile}`;
    if (kernel === undefined) {
      const sameName = exportedByName.get(row.name) ?? [];
      findings.push({
        file: manifestPath,
        message: sameName.length === 0
          ? `the row for \`${row.name}\` names ${expectedFile}, which ` +
            "exports no such function"
          : `the row for \`${row.name}\` names ${row.file} ` +
            `§${row.section}, and the header of the \`${row.name}()\` ` +
            `${sameName[0].file} exports names ${sameName[0].header.file} ` +
            `§${sameName[0].header.section}`,
      });
    } else if (kernel.file !== expectedFile) {
      findings.push({
        file: manifestPath,
        message: `the row for \`${row.name}\` names ${expectedFile}, and ` +
          `${kernel.file} is where it is exported`,
      });
    }
  }
  const companionKeys = new Set<string>();
  for (const companion of input.companions) {
    const key = functionKey(companion);
    companionKeys.add(key);
    if (!byKey.has(key)) {
      findings.push({
        file: manifestPath,
        message: `the companion \`${companion.name}\` names ` +
          `${companion.file} §${companion.section}, where the snapshot ` +
          "defines no such function",
      });
    } else if (rowKeys.has(key)) {
      findings.push({
        file: manifestPath,
        message: `\`${companion.name}\` in ${companion.file} ` +
          `§${companion.section} is both a row and a companion`,
      });
    }
  }
  for (const entry of input.snapshot.functions) {
    const key = functionKey(entry);
    if (!critical.has(sectionKey(entry))) continue;
    if (rowKeys.has(key) || companionKeys.has(key)) continue;
    findings.push({
      file: manifestPath,
      message: `${entry.file} §${entry.section} defines \`${entry.name}\`, ` +
        "which is neither a row nor a companion; decide which it is",
    });
  }
  for (const [key, { file, header }] of exported) {
    if (rowKeys.has(key) || companionKeys.has(key)) continue;
    findings.push({
      file,
      message: `exports \`${header.name}()\` for ${header.file} ` +
        `§${header.section}, which no manifest row or companion names`,
    });
  }

  // Citations against the section list.
  const excused = new Map<string, Exemption>();
  for (const exemption of input.exemptions) {
    excused.set(
      JSON.stringify([exemption.file, exemption.citation]),
      exemption,
    );
  }
  const used = new Set<string>();
  for (const file of input.citationFiles) {
    for (const match of file.text.matchAll(/§\s?(\d+(?:\.\d+)*)/g)) {
      const citation = `§${match[1]}`;
      const key = JSON.stringify([file.path, citation]);
      if (excused.has(key)) {
        used.add(key);
        continue;
      }
      if (sections.has(match[1])) continue;
      findings.push({
        file: file.path,
        line: lineAt(file.text, match.index),
        message: `cites ${citation}, which the specification at ` +
          `${input.snapshot.specsCommit.slice(0, 8)} has no section for`,
      });
    }
  }
  for (const exemption of input.exemptions) {
    const key = JSON.stringify([exemption.file, exemption.citation]);
    if (exemption.reason.trim() === "") {
      findings.push({
        file: exemption.file,
        message: `the EXEMPTIONS entry for ${exemption.citation} gives no ` +
          "reason",
      });
    } else if (!used.has(key)) {
      findings.push({
        file: exemption.file,
        message: `EXEMPTIONS excuses ${exemption.citation}, and the file ` +
          "no longer writes it",
      });
    }
  }

  // The runtime symbols a `missing` row says decide its function today.
  for (const row of input.manifest) {
    if (row.relation !== "missing" || row.decidedToday === "unknown") {
      continue;
    }
    for (const symbol of row.decidedToday) {
      const text = input.decidedFiles.get(symbol.file);
      if (text === undefined) {
        findings.push({
          file: `${KERNEL_DIR}manifest.ts`,
          message: `the row for \`${row.name}\` names ` +
            `${symbol.file}, which does not exist`,
        });
      } else if (!declaresSymbol(text, symbol.symbol, symbol.file)) {
        findings.push({
          file: `${KERNEL_DIR}manifest.ts`,
          message: `the row for \`${row.name}\` names ` +
            `\`${symbol.symbol}\` in ${symbol.file}, which does not declare it at top level`,
        });
      }
    }
  }

  // Pending markers.
  let markers = 0;
  for (const file of input.markerFiles) {
    for (const match of file.text.matchAll(/^.*SPEC-PENDING.*$/gm)) {
      markers++;
      if (!SPECS_PULL_REQUEST.test(match[0])) {
        findings.push({
          file: file.path,
          line: lineAt(file.text, match.index),
          message: "a `SPEC-PENDING` marker names no " +
            "`https://github.com/commonfabric/specs/pull/<n>`",
        });
      }
    }
  }
  if (markers > input.budget) {
    findings.push({
      file: "runtime/runner/src/cfc/",
      message: `${markers} \`SPEC-PENDING\` markers across the governed ` +
        `files exceed the budget of ${input.budget}; land a ruling before ` +
        "adding another",
    });
  }

  findings.sort((a, b) =>
    a.file.localeCompare(b.file) || (a.line ?? 0) - (b.line ?? 0) ||
    a.message.localeCompare(b.message)
  );
  return findings;
}

/** A TypeScript or TSX source file. */
const SOURCE = /\.tsx?$/;

/** The directory a manifest row's `decidedToday` file is relative to. */
const RUNTIME_SYMBOL_ROOT = "runtime/runner/src/";

/**
 * Whether `text` declares `name` at top level, exported or not, or exports
 * it under that name from an `export { … }` list with no `from` clause. The
 * source is parsed, as TSX when `path` names a `.tsx` file and as TypeScript
 * otherwise, so a declaration written in a comment or a string is not one.
 */
export function declaresSymbol(
  text: string,
  name: string,
  path = "decided.ts",
): boolean {
  const source = ts.createSourceFile(
    path,
    text,
    ts.ScriptTarget.Latest,
    false,
    path.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS,
  );
  for (const statement of source.statements) {
    if (
      (ts.isFunctionDeclaration(statement) ||
        ts.isClassDeclaration(statement) ||
        ts.isInterfaceDeclaration(statement) ||
        ts.isTypeAliasDeclaration(statement) ||
        ts.isEnumDeclaration(statement)) &&
      statement.name?.text === name
    ) {
      return true;
    }
    if (
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some((declaration) =>
        ts.isIdentifier(declaration.name) && declaration.name.text === name
      )
    ) {
      return true;
    }
    if (
      ts.isExportDeclaration(statement) &&
      statement.moduleSpecifier === undefined &&
      statement.exportClause !== undefined &&
      ts.isNamedExports(statement.exportClause) &&
      statement.exportClause.elements.some((element) =>
        element.name.text === name
      )
    ) {
      return true;
    }
  }
  return false;
}

/** `path` with its `.` and `..` segments resolved, `/`-separated. */
function normalizedPath(path: string): string {
  const segments: string[] = [];
  for (const segment of path.split("/")) {
    if (segment === "" || segment === ".") continue;
    if (segment === "..") segments.pop();
    else segments.push(segment);
  }
  return segments.join("/");
}

/**
 * Gathers what the check reads from a tree: `files` is every file the tree
 * holds, repository-relative, and `read` returns one of them, or the snapshot,
 * by that path. `manifest` is the ledger whose `missing` rows name the
 * `decidedToday` files to read.
 */
export async function gatherInput(
  files: readonly string[],
  read: (path: string) => Promise<string>,
  manifest: readonly ManifestRow[] = MANIFEST,
): Promise<CheckInput> {
  const source = async (path: string): Promise<SourceFile> => ({
    path,
    text: await read(path),
  });
  const kernelFiles: SourceFile[] = [];
  const rustDecisionFiles: SourceFile[] = [];
  const citationFiles: SourceFile[] = [];
  const markerFiles: SourceFile[] = [];
  for (const path of files) {
    if (path.startsWith(KERNEL_DIR) && SOURCE.test(path)) {
      kernelFiles.push(await source(path));
    }
    if (RUST_DECISIONS.test(path)) rustDecisionFiles.push(await source(path));
    if (CITATION_SOURCE.some((pattern) => pattern.test(path))) {
      citationFiles.push(await source(path));
    }
    if (isGovernedSource(path)) {
      markerFiles.push(await source(path));
    }
  }
  const decidedFiles = new Map<string, string | undefined>();
  const tracked = new Set(files);
  for (const row of manifest) {
    if (row.relation !== "missing" || row.decidedToday === "unknown") {
      continue;
    }
    for (const { file } of row.decidedToday) {
      if (decidedFiles.has(file)) continue;
      const path = normalizedPath(`${RUNTIME_SYMBOL_ROOT}${file}`);
      decidedFiles.set(file, tracked.has(path) ? await read(path) : undefined);
    }
  }
  return {
    snapshot: JSON.parse(await read(SNAPSHOT_PATH)) as SpecSnapshot,
    manifest,
    companions: COMPANIONS,
    criticalSections: CRITICAL_SECTIONS,
    kernelFiles,
    rustDecisionFiles,
    citationFiles,
    exemptions: EXEMPTIONS,
    markerFiles,
    budget: SPEC_PENDING_BUDGET,
    decidedFiles,
  };
}

/** Reads the files the check covers from the working tree at `root`. */
export async function readInput(root: string): Promise<CheckInput> {
  return gatherInput(
    await repositoryFiles(root),
    (path) => Deno.readTextFile(`${root}/${path}`),
  );
}

/** What the check says, and the process exit code it ends with. */
export interface Report {
  /** The text: standard output's when `code` is 0, standard error's if not. */
  text: string;

  code: number;
}

/** The check's verdict over `input`. */
export function report(input: CheckInput): Report {
  const specsCommit = input.snapshot.specsCommit.slice(0, 8);
  const findings = collectFindings(input);
  if (findings.length > 0) {
    return {
      text: [
        "",
        `CFC correspondence against specs ${specsCommit}:`,
        "",
        ...findings.map((finding) =>
          `  ${finding.file}${
            finding.line === undefined ? "" : `:${finding.line}`
          }` +
          `\n      ${finding.message}`
        ),
        "",
        "docs/development/cfc-spec-correspondence.md is the procedure. A kernel",
        "header or manifest row that disagrees with the snapshot is re-derived",
        "from the specification at the recorded commit, or the snapshot is",
        "regenerated with `deno task cfc-spec-snapshot` from a specs checkout.",
        "A citation naming a section the specification does not have is",
        "corrected, or, where it is written on purpose to something else,",
        "recorded in EXEMPTIONS in tasks/check-cfc-correspondence.ts with the",
        "file, the citation and the reason.",
        "",
      ].join("\n"),
      code: 1,
    };
  }
  let citations = 0;
  for (const file of input.citationFiles) {
    citations += [...file.text.matchAll(/§\s?\d/g)].length;
  }
  return {
    text: `CFC correspondence OK against specs ${specsCommit}: ` +
      `${input.manifest.length} manifest rows, ` +
      `${input.kernelFiles.length} kernel files, ` +
      `${citations} citations in ${input.citationFiles.length} files.`,
    code: 0,
  };
}

/**
 * Prints `shown`'s text through `sink.log` when its code is 0 and through
 * `sink.error` otherwise, and returns the code.
 */
export function show(
  shown: Report,
  sink: Pick<Console, "log" | "error"> = console,
): number {
  if (shown.code === 0) sink.log(shown.text);
  else sink.error(shown.text);
  return shown.code;
}

if (import.meta.main) Deno.exit(show(report(await readInput(REPO_ROOT))));
