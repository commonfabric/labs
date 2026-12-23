#!/usr/bin/env -S deno run --allow-read --allow-run=git

/**
 * Checks Rust decision headers, imports, CFC citations and pending rulings
 * against the pinned specification snapshot.
 */

import { dirname, fromFileUrl } from "@std/path";

import { parseSpecHeaders, type SpecHeader } from "./cfc-spec-header.ts";
import { SNAPSHOT_PATH, type SpecSnapshot } from "./cfc-spec-snapshot.ts";
import { repositoryFiles } from "./repository-files.ts";

const REPO_ROOT = dirname(dirname(fromFileUrl(import.meta.url)));

const RUST_HARNESS = /^runtime\/core\/harness\/[^/]+\/(?:src|tests)\/.*\.rs$/;

const RUST_DECISIONS = /^runtime\/core\/kernel\/src\/decisions\/.*\.rs$/;

/**
 * The most `SPEC-PENDING` markers the governed files may hold at once. Set
 * by the CFC owner (2026-10-30: three was too low to let labs changes land
 * while their rulings wait).
 */
export const SPEC_PENDING_BUDGET = 40;

/**
 * Sources governed by the correspondence procedure, including the Rust
 * kernel and its store, executor, ABI and reference interpreter callers. The TypeScript
 * paths follow the CFC rule in `.claude/rules/cfc.md`.
 */
export const GOVERNED_SOURCE: readonly RegExp[] = [
  RUST_HARNESS,
  /^runtime\/agent-browsing\/src\/.*\.ts$/,
  /^(?:base\/pattern-language\/test|runtime\/client\/src)\/.*\.tsx?$/,
  /^runtime\/core\/(?:(?:kernel|server|compiler|verify)\/src|store\/src\/labels)\/.*\.rs$/,
  /^runtime\/core\/(?:reference|exec|abi)\/.*\.rs$/,
];

/** Files whose section citations refer to the pinned specification. */
export const CITATION_SOURCE: readonly RegExp[] = [
  RUST_HARNESS,
  RUST_DECISIONS,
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
export const EXEMPTIONS: readonly Exemption[] = [];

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

  /** Rust modules with pinned pure decisions. */
  rustDecisionFiles: readonly SourceFile[];

  /** Every source file whose `§` citations are held to the snapshot. */
  citationFiles: readonly SourceFile[];
  exemptions: readonly Exemption[];

  /** Every governed file a marker may sit in. */
  markerFiles: readonly SourceFile[];
  budget: number;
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

/** Keys a snapshot function by file, section and name. */
export function functionKey(
  entry: { file: string; section: string; name: string },
): string {
  return JSON.stringify([entry.file, entry.section, entry.name]);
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
    const finding of rustDecisionFindings(input.rustDecisionFiles, byKey)
  ) {
    findings.push(finding);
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
      file: "runtime/core/",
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

/**
 * Gathers what the check reads from a tree: `files` is every file the tree
 * holds, repository-relative, and `read` returns one of them, or the snapshot,
 * by that path.
 */
export async function gatherInput(
  files: readonly string[],
  read: (path: string) => Promise<string>,
): Promise<CheckInput> {
  const source = async (path: string): Promise<SourceFile> => ({
    path,
    text: await read(path),
  });
  const rustDecisionFiles: SourceFile[] = [];
  const citationFiles: SourceFile[] = [];
  const markerFiles: SourceFile[] = [];
  for (const path of files) {
    if (RUST_DECISIONS.test(path)) rustDecisionFiles.push(await source(path));
    if (CITATION_SOURCE.some((pattern) => pattern.test(path))) {
      citationFiles.push(await source(path));
    }
    if (isGovernedSource(path)) {
      markerFiles.push(await source(path));
    }
  }
  return {
    snapshot: JSON.parse(await read(SNAPSHOT_PATH)) as SpecSnapshot,
    rustDecisionFiles,
    citationFiles,
    exemptions: EXEMPTIONS,
    markerFiles,
    budget: SPEC_PENDING_BUDGET,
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
        "header that disagrees with the snapshot is re-derived",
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
      `${input.rustDecisionFiles.length} Rust decision files, ` +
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
