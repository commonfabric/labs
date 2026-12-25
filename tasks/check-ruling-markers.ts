/**
 * Checks the compiled row sources against the pending ruling inventory.
 * `deno task check-ruling-markers --json` includes each site for owner review.
 * The inventory tracks coverage by requirement, not by implementation site.
 */

import { join } from "@std/path";

import { repositoryFiles } from "./repository-files.ts";

const roots = [
  "base/identity/src/",
  "runtime/core/",
  "runtime/client/",
  "runtime/lib-shell/src/row/",
  "runtime/shell/src/row/",
  "base/pattern-language/",
];

/** Dispositions for requirements cited by ruling rows. */
interface Manifest {
  /** Open or parked requirements with an implementation to locate. */
  built: readonly string[];

  /** Other open or parked proposals that can acquire a first marker. */
  open: readonly string[];

  /** Decisions that have an owner ruling and must have no markers. */
  ruled: readonly string[];
}

// Pin the rows independently of the scan so deleting a last marker fails.
// Sources: docs/specs/compiled-row-runtime/08-labels-and-policy.md (Rulings
// needed), modules 12 and 13, and the additional proposals in the contracts
// snapshot at 8fb0510d0e50. The built set comes from the owner register in
// docs/history/development/compiled-row-audit-wave46.md §3. Move an ID with its
// first implementation or ruling. LABEL-97 concerns the still-open choice
// of succession statements, distinct from the ruling to support succession.
const manifest: Manifest = {
  built: `
    ADDR-15 ADDR-17
    CLIENT-20 CLIENT-89
    FOLLOW-7 FOLLOW-28 FOLLOW-37 FOLLOW-43
    IDENT-1 IDENT-2 IDENT-3 IDENT-4 IDENT-5 IDENT-6 IDENT-7 IDENT-8 IDENT-9
    IDENT-10 IDENT-11 IDENT-12 IDENT-13 IDENT-14 IDENT-15 IDENT-16 IDENT-17
    IDENT-18 IDENT-19 IDENT-20 IDENT-22 IDENT-23 IDENT-26
    LABEL-80 LABEL-92 LABEL-93 LABEL-94 LABEL-95 LABEL-97 LABEL-100 LABEL-101 LABEL-102 LABEL-104 LABEL-105 LABEL-109
    LABEL-130 LABEL-131
    LANG-122
    LIFE-19 LIFE-22 LIFE-24 LIFE-72 READ-16
    SHARE-3 SHARE-4 SHARE-9 SHARE-11 SHARE-14 SHARE-16
    SPACE-10 SPACE-11 SPACE-12 SPACE-13 SPACE-14 SPACE-15 SPACE-16 SPACE-18
    SPACE-23 SPACE-25 XSPACE-21 XSPACE-22 XSPACE-34
  `.trim().split(/\s+/),
  open: `
    CALL-15 CALL-16 CALL-21 CORE-102 DATA-12 DATA-76 IDENT-21 IDENT-27 IDENT-28
    IDENT-29 LABEL-15 LABEL-18 LABEL-27 LABEL-76 LABEL-78
    LIFE-68 READ-6 READ-15 SHARE-15 XSPACE-51
  `.trim().split(/\s+/),
  ruled: `
    CORE-42 CORE-47 DATA-67 DATA-70 DATA-95 EFFECT-29 EFFECT-53
    IDENT-30 LABEL-19 LABEL-20 LABEL-31 LABEL-36 LABEL-37 LABEL-38 LABEL-40 LABEL-44
    LABEL-45 LABEL-46 LABEL-47 LABEL-48 LABEL-49 LABEL-50 LABEL-54 LABEL-62
    LABEL-82 LABEL-91 LABEL-96 LABEL-98 LABEL-112 LABEL-126 LANG-121 LANG-125 LIFE-59
    LIFE-60 LIFE-61 LIFE-62 LIFE-90 LIFE-91 LIFE-93 SPACE-26
  `.trim().split(/\s+/),
};

/** One occurrence, including repeats on a single line. */
interface Site {
  /** Repository-relative path. */
  file: string;

  /** One-based source line. */
  line: number;

  /** Requirement named by the marker. */
  id: string;
}

/**
 * Records each well-formed marker and reports both invalid sites and
 * unmarked implementations. Scans source text including string literals.
 */
export function checkRulingMarkers(
  sources: Iterable<readonly [string, string]>,
  rows: Manifest = manifest,
) {
  const sites: Site[] = [];
  const errors: string[] = [];
  const pending = new Set([...rows.open, ...rows.built]);
  const marked = new Set<string>();
  for (const [file, source] of sources) {
    for (const [index, line] of source.split(/\r\n?|\n/).entries()) {
      // Find the prefix first so a malformed argument cannot hide the
      // next marker on the same line.
      for (const match of line.matchAll(/RULING-(?:PENDING|NEEDED)/g)) {
        const location = `${file}:${index + 1}`;
        if (match[0] === "RULING-NEEDED") {
          errors.push(`${location} stale RULING-NEEDED marker`);
          continue;
        }
        const argument = line.slice(match.index + match[0].length);
        const id = /^\(([A-Z]+-[1-9]\d*)\)(?!\w)/.exec(argument)?.[1];
        if (!id) {
          errors.push(`${location} malformed RULING-PENDING marker`);
          continue;
        }
        sites.push({ file, line: index + 1, id });
        marked.add(id);
        if (rows.ruled.includes(id)) {
          errors.push(`${location} already ruled requirement ${id}`);
        } else if (!pending.has(id)) {
          errors.push(`${location} unknown requirement ${id}`);
        }
      }
    }
  }
  for (const id of rows.built) {
    if (!marked.has(id)) errors.push(`Missing RULING-PENDING(${id})`);
  }
  const requirements = [...marked].sort();
  const files = [...new Set(sites.map((site) => site.file))].sort();
  return {
    totalOccurrences: sites.length,
    uniqueRequirements: requirements.length,
    fileCount: files.length,
    requirements,
    files,
    sites,
    errors,
  };
}

/** Reads tracked and new sources, excluding ignored build output. */
function* sources(root: string, paths: string[]): Generator<[string, string]> {
  for (const file of paths) {
    if (
      /\.(?:rs|[cm]?tsx?)$/.test(file) &&
      roots.some((prefix) => file.startsWith(prefix))
    ) {
      yield [file, Deno.readTextFileSync(join(root, file))];
    }
  }
}

if (import.meta.main) {
  const root = join(import.meta.dirname!, "..");
  const result = checkRulingMarkers(sources(root, await repositoryFiles(root)));
  if (Deno.args.includes("--json")) {
    console.log(JSON.stringify(result, null, 2));
  } else {
    for (const { file, line, id } of result.sites) {
      console.log(`${file}:${line} RULING-PENDING(${id})`);
    }
    for (const error of result.errors) console.error(error);
    console.log(
      `${result.totalOccurrences} markers for ${result.uniqueRequirements} requirements in ${result.fileCount} files, ${result.errors.length} errors.`,
    );
  }
  if (result.errors.length) Deno.exitCode = 1;
}
