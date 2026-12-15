import { Command, ValidationError } from "@cliffy/command";
import { Table } from "@cliffy/table";
import type { CellScope, FabricValue } from "@commonfabric/api";
import {
  type ApplyReport,
  type ApplyRow,
  CALLER_SOURCE_REVISION_ID_FORM,
  decodePlan,
  diffPlan,
  encodePlan,
  isCallerSourceRevisionId,
  isPieceSourceCompatibilityRefusal,
  type PatternCompatibilityReport,
  type PatternRef,
  type PatternUpdateReceipt,
  type PieceDiffStatus,
  type PiecePatternRef,
  type PiecePlan,
  type PieceSelector,
  PieceSourceChangedError,
  PieceSourceRevisionExistsError,
  type PlanDiff,
  type RepairReport,
  type RepairRow,
  type RestorableRevision,
} from "@commonfabric/piece/ops";
import { listFlags } from "@commonfabric/piece/refusal";
import ports from "@commonfabric/ports" with { type: "json" };
import { isSlugAddress, parseCellPath, UI } from "@commonfabric/runner";
import {
  pagePathSegments,
  readSpaceSegment,
} from "@commonfabric/runner/fabric-url";
import {
  encodeJsonPointer,
  linkPathSegmentToCellPathSegment,
  parseCellReference,
  parsePieceSegment,
  renderCellReference,
} from "@commonfabric/runner/shared";
import { decode } from "@commonfabric/text/utf8";
import { maxOf } from "@commonfabric/collections/math";

import { deleteSpace } from "../lib/acl.ts";
import { retireIdentity } from "../lib/retire.ts";
import { normalizeApiUrl } from "../lib/api-url.ts";
import {
  type PhaseRetarget,
  readSourcePin,
  type RepairRunRequest,
  runRepair,
  runRestore,
  runRetarget,
  runRollback,
  runSurvey,
} from "../lib/bulk.ts";
import { addressArgument, VerbInputValidationError } from "../lib/callable.ts";
import { ServedLifecycleError } from "../lib/pattern-lifecycle.ts";
import { refuseSectionMarker } from "../lib/section-marker.ts";
import { suppressDeferredSkewNote } from "../lib/version-check.ts";
import {
  parseReadSection,
  readSectionAsksVerbHelp,
  refuseProjectionBeforeSection,
  sectionWithVerbHelp,
} from "../lib/verb-section.ts";
import type {
  InvocationIdentity,
  InvocationOutcome,
  InvocationPhase,
} from "../lib/callable.ts";
import {
  type CellSelection,
  CellSelectionError,
  parseCellSelectionOptions,
} from "../lib/cell-selection.ts";
import { cliCommand, cliText } from "../lib/cli-name.ts";
import { toCompactDebugString } from "@commonfabric/data-model";
import { jsonFromFabricValue } from "@commonfabric/data-model/codecs";
import { describeFailure } from "@commonfabric/js-values/describe-failure";

import {
  hasJsonArgument,
  reservesStdoutForCommandOutput,
} from "../lib/json-output.ts";
import {
  isReference,
  normalizeLLMFriendlyRef,
  splitArgumentSuffix,
} from "../lib/llm-friendly-ref.ts";
import type {
  PieceDescription,
  PieceFieldDescription,
} from "../lib/piece-describe.ts";
import {
  applyPieceInput,
  checkPiecePattern,
  createSpace,
  type DeployedProgram,
  describePiece,
  type EntryConfig,
  executePieceCallable,
  followPieceSource,
  type FollowPieceSourceResult,
  formatViewTree,
  generateSpaceMap,
  getCellCfcLabel,
  getCellValue,
  getPieceView,
  inspectPiece,
  LinkedPieceRefusal,
  linkPieces,
  linkSqliteDiskSource,
  LinkValidationError,
  listPieceCallables,
  listPieces,
  listSpaceSlugs,
  MapFormat,
  newPieceWithReceipt,
  partitionVerbListing,
  pathRequiredRefusal,
  PieceConfig,
  type PieceEntry,
  pieceIdOnlyPathRefusal,
  PieceResultProjectionError,
  type PieceSourceUpdate,
  PieceVerbReadError,
  recreateSpaceRootPattern,
  releaseCellConfidentialityByIntent,
  removePiece,
  savePiecePattern,
  searchPieces,
  setCellCfcLabel,
  setCellValue,
  setPiecePattern,
  type SetPiecePatternOptions,
  setPieceSlug,
  SpaceConfig,
  stepPiece,
  UnknownPieceVerbError,
} from "../lib/piece.ts";
import type {
  CachedResultField,
  ExecutedPieceCallable,
  PieceCallablesListing,
  PieceInspection,
  PieceResolutionDeps,
  SlugSummary,
} from "../lib/piece.ts";
import { render, safeStringify } from "../lib/render.ts";
import { newSessionId } from "../lib/session.ts";
import { parseSqliteSource } from "../lib/sqlite-source.ts";
import {
  type ApplyRunProgress,
  describeUnreportedApplyRun,
  guardRunReport,
  type RunReportGuard,
  type UnreportedRunDeps,
} from "../lib/unreported-run.ts";
import { absPath } from "../lib/utils.ts";
import { loadIdentity } from "../lib/identity.ts";
import {
  PatternIndexStore,
  patternIndexStoreDir,
} from "@commonfabric/pattern-index/store";
import {
  DEFAULT_PATTERN_INDEX_URL,
  openPatternIndexClient,
} from "@commonfabric/pattern-index/access";
import {
  type PatternIndexClient,
  PatternIndexError,
} from "@commonfabric/pattern-index/client";
import { noteWroteTo } from "../lib/write-receipt.ts";
import type {
  DeployedSource,
  VersionOutcome,
} from "../lib/pattern-versions.ts";

// Hint system: print helpful next-step suggestions after operations. The
// posture is the process's rather than one call's, so it stands as the last
// caller left it until the next caller sets it. That is sound while one
// command is in flight at a time, which is what
// `docs/plans/shuttle/runtime-integration.md` holds a long-lived caller to.
let quietMode = false;

/** Sets whether hints print, for every caller in this process. */
export function setQuietMode(quiet: boolean) {
  quietMode = quiet;
}

function hint(message: string, showQuietTip = true) {
  if (!quietMode) {
    const quietTip = showQuietTip ? "\n\n(Use --quiet to suppress hints)" : "";
    console.error(`\n${message}${quietTip}`);
  }
}

/**
 * A fact the operator is owed whether or not they asked for quiet: what a
 * run deliberately left out of what it was asked to do, or a caveat on what
 * it did. A hint is advice and `--quiet` silences it; this is not advice,
 * and a quiet script is the caller most in need of it.
 */
function note(message: string) {
  console.error(message);
}

function summarizeForDisplay(value: unknown): unknown {
  if (value === null || value === undefined) return value;
  if (typeof value !== "object") return value;
  if (Array.isArray(value)) return `[Array(${value.length})]`;
  const obj = value as Record<string, unknown>;
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(obj)) {
    if (k.startsWith("$")) continue;
    if (v === null || v === undefined) out[k] = v;
    else if (typeof v !== "object") out[k] = v;
    else if (Array.isArray(v)) out[k] = `[Array(${v.length})]`;
    else out[k] = "[Object]";
  }
  return out;
}

export function formatPatternRef(
  patternRef: PiecePatternRef | undefined,
): string {
  if (patternRef === undefined) return "<unknown>";
  if (patternRef.source.repository !== undefined) {
    return patternRef.source.entry === undefined
      ? patternRef.source.repository
      : `${patternRef.source.repository}#${patternRef.source.entry}`;
  }
  return patternRef.source.origin ?? patternRef.source.entry ??
    patternRef.source.ref;
}

export function formatPatternIdentity(
  patternRef: { identity: string; symbol: string } | undefined,
): string {
  return patternRef === undefined
    ? "<unknown>"
    : `cf:module/${patternRef.identity}#${patternRef.symbol}`;
}

/**
 * The success line `piece setsrc` prints from its accepted setup transaction
 * receipt. Held apart from the command action so the exact text a caller sees
 * is assertable without driving Cliffy.
 */
export function setsrcSuccessLine(
  config: PieceConfig,
  update: PatternUpdateReceipt,
): string {
  return `Committed source update for piece ${config.piece} (Pattern Ref: ${
    formatPatternIdentity(update.ref)
  }, Revision: ${update.revisionId}, Seq: ${update.seq})${
    update.origin === undefined ? "" : `; it follows ${update.origin}`
  }`;
}

/** A warning for work which failed after storage accepted the source update. */
export function setsrcRefreshWarning(
  update: PatternUpdateReceipt,
): string | undefined {
  return update.refresh.status === "failed"
    ? `Source revision ${update.revisionId} committed as ${
      formatPatternIdentity(update.ref)
    } at seq ${update.seq}, but refreshing the running piece failed: ${update.refresh.warning}`
    : undefined;
}

/** The parenthesised notes under a `cf piece verbs` listing, in print order.
 *
 * A listing can be short in two ways, and neither may be silent — the hidden
 * counts always print, and so does the report that the compiled pattern could
 * not be read. The second is not recoverable with `--all`: the pattern is the
 * listing's one source of names, so without it nothing is listed.
 *
 * Held apart from the command action so the exact text a caller sees is
 * assertable without driving cliffy. */
export function verbListingNotes(
  listing: PieceCallablesListing,
  partition: { wrapper: number; deprecated: number },
  all: boolean,
): string[] {
  const notes: string[] = [];
  if (partition.wrapper + partition.deprecated > 0 && !all) {
    notes.push(
      `${partition.wrapper} wrapper, ${partition.deprecated} deprecated hidden; --all lists them`,
    );
  }
  if (listing.incomplete === "pattern-unavailable") {
    notes.push(
      "the pattern could not be read, so no verbs could be listed; a verb the piece stores is still callable by name",
    );
  }
  return notes;
}

/** Every line `cf piece verbs` prints for the human-readable view, in order.
 *
 * The whole view, not a fragment of it: a caller reads the omission notes
 * against the rows above them, so a test that cannot see both together cannot
 * tell a listing that admits it is short from one that does not. */
export function verbListingLines(
  listing: PieceCallablesListing,
  all: boolean,
): string[] {
  const partition = partitionVerbListing(listing.verbs);
  const shown = all ? listing.verbs : partition.shown;
  const notes = verbListingNotes(listing, partition, all);
  // The hidden-count note rides the placeholder when there is no table to
  // hang it under; anything else would print a bare "(...)" with nothing
  // above it to qualify.
  if (shown.length === 0) {
    const hiddenNote = partition.wrapper + partition.deprecated > 0 && !all
      ? notes[0]
      : undefined;
    return [
      hiddenNote !== undefined
        ? `<no callable verbs shown> (${hiddenNote})`
        : "<no callable verbs>",
      ...notes.filter((note) => note !== hiddenNote).map((note) => `(${note})`),
    ];
  }
  // One table line per row by construction — no cell holds a newline and no
  // width is set — which is what lets each row's prose be slotted directly
  // beneath it: the verb's own doc comment, the same sentence its help page
  // opens with and `--json` carries as the row's `description`. The grid
  // stays scannable; the words ride under it rather than in a column they
  // would overflow.
  const table = Table.from([
    ["NAME", "KIND", "ON", "MARKS"],
    ...shown.map((v) => [
      v.name,
      v.kind,
      v.on,
      [
        ...(v.tier === "wrapper" ? ["wrapper"] : []),
        ...(v.deprecated ? ["deprecated"] : []),
      ].join(","),
    ]),
  ]).toString().split("\n");
  const rows: string[] = [table[0]];
  shown.forEach((verb, at) => {
    rows.push(table[at + 1]);
    for (const line of verb.description?.split("\n") ?? []) {
      rows.push(`    ${line}`);
    }
  });
  return [
    ...(listing.pattern
      ? [`PATTERN ${formatPatternIdentity(listing.pattern)}`]
      : []),
    ...rows,
    ...notes.map((note) => `(${note})`),
  ];
}

/** The `--json` payload for `cf piece verbs`: the listing as
 * `listPieceCallables` returned it, narrowed to the rows actually shown, plus
 * the hidden counts when any row was withheld. `incomplete` rides through
 * untouched — a machine reader needs the lower-bound flag more than a human
 * does, because it has no listing text to read it off. */
export function verbListingJson(
  listing: PieceCallablesListing,
  all: boolean,
): Record<string, unknown> {
  const partition = partitionVerbListing(listing.verbs);
  const hiddenCount = partition.wrapper + partition.deprecated;
  return {
    ...listing,
    verbs: all ? listing.verbs : partition.shown,
    ...(hiddenCount > 0 && !all
      ? {
        hidden: {
          wrapper: partition.wrapper,
          deprecated: partition.deprecated,
        },
      }
      : {}),
  };
}

/** The parenthesised notes under a `cf piece describe` page, in print order.
 * The hidden-count note is the verbs listing's own; the incomplete note says
 * more here, because the page loses its purpose, state, and inputs to the
 * same failed pattern read that costs the listing every verb. */
export function pieceDescribeNotes(
  description: PieceDescription,
  partition: { wrapper: number; deprecated: number },
  all: boolean,
): string[] {
  const notes: string[] = [];
  if (partition.wrapper + partition.deprecated > 0 && !all) {
    notes.push(
      `${partition.wrapper} wrapper, ${partition.deprecated} deprecated hidden; --all lists them`,
    );
  }
  if (description.incomplete === "pattern-unavailable") {
    notes.push(
      "the pattern could not be read, so its purpose, state, inputs, and verbs are missing; a verb the piece stores is still callable by name",
    );
  }
  return notes;
}

/** One field section — STATE or INPUTS — as `cf piece describe` prints it:
 * the label, then per field a `name  type` line with the author's prose
 * indented beneath it. An empty section prints nothing: a pattern declaring
 * no inputs has no INPUTS story to tell, and the section's absence is it. */
function fieldSectionLines(
  label: string,
  fields: PieceFieldDescription[],
): string[] {
  if (fields.length === 0) return [];
  const width = maxOf(fields.map((field) => field.name.length));
  const lines: string[] = ["", label];
  for (const field of fields) {
    lines.push(`  ${field.name.padEnd(width)}  ${field.type}`);
    const prose = [
      ...(field.required === true ? ["Required."] : []),
      ...(field.description !== undefined ? [field.description] : []),
    ].join(" ");
    for (const line of prose === "" ? [] : prose.split("\n")) {
      lines.push(`      ${line}`);
    }
  }
  return lines;
}

/** The VERBS entries: each verb's name — marked when it is a tool, wrapper,
 * or deprecated — with its own doc comment indented beneath it, the same
 * sentence its help page prints as the summary line. */
function describedVerbLines(
  verbs: PieceCallablesListing["verbs"],
): string[] {
  const lines: string[] = [];
  for (const verb of verbs) {
    const marks = [
      ...(verb.kind === "tool" ? ["tool"] : []),
      ...(verb.tier === "wrapper" ? ["wrapper"] : []),
      ...(verb.deprecated === true ? ["deprecated"] : []),
    ];
    lines.push(
      `  ${verb.name}${marks.length > 0 ? ` (${marks.join(", ")})` : ""}`,
    );
    for (const line of verb.description?.split("\n") ?? []) {
      lines.push(`      ${line}`);
    }
  }
  return lines;
}

/** Every line `cf piece describe` prints for the human-readable view, in
 * order: a man page for one piece — name, pattern, purpose, state, inputs,
 * verbs — with every sentence the author's own.
 *
 * The whole view rather than fragments, on `verbListingLines`' reasoning: the
 * omission notes read against the sections above them. A missing STATE or
 * INPUTS section covers two states the notes tell apart — the pattern
 * declares none, or it could not be read at all. */
export function pieceDescribeLines(
  description: PieceDescription,
  all: boolean,
): string[] {
  const partition = partitionVerbListing(description.verbs);
  const shown = all ? description.verbs : partition.shown;
  const notes = pieceDescribeNotes(description, partition, all);
  const lines: string[] = [`NAME    ${description.name ?? "<unnamed>"}`];
  if (description.pattern) {
    const identity = formatPatternIdentity(description.pattern);
    const human = formatPatternRef(description.pattern);
    lines.push(
      `PATTERN ${identity}${
        human !== "<unknown>" && human !== identity ? ` (${human})` : ""
      }`,
    );
  }
  if (description.purpose !== undefined) {
    lines.push("");
    for (const line of description.purpose.split("\n")) {
      lines.push(`  ${line}`);
    }
  }
  for (const line of fieldSectionLines("STATE", description.state ?? [])) {
    lines.push(line);
  }
  for (const line of fieldSectionLines("INPUTS", description.inputs ?? [])) {
    lines.push(line);
  }
  lines.push("", "VERBS");
  if (shown.length === 0) {
    lines.push(
      partition.wrapper + partition.deprecated > 0 && !all
        ? "  <no callable verbs shown>"
        : "  <no callable verbs>",
    );
  } else {
    for (const line of describedVerbLines(shown)) lines.push(line);
  }
  for (const note of notes) lines.push(`(${note})`);
  return lines;
}

/** The `--json` payload for `cf piece describe`: the description's own
 * fields, then its verb rows partitioned by `verbListingJson` itself, so the
 * two surfaces cannot disagree about what a hidden row is. */
export function pieceDescribeJson(
  description: PieceDescription,
  all: boolean,
): Record<string, unknown> {
  const { name, purpose, state, inputs, ...listingPart } = description;
  return {
    ...(name !== undefined ? { name } : {}),
    ...(purpose !== undefined ? { purpose } : {}),
    ...(state !== undefined ? { state } : {}),
    ...(inputs !== undefined ? { inputs } : {}),
    ...verbListingJson(listingPart, all),
  };
}

/**
 * The `--- Cached Result Fields ---` section of `cf piece inspect`, without
 * the blank line that separates it from the section above.
 *
 * The `--- Result ---` block prints a live value and a cached one the same
 * way, so this section names which of the two each field is, and says what
 * instant a cached one answers for. `sourceCommit` is the commit the argument
 * document behind `--- Source (Inputs) ---` stands at. Commit numbers order
 * only when the computed cell and source document share `sourceSpace`; the
 * section identifies and refuses cross-space comparisons.
 */
export function renderCachedResultFields(
  cached: readonly CachedResultField[],
  sourceCommit: number | undefined,
  sourceSpace: string | undefined,
): string {
  const lines = ["--- Cached Result Fields ---"];
  if (cached.length === 0) {
    lines.push("  (none)");
    return lines.join("\n");
  }
  lines.push(
    "Each field below crosses computed state holding what its last committed",
    "derivation produced. Reading the field does not re-derive that state.",
  );
  for (const field of cached) {
    const spaces = new Set<string>(field.cells.map((cell) => cell.space));
    if (sourceSpace !== undefined) spaces.add(sourceSpace);
    const crossesSpaces = spaces.size > 1;
    const cellDescriptions = field.cells.map((cell) => {
      const commit = cell.derivedAtCommit === undefined
        ? "the local replica holds no commit for it"
        : `last derived at commit ${cell.derivedAtCommit}`;
      return crossesSpaces ? `${commit} in space ${cell.space}` : commit;
    });
    const cachedDescription = cellDescriptions.length === 1
      ? cellDescriptions[0]
      : `${cellDescriptions.length} computed cells: ${
        cellDescriptions.join("; ")
      }`;
    lines.push(
      `  - ${field.name}: ${cachedDescription}${
        sourceCommit === undefined
          ? ""
          : `; Source (Inputs) stands at commit ${sourceCommit}${
            crossesSpaces && sourceSpace !== undefined
              ? ` in space ${sourceSpace}`
              : ""
          }`
      }${
        crossesSpaces
          ? "; commits from different spaces cannot be compared"
          : ""
      }`,
    );
  }
  return lines.join("\n");
}

/** The human-readable output for `cf piece inspect`. */
export function renderPieceInspection(
  pieceData: PieceInspection,
  summary: boolean,
): string {
  const displayData = summary
    ? {
      ...pieceData,
      source: summarizeForDisplay(pieceData.source),
      result: summarizeForDisplay(pieceData.result),
    }
    : pieceData;

  let output = `
=== Piece: ${pieceData.id} ===
Name: ${pieceData.name || "<no name>"}
Pattern: ${formatPatternRef(pieceData.patternRef)}
Pattern Ref: ${formatPatternIdentity(pieceData.patternRef)}
Source Ref: ${pieceData.patternRef?.source.ref ?? "<unknown>"}
Repository: ${pieceData.patternRef?.source.repository ?? "<unknown>"}
Source Entry: ${pieceData.patternRef?.source.entry ?? "<unknown>"}
Source Origin: ${pieceData.patternRef?.source.origin ?? "<unknown>"}

--- Source (Inputs) ---`;

  if (displayData.source) {
    output += `\n${safeStringify(displayData.source)}`;
  } else {
    output += "\n<no source data>";
  }

  output += "\n\n--- Result ---";
  if (displayData.result !== null && displayData.result !== undefined) {
    const isPlainObject = typeof displayData.result === "object" &&
      !Array.isArray(displayData.result);
    if (!summary && isPlainObject) {
      const filteredResult = {
        ...(displayData.result as Record<string | symbol, unknown>),
      };
      if (UI in filteredResult && typeof filteredResult[UI] === "object") {
        filteredResult[UI] = "<large UI object - use --json to see full UI>";
      }
      output += `\n${safeStringify(filteredResult)}`;
    } else {
      output += `\n${safeStringify(displayData.result)}`;
    }
  } else {
    output += "\n<no result data>";
  }

  output += `\n\n${
    renderCachedResultFields(
      pieceData.cachedResultFields,
      pieceData.sourceCommit,
      pieceData.sourceSpace,
    )
  }`;

  output += "\n\n--- Reading From ---";
  if (pieceData.readingFrom.length > 0) {
    pieceData.readingFrom.forEach((ref) => {
      output += `\n  - ${ref.id}${ref.name ? ` (${ref.name})` : ""}`;
    });
  } else {
    output += "\n  (none)";
  }

  output += "\n\n--- Read By ---";
  if (pieceData.readBy.length > 0) {
    pieceData.readBy.forEach((ref) => {
      output += `\n  - ${ref.id}${ref.name ? ` (${ref.name})` : ""}`;
    });
  } else {
    output += "\n  (none)";
  }

  return output;
}

export function renderPieceSummaries(
  pieces: Array<{
    id: string;
    reference: string;
    name?: string;
    patternRef?: PiecePatternRef;
    error?: string;
  }>,
  json: boolean,
): void {
  if (json) {
    render(
      pieces.map((piece) => ({
        id: piece.id,
        reference: piece.reference,
        name: piece.name ?? null,
        patternRef: piece.patternRef ?? null,
      })),
      { json: true },
    );
    return;
  }

  const rows = [
    ["ID", "NAME", "PATTERN", "REFERENCE"],
    ...pieces.map((piece) => [
      piece.id,
      piece.error ? `<error: ${piece.error}>` : (piece.name ?? "<unnamed>"),
      piece.error ? "" : formatPatternRef(piece.patternRef),
      piece.reference,
    ]),
  ];
  if (rows.length > 1) render(Table.from(rows).toString());
}

/** `cf piece slugs` output: one row per indexed name, where it points — the
 * piece, or the piece and the path inside it, printed `piece/path` in the
 * table and as a `path` array in the JSON — and the resolution's own error
 * where it points into no piece. The error rides the JSON too — a machine
 * reader has no table to read a `<error: …>` marker off. */
export function renderSlugSummaries(
  slugs: SlugSummary[],
  json: boolean,
): void {
  if (json) {
    render(
      slugs.map((entry) => ({
        slug: entry.slug,
        piece: entry.piece ?? null,
        ...(entry.path !== undefined ? { path: entry.path } : {}),
        ...(entry.error !== undefined ? { error: entry.error } : {}),
      })),
      { json: true },
    );
    return;
  }

  const rows = [
    ["SLUG", "PIECE"],
    ...slugs.map((entry) => [
      entry.slug,
      entry.error !== undefined
        ? `<error: ${entry.error}>`
        : entry.path !== undefined
        ? `${entry.piece}/${entry.path.join("/")}`
        : entry.piece!,
    ]),
  ];
  if (rows.length > 1) render(Table.from(rows).toString());
}

export function localPatternEntry(
  mainPath: string,
  options: {
    mainExport?: string;
    repository?: string;
    root?: string;
    test?: string[];
    datafile?: string[];
  },
): EntryConfig {
  return {
    mainPath: absPath(mainPath),
    mainExport: options.mainExport,
    repository: options.repository,
    rootPath: options.root ? absPath(options.root) : undefined,
    testPaths: options.test?.map((path) => absPath(path)),
    dataFilePaths: options.datafile?.map((path) => absPath(path)),
  };
}

/**
 * A `cf cell get` failure caused by a data condition rather than bad arguments:
 * a path that doesn't resolve, a result schema that can't project stored data
 * (PieceResultProjectionError), a filter/projection that doesn't fit the
 * selected value (CellSelectionError), or a path that lands on a verb
 * (PieceVerbReadError — the read-path guard's redirect at `cf piece call`).
 * Reported as a plain error on stderr with exit 1, never as a Cliffy
 * ValidationError (which would dump the usage screen and read as an arg-parse
 * failure).
 */
export function isPieceGetDataError(error: unknown): error is Error {
  return error instanceof PieceResultProjectionError ||
    error instanceof CellSelectionError ||
    error instanceof PieceVerbReadError ||
    (error instanceof Error &&
      error.message.startsWith("Cannot access path"));
}

/**
 * Build the stderr report for a `cf cell get` failure. Returns null when the
 * error is not a data error (the caller should rethrow). `message` is the
 * one-line error; `hint` is an optional next-step tip. A projection error
 * already carries its own `--step` guidance, selection errors stand alone,
 * a verb refusal already carries its `cf piece call` redirect, and an
 * input-mode read has nothing more to suggest — only a result-mode
 * unresolved path gets the `--input` tip.
 */
export function pieceGetDataErrorReport(
  error: unknown,
  opts: { input?: boolean; piece?: string },
): { message: string; hint?: string } | null {
  if (!isPieceGetDataError(error)) return null;
  if (
    error instanceof PieceResultProjectionError ||
    error instanceof CellSelectionError ||
    error instanceof PieceVerbReadError ||
    opts.input
  ) {
    return { message: error.message };
  }
  return {
    message: error.message,
    hint: cliText(
      `TIP: The path was read from the result cell. If the field is an input, retry with --input, or run 'cf piece inspect --cell ${opts.piece} ...' to see both cells.`,
    ),
  };
}

/**
 * Build the stderr report for a `piece link` validation failure. Returns null
 * when the error is not a LinkValidationError (the caller should rethrow).
 * Link validation fails on data conditions — a source/target piece or path
 * that doesn't exist, read over the network — so it reports like `cf cell get`'s
 * unresolved-path data error rather than as a Cliffy usage error.
 */
export function pieceLinkDataErrorReport(
  error: unknown,
  opts: { sourcePieceId: string; targetPieceId: string },
): { message: string; hint: string } | null {
  if (!(error instanceof LinkValidationError)) return null;
  return {
    message: error.message,
    hint: cliText(
      `TIP: Run 'cf piece inspect --cell ${opts.sourcePieceId} ...' and '--cell ${opts.targetPieceId} ...' to see the fields each piece actually has.`,
    ),
  };
}

/**
 * Build the stderr report for a `cf piece call` payload rejection. Returns null
 * when the error is not a VerbInputValidationError (the caller should
 * rethrow). The flags parsed fine and the piece resolved — the values simply
 * do not fit the verb — so it reports like the other data errors rather than
 * as a usage failure, and points at the listing that shows the shape it wanted.
 */
export function verbInputErrorReport(
  error: unknown,
  opts: { piece: string },
): { message: string; hint: string } | null {
  if (!(error instanceof VerbInputValidationError)) return null;
  return {
    message: error.message,
    hint: cliText(
      `TIP: Run 'cf piece verbs --cell ${
        error.linkedPiece ?? opts.piece
      } --json' to see each verb's expected input.`,
    ),
  };
}

/**
 * Print a data-error report — message plus optional hint — to stderr and exit
 * 1. The single exit path for the `cf cell get` / `piece link` data errors
 * above. The `deps` seam puts both sinks and the exit itself in the caller's
 * hands: a one-shot verb takes the defaults and ends the process, while a
 * caller that has to survive the report supplies an `exit` that throws and
 * reads what its own sinks were handed. `exit` is typed `never`, so throwing
 * is the only way such a caller can write one.
 */
export function exitWithDataError(
  report: { message: string; hint?: string },
  deps?: {
    printError?: (message: string) => void;
    printHint?: (message: string) => void;
    exit?: (code: number) => never;
  },
): never {
  const printError = deps?.printError ?? console.error;
  const printHint = deps?.printHint ?? hint;
  const exit = deps?.exit ?? Deno.exit;
  printError(report.message);
  if (report.hint) printHint(report.hint);
  return exit(1);
}

/**
 * Turn a failed `cf piece call` into its stderr report, or re-throw.
 *
 * A named function rather than an inline `.catch` in the command action:
 * which of the two it does is decided by the error alone, so a test states
 * the error and reads the answer instead of provoking one out of a payload
 * a resolved callable rejects. The `deps` seam is `exitWithDataError`'s,
 * threaded so a test can observe the report without a real process exit.
 *
 * `observer` is the call's phase observer, and its verbose in-flight span is
 * closed HERE. The exit leaves from inside the dispatch's promise chain,
 * ending the process by default and throwing where a caller supplied its
 * own, so a pre-dispatch payload rejection under --verbose would otherwise
 * leave the initial_sync span dangling with no failure timing. A rethrown
 * error is closed by the action's own failure exit instead.
 */
export function reportVerbInputErrorOrRethrow(
  error: unknown,
  piece: string | undefined,
  deps?: Parameters<typeof exitWithDataError>[1],
  observer?: { finish: (end?: "settled" | "failed") => void },
): never {
  const report = verbInputErrorReport(error, { piece: piece ?? "<piece>" });
  if (report) {
    observer?.finish("failed");
    suppressDeferredSkewNote();
    exitWithDataError(report, deps);
  }
  throw error;
}

/**
 * The failure exit for `cf piece call`: closes the verbose in-flight span as
 * `failed` (idempotent — a span already closed elsewhere stays closed),
 * rethrows Cliffy validation errors so usage failures still render the usage
 * screen — with their span closed first — and reports everything else as the
 * failure message plus the invocation id beside the furthest observed phase,
 * the retry key, before exiting 1. A wait-bound expiry additionally writes
 * the Invocation JSON with that phase as its `status` to stdout — the same
 * machine surface as a settled call, so a script parses one shape either
 * way. A named export rather than catch-block prose because the error and
 * the phase together pick which of those reports comes out, and both are
 * parameters a test names — a wait-bound expiry at a chosen phase is
 * otherwise a call held open until its bound passes. The seams let a test
 * observe the exact exit contract, and the action's catch calls THIS
 * function, so what the tests observe is what a user gets.
 */
export function exitPieceCallFailure(
  observer: { finish: (end?: "settled" | "failed") => void },
  error: unknown,
  invocationId: string,
  phase: InvocationPhase,
  deps?: {
    printError?: (message: string) => void;
    render?: (text: string) => void;
    exit?: (code: number) => never;
  },
): never {
  observer.finish("failed");
  if (error instanceof ValidationError) {
    if (phase === "initial_sync") suppressDeferredSkewNote();
    throw error;
  }
  const printError = deps?.printError ?? console.error;
  const exit = deps?.exit ?? Deno.exit;
  printError(describeFailure(error));
  // Where the invocation stopped decides retry semantics: anything at or
  // past "dispatched" retries SAFELY ONLY with this same id. At-most-once
  // is per COMMIT, not per execution: a same-id retry runs the handler
  // body again and then loses the race for the receipt, so nothing
  // commits twice but effects outside the transaction repeat. A fresh id
  // loses nothing and commits a second time.
  printError(`invocation: ${invocationId} phase: ${phase}`);
  if (error instanceof WaitBoundExpired) {
    // The caller's patience expired. The handler runs in this process, so
    // the invocation may not have executed or committed — the recovery is a
    // same-id re-invoke, which the stderr message names. stdout still
    // carries the Invocation JSON with the furthest observed phase.
    (deps?.render ?? render)(
      JSON.stringify(
        invocationJson({ id: invocationId, status: phase }),
        null,
        2,
      ),
    );
  }
  return exit(1);
}

/**
 * The callable's section, as the schema-derived parser reads it.
 *
 * The verb opens the section, so every word after it belongs to the callable
 * and reaches its parser as written — its own flags, its `invoke`/`run`
 * keyword, `--help`, and the generic input flags alike. Nothing here decides
 * what those words mean; that is the verb's own vocabulary, and this command
 * does not hold it.
 *
 * One shape is translated rather than forwarded: a lone positional payload.
 * Inline JSON is the same argument as the flags that would replace it, so it
 * sits in the same section, and `--json` is the spelling the parser takes it
 * in. `-` is the conventional stdin sentinel and routes through `--json-file`
 * so empty stdin still fails loudly. A payload written beside flags is
 * forwarded untranslated and refused by the parser that owns both, which
 * names the verb's vocabulary rather than this command's.
 */
export function pieceCallRawArgs(tail: string[]): string[] {
  // The verb keyword is the callable's own word and stays where it was
  // written; it is skipped here only so a payload behind it is still seen as
  // the one positional it is.
  const keyword = tail[0] === "invoke" || tail[0] === "run" ? 1 : 0;
  const payload = tail.slice(keyword);
  if (payload.length !== 1 || payload[0].startsWith("--")) {
    return tail;
  }
  return [
    ...tail.slice(0, keyword),
    ...(payload[0] === "-" ? ["--json-file", "-"] : ["--json", payload[0]]),
  ];
}

export function pieceCallInvocation(
  tail: string[],
): { rawArgs: string[]; jsonOutput: boolean } {
  const rawArgs = pieceCallRawArgs(tail);
  const argumentOffset = rawArgs[0] === "invoke" || rawArgs[0] === "run"
    ? 1
    : 0;
  const firstArgument = rawArgs[argumentOffset];
  const jsonOutput = firstArgument === "--json" ||
    firstArgument === "--json-file" ||
    (firstArgument === "--help" &&
      rawArgs.length === argumentOffset + 2 &&
      rawArgs[argumentOffset + 1] === "--json");
  return { rawArgs, jsonOutput };
}

/**
 * Resolve what names a handler call's invocation: the id for this dispatch
 * and the session it was chosen within (`CF_INVOCATION_SESSION`, or
 * `--invocation-session`). Both reach the durable event id the handling's
 * receipt is filed under, so a later call settles on that receipt only by
 * naming the same pair (verb contract WS-D).
 *
 * A caller that names neither gets both minted for this one request. The id
 * is random, so it names an outcome nothing else will ask for; scoping it to
 * a session minted alongside it costs such a call nothing, and keeps every
 * call deriving its address the one way.
 *
 * A caller that names an id but no session is refused. Naming an id asks for
 * an outcome that is addressable and replayable, and a session minted per
 * request would put that same id on a different outcome next time — so the
 * request cannot be honored as it was made. Saying so beats accepting it and
 * letting the caller find out at the retry it was preparing for, when the
 * verb runs a second time.
 *
 * A blank id or session is rejected rather than passed down: either would
 * read as "the caller named one" while carrying nothing that tells two
 * deliveries apart.
 */
export function resolveInvocationIdentity(
  rawInvocation: string | undefined,
  rawSession: string | undefined,
  mintInvocationId: () => string = () => crypto.randomUUID(),
  mintSession: () => string = newSessionId,
): InvocationIdentity {
  if (rawInvocation !== undefined && !rawInvocation.trim()) {
    throw new ValidationError("--invocation requires a non-blank id");
  }
  if (rawSession !== undefined && !rawSession.trim()) {
    throw new ValidationError("--invocation-session requires a non-blank id");
  }
  if (rawSession === undefined) {
    if (rawInvocation !== undefined) {
      throw new ValidationError(
        "--invocation names an id to replay, and an id is replayable only " +
          "within the session it was chosen in. Mint a session with " +
          "`cf invocation-session new` and set `CF_INVOCATION_SESSION`, or " +
          "pass it as `--invocation-session <id>`.",
      );
    }
    return { id: mintInvocationId(), session: mintSession() };
  }
  return { id: rawInvocation ?? mintInvocationId(), session: rawSession };
}

/**
 * Build the phase observer for a handler invocation. Its whole job is to put
 * the invocation id on stderr at the moment the event is about to dispatch —
 * BEFORE any network work — so a caller whose process dies past that line
 * still holds the exact id to retry with. At-most-once is per COMMIT, not per
 * execution: the retry runs the handler body again and loses the race for the
 * receipt, so nothing commits twice while effects outside the transaction
 * repeat. Announcing once matters: a caller scraping
 * stderr for its id should not have to decide which of several to trust.
 *
 * The id is half of what a retry names: it deduplicates only under the session
 * it was chosen in. So the session is announced beside it, on its own line —
 * a caller that named no session was minted one for this call, and without
 * reading it here would hold an id that names nothing it can return to.
 *
 * Two lines rather than one because `invocation: <id> phase: <phase>` below is
 * a parsed shape: appending to the id line would change what a scenario
 * blocking on a phase reads.
 *
 * `announcePhases` is a test-harness hook (reached via the
 * `CF_TEST_ANNOUNCE_INVOCATION_PHASES` env var at the call site): every phase
 * advance is additionally announced as `invocation: <id> phase: <phase>` —
 * the shape failure exits already print. Integration scenarios that must act
 * inside a specific window block on a phase line instead of racing a clock:
 * the dropped-response fixture kills its call only after reading
 * `phase: committed`, which the observer emits only once the handling's
 * durable commit has been acknowledged. Off by default, so normal output is
 * byte-identical with the hook absent.
 */
export function invocationPhaseReporter(
  invocation: InvocationIdentity,
  onAdvance: (phase: InvocationPhase) => void,
  announce: (message: string) => void = console.error,
  announcePhases = false,
): (phase: InvocationPhase) => void {
  let announced = false;
  return (next) => {
    if (next === "dispatched" && !announced) {
      announced = true;
      announce(`invocation: ${invocation.id}`);
      announce(`session: ${invocation.session}`);
    }
    if (announcePhases) {
      announce(`invocation: ${invocation.id} phase: ${next}`);
    }
    onAdvance(next);
  };
}

/**
 * Phase observer for `cf piece call`: always advances the furthest-phase
 * tracker the failure report prints; under --verbose it also streams one
 * wall-clock span per observed phase transition (verb contract WS-D, phase
 * timings). Spans are bounded by the phases the `onPhase` callback already
 * observes — initial sync up to dispatch, the dispatched handler run up to
 * its transaction-local commit acknowledgment, the receipt classification,
 * and the receipt readback up to settlement — because those boundaries are
 * what the invocation actually reports; nothing new is instrumented inside
 * the runner. Every line goes to stderr so stdout stays exactly the settled
 * Invocation JSON an agent parses, and lines stream as transitions happen so
 * a failure exit keeps every span observed before the failure — `finish`
 * closes the in-flight span with the outcome that ended it: `settled`,
 * `failed`, or `detached` for a `--no-wait` exit that stopped at the commit
 * acknowledgment and skipped the readback.
 */
export function pieceCallPhaseObserver(
  verbose: boolean,
  onAdvance: (phase: InvocationPhase) => void,
  emit: (line: string) => void = console.error,
  now: () => number = () => performance.now(),
): {
  onPhase: (phase: InvocationPhase) => void;
  finish: (end?: "settled" | "failed" | "detached") => void;
} {
  if (!verbose) {
    return { onPhase: onAdvance, finish: () => {} };
  }
  let current: InvocationPhase = "initial_sync";
  let spanStart = now();
  let finished = false;
  const close = (next: string) => {
    emit(`timing: ${current} → ${next} ${(now() - spanStart).toFixed(1)}ms`);
  };
  return {
    onPhase: (next) => {
      close(next);
      current = next;
      spanStart = now();
      onAdvance(next);
    },
    finish: (end = "settled") => {
      if (finished) return;
      finished = true;
      close(end);
    },
  };
}

/**
 * The success tail of `cf piece call`: a settled invocation's JSON, a tool's
 * output, or a help page, through the `render`/`hint` sinks a caller
 * supplies. Standing apart from the action is what lets a test drive each
 * outcome shape directly rather than through argv and a dispatch; the action
 * body does run under the unit suite, so what that buys is reaching the
 * cases, not reaching the lines. `cf test` sits in
 * `commands/test-command.ts` for a different reason — `deno coverage` drops
 * a source file whose path ends in `test.ts` from the report
 * (docs/development/COVERAGE.md). Help output returns BEFORE the observer
 * finishes: no invocation ran, so there is no span to close.
 */
export function renderPieceCallOutcome(
  observer: { finish: (end?: "settled" | "failed" | "detached") => void },
  result: ExecutedPieceCallable,
  callableName: string,
  piece: string,
  deps: {
    render?: (text: string) => void;
    hint?: (text: string, prefix?: boolean) => void;
    printError?: (text: string) => void;
  } = {},
  opts: { detached?: boolean; invocation?: InvocationIdentity } = {},
): void {
  const renderOut = deps.render ?? render;
  const hintOut = deps.hint ?? hint;
  const printError = deps.printError ?? console.error;
  if (result.helpText) {
    renderOut(result.helpText);
    return;
  }
  observer.finish(opts.detached ? "detached" : undefined);
  if (result.outputText) {
    renderOut(result.outputText);
    if (result.resultRef) {
      // stderr, so stdout stays exactly the tool's JSON result. Routed
      // through hint() DELIBERATELY: under --quiet the ref is suppressed —
      // it is advisory until the invocation protocol carries it in the
      // stdout Invocation JSON (verb contract WS-D), and --quiet callers
      // asked for the bare result.
      //
      // Written as an address argument, which is the same spelling the
      // receipt hint below uses: a caller reads the address off one command
      // and passes it to the next without taking it apart first. It stays
      // bare because the readback runs under the same configured space as
      // the call; `cf exec`, whose space comes from the mount instead,
      // prints the space-carrying canonical form.
      const ref = addressArgument(result.resultRef);
      hintOut(
        `Tool result cell: ${ref} (read it back with ` +
          `\`cf cell get --cell ${ref}\`)`,
        false,
      );
    }
    return;
  }
  const nextSteps = cliText(`NEXT STEPS:
  → Verify state:  cf cell get --cell ${piece} <path> ...
  → Full inspect:  cf piece inspect --cell ${piece} ...`);
  if (result.invocation) {
    // The machine surface for a handler invocation: stdout carries the
    // Invocation JSON — settled, or stopped at "committed" under --no-wait —
    // prose stays on stderr via hint().
    renderOut(JSON.stringify(invocationJson(result.invocation), null, 2));
    if (result.invocation.withheld) {
      hintOut(cliText(
        "Handled; outcome withheld: the handler read data this space does " +
          "not admit, so whether it committed, and what it returned, is not " +
          "told.",
      ));
    }
    // The address the envelope published, when the runtime wrote a receipt.
    // It leads the detached next steps because it collects the outcome
    // without running the verb again, and it composes into the command named
    // beside it: the envelope publishes it as one canonical reference string,
    // which `--cell` takes back in unchanged. The scope rides inside it, so
    // reopening a user- or session-scoped receipt cannot land on the
    // space-scoped instance, a different cell (CallableResultRef).
    const receiptId = result.invocation.receipt;
    hintOut(
      opts.detached
        ? cliText(
          receiptId === undefined
            // No receipt means receipts are not being written here, and that
            // is exactly the configuration in which a same-id call does NOT
            // deduplicate — it executes AND commits a second time. Offering
            // the replay as a recovery would be offering a duplicate.
            ? `NEXT STEPS:
  → Nothing to collect: this handling wrote no receipt, so the outcome has no address and a call naming the same pair executes and commits AGAIN rather than deduplicating.
  → Verify state:     cf cell get --cell ${piece} <path> ...`
            // The replay names its session through the environment rather
            // than `--invocation-session`, because a session is what keeps an
            // outcome's address out of reach of anyone who can guess a piece,
            // a verb and an id — and an argument is readable in a process
            // listing where an environment variable is not.
            : `NEXT STEPS:
  → Read the outcome: cf cell get --cell ${receiptId} (this call's receipt, an ordinary read — the handler does not run again)
  → Or replay it:     CF_INVOCATION_SESSION=${
              opts.invocation?.session ?? "<session>"
            } cf piece call --cell ${piece} --invocation ${
              opts.invocation?.id ?? "<id>"
            } ${callableName} ... (the commit is durable and the replay loses the race for the receipt, so nothing commits twice — but the handler body RUNS AGAIN, repeating effects outside its transaction, and any write it made into another space)
  → Verify state:     cf cell get --cell ${piece} <path> ...`,
        )
        : nextSteps,
    );
    return;
  }
  const confirmation = `Called handler "${callableName}" on piece ${piece}`;
  if (result.parsed.usedJsonInput) {
    printError(confirmation);
  } else {
    renderOut(confirmation);
  }
  hintOut(nextSteps);
}

/**
 * Shape a settled handler invocation for stdout. This is the wire contract an
 * agent parses, so the optional keys are load-bearing: `deduplicated` appears
 * only when the call collided on an existing receipt, and `result` only when
 * the receipt carried one — a value-less verb omits it rather than reporting
 * `null`, which would be indistinguishable from a verb that returned null.
 * `links` appears only under --show-links: provenance beside the value,
 * never inline in it. `withheld` appears only for a handling whose outcome is
 * withheld, which carries no `result`.
 *
 * `receipt` is the one key that does not depend on a readback or a flag: it
 * is the address of the cell holding this outcome, known at commit, so it
 * rides a `--no-wait` envelope as well as a settled one. It is absent only
 * where the runtime wrote no receipt to address.
 */
export function invocationJson(
  outcome: InvocationOutcome,
): Record<string, unknown> {
  return {
    invocation: outcome.id,
    status: outcome.status,
    ...(outcome.deduplicated ? { deduplicated: true } : {}),
    ...(outcome.withheld ? { withheld: true } : {}),
    ...(outcome.receipt !== undefined ? { receipt: outcome.receipt } : {}),
    ...("result" in outcome && outcome.result !== undefined
      ? { result: outcome.result }
      : {}),
    ...(outcome.links !== undefined ? { links: outcome.links } : {}),
  };
}

/** How long `cf piece call` waits for a handler invocation (verb contract
 * WS-F, F3). `settle` is the default: await this handling's commit
 * acknowledgment plus receipt readback, optionally bounded by the caller's
 * patience (`--wait <seconds>`). `commit` (`--no-wait`) awaits the
 * transaction-local commit acknowledgment — the durable point; the handler
 * runs in THIS process, so the acknowledgment is not skippable — and skips
 * only the receipt readback. */
export interface PieceCallWaitControl {
  mode: "settle" | "commit";

  /** Caller-chosen patience bound in seconds (`--wait`). Never set for
   * `commit` — the readback the bound would cover is already skipped. */
  boundSeconds?: number;
}

/** The `cf piece call` flags whose answer needs the receipt readback. */
export interface PieceCallReadbackFlags {
  showLinks?: boolean;
  filter?: string;
  select?: string;
  schema?: string;
}

/**
 * Those flags paired with the spelling a refusal names them by, in the order a
 * caller writes them.
 */
const READBACK_FLAGS: ReadonlyArray<
  [keyof PieceCallReadbackFlags, string]
> = [
  ["showLinks", "--show-links"],
  ["filter", "--filter"],
  ["select", "--select"],
  ["schema", "--schema"],
];

/**
 * Resolve the wait flags into one control. `--await` is the explicit spelling
 * of the default (flag parity, so a script can state its intent), which makes
 * `--await --no-wait` a contradiction rather than a precedence puzzle — it is
 * refused. `--await --wait <s>` is fine: both mean "wait", the bound just
 * names the patience. A non-positive bound is refused: it would mean
 * "don't wait" while claiming to be a wait.
 *
 * `--no-wait` also refuses every flag that shapes or annotates the outcome —
 * `--show-links` and the selection flags. All of them are answered from the
 * receipt a detached exit never reads, so honoring both is impossible;
 * refusing beats silently handing back an unshaped result or dropping the
 * links.
 */
export function resolveWaitControl(
  options:
    & { await?: boolean; wait?: number | boolean }
    & PieceCallReadbackFlags,
): PieceCallWaitControl {
  if (options.wait === false) {
    if (options.await) {
      throw new ValidationError(
        "--await and --no-wait contradict each other; pass one.",
      );
    }
    const named = READBACK_FLAGS
      .filter(([key]) => options[key] !== undefined && options[key] !== false)
      .map(([, flag]) => flag);
    if (named.length > 0) {
      throw new ValidationError(
        `${listFlags(named)} need${named.length === 1 ? "s" : ""} the ` +
          "receipt readback that --no-wait skips; pass one.",
      );
    }
    return { mode: "commit" };
  }
  if (typeof options.wait === "number") {
    if (!Number.isFinite(options.wait) || options.wait <= 0) {
      throw new ValidationError(
        "--wait requires a positive number of seconds",
      );
    }
    return { mode: "settle", boundSeconds: options.wait };
  }
  return { mode: "settle" };
}

/**
 * Parse `cf piece call`'s selection flags into the shape the result should
 * arrive in, through the same parser `cf cell get` uses — one grammar, one
 * set of error messages, whichever command a caller reaches for.
 *
 * The one combination refused here is `--filter` with `--show-links`. A link
 * names a position in the result, and a predicate that drops elements leaves
 * the survivors at positions that are no longer the ones they came from, so
 * every address below a filtered array would name the wrong element. It is
 * the same refusal a `$link` marker meets inside the selection step, on the
 * same grounds.
 */
export async function parsePieceCallSelection(
  options: PieceCallReadbackFlags,
): Promise<CellSelection | undefined> {
  const selection = await parseCellSelectionOptions(options);
  if (options.showLinks && selection?.filter !== undefined) {
    throw new ValidationError(
      "--show-links cannot be combined with --filter: a filtered array's " +
        "elements no longer say which positions they came from, and a link " +
        "names a position.",
    );
  }
  return selection;
}

/**
 * The caller's patience bound expired before the invocation settled. The
 * handler runs in THIS process's runtime, so an exit before the commit is
 * acknowledged abandons un-executed work rather than leaving it settling
 * elsewhere: before the `committed` phase, the invocation may not have
 * executed or committed at all. The recovery is re-invoking with the SAME
 * id AND session — safe in every phase, because it deduplicates against the
 * create-only receipt when the commit landed and re-executes when it never
 * did.
 *
 * Both halves are named because both reach the address: an id alone is
 * replayable within no session, and `resolveInvocationIdentity` refuses one
 * offered without its session rather than putting that id on a different
 * outcome. The dispatch announcement puts the pair on stderr, which is where
 * a caller acting on this recovers them from.
 */
export class WaitBoundExpired extends Error {
  constructor(readonly seconds: number) {
    super(
      `--wait bound of ${seconds}s expired: the invocation may not have ` +
        "executed or committed — re-invoke with the same invocation id and " +
        "session to finish it or read the outcome back",
    );
    this.name = "WaitBoundExpired";
  }
}

/**
 * Bound an in-flight settlement wait by the caller's chosen patience.
 *
 * This is a patience bound, not a correctness timeout (the distinction
 * docs/development/waiting-in-tests.md draws): firing early is safe because
 * a caller-supplied invocation id makes a same-id re-invoke safe in EVERY
 * phase. Safe is not lossless — the handler runs locally, so a bound that
 * fires before the commit is acknowledged abandons work that may never have
 * executed or committed — but the re-invoke recovers either way: it
 * deduplicates when the commit landed and re-executes when it never did.
 * That is what permits a wall-clock bound here at all, and only because the
 * caller asked for one; nothing waits by default.
 *
 * Mechanism: one deadline racing the outermost await — the settlement work
 * underneath is event-driven and untouched, and there is no polling anywhere.
 * The timer is cleared once the race resolves, so a call that settles inside
 * the bound leaves no armed timer behind (`AbortSignal.timeout` would keep
 * ticking; a clearable timer is the same one-shot deadline without the
 * leftover).
 */
export function boundedSettlement<T>(
  settlement: Promise<T>,
  boundSeconds: number | undefined,
): Promise<T> {
  if (boundSeconds === undefined) return settlement;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const expiry = new Promise<never>((_, reject) => {
    timer = setTimeout(
      () => reject(new WaitBoundExpired(boundSeconds)),
      boundSeconds * 1000,
    );
  });
  return Promise.race([settlement, expiry]).finally(() => clearTimeout(timer));
}

export function writePieceRenderStatus(
  message: string,
  jsonOutput: boolean,
): void {
  if (jsonOutput) {
    console.error(message);
  } else {
    console.log(message);
  }
}

export function handlePieceRenderNoUi(
  error: Error,
  jsonOutput: boolean,
  print: (text: string) => void = render,
): void {
  if (jsonOutput) {
    throw error;
  }
  print("<piece has no UI>");
}

// Override usage, since we do not "require" args that can be reflected by env vars.
const spaceUsage =
  `--identity <identity> --url <url> --api-url <api-url> --space <space>`;
const pieceUsage = `${spaceUsage} --cell <cell>`;

// The parts of the example target, and the URL built from them: `--url` means
// those parts, so writing the URL as their composition is what keeps the two
// example spellings naming one thing.
const EX_HOST = "https://cf.dev";
const EX_SPACE = "personal-notes";
const EX_PIECE = "baed..43mi";
const RAW_EX_URL = `${EX_HOST}/${EX_SPACE}/${EX_PIECE}`;
const EX_ID = `--identity ./my.key`;
const EX_URL = `--url ${RAW_EX_URL}`;
const EX_COMP = `--api-url ${EX_HOST} --space ${EX_SPACE}`;
const EX_COMP_PIECE = `${EX_COMP} --cell ${EX_PIECE}`;

/**
 * How a refusal names the target flag. Both spellings are one option, so a
 * message that named only the taught one would not be recognizable to the
 * caller who wrote the other.
 */
const CELL_FLAG = `"--cell" (or "--piece")`;

const VERSION_ENTRY_HELP =
  "The entry file whose version history this deploy continues, when the file deployed is a copy of it (a snapshot in a temporary directory).";

const NO_INDEX_VERSION_HELP =
  "Keep no version of this deploy in the pattern index, and do not wait on it.";

const KEEP_PRIVATE_HELP =
  "Keep the version of this deploy private whatever your sharing setting says; cf pattern share is how it is shared.";

const VERSION_ORIGIN_HELP =
  "Who wrote the source the kept version holds: `agent` for an agent deploying for the person. It is kept as agent work, in the history of the piece it is deployed to.";

const VERSION_DESCRIPTION_HELP =
  "What the kept version says the pattern does, in place of the entry's doc comment.";

const BUILT_FROM_HELP =
  "The index pattern the source was built from: credited as a remix when it is someone else's.";

const PIECE_OPTION_HELP =
  "The target cell: an id, slug, or reference (/tracker, /of:fid1:.../). A " +
  "space embedded in the reference (//my-space/tracker) supplies --space " +
  "when the flag is absent, and must agree with it when both are given. " +
  '"--piece" is a deprecated name for this flag, still accepted and meaning ' +
  "the same thing.";
const PIECE_OPTION_PATH_HELP = `${PIECE_OPTION_HELP} A path embedded in ` +
  `the reference prefixes the positional path.`;
const PIECE_REGISTRY_LINK_EXAMPLE = [
  cliText(
    `cf piece link ${EX_ID} ${EX_COMP} fid1:abc123 fid1:piece1/pieceRegistry`,
  ),
  `Link the well-known "pieceRegistry" list to a piece field.`,
] as const;

// Enhanced description with workflow tips
function pieceEnvStatus(): string {
  const identity = Deno.env.get("CF_IDENTITY");
  const apiUrl = Deno.env.get("CF_API_URL");
  const space = Deno.env.get("CF_SPACE");
  if (!identity && !apiUrl && !space) return "";
  const lines: string[] = ["", "ENVIRONMENT:"];
  if (identity) {
    lines.push(
      `  CF_IDENTITY = ${identity} (set, no need to pass --identity)`,
    );
  }
  if (apiUrl) {
    lines.push(
      `  CF_API_URL  = ${apiUrl} (set, no need to pass --api-url)`,
    );
  }
  if (space) {
    lines.push(
      `  CF_SPACE    = ${space} (set, no need to pass --space)`,
    );
  }
  return lines.join("\n");
}

const pieceDescription = cliText(`Interact with pieces running on a server.

COMMON WORKFLOWS:
  Deploy:    cf piece new ./pattern.tsx -i ./claude.key -a http://localhost:${ports.toolshed} -s my-space
  Update:    cf piece setsrc --cell <ID> ./pattern.tsx -i ./claude.key -a http://localhost:${ports.toolshed} -s my-space
  Test:      cf piece call --cell <ID> -i ./claude.key -a http://localhost:${ports.toolshed} -s my-space callableName
  Inspect:   cf piece inspect --cell <ID> -i ./claude.key -a http://localhost:${ports.toolshed} -s my-space
${pieceEnvStatus()}
TIPS:
  • Use 'setsrc' for iteration, not repeated 'new' (avoids clutter)
  • After 'cf cell set', run 'cf piece step' to update computed values
  • Path format: forward slashes only (items/0/name, not items[0].name)
  • JSON values: strings need quotes: echo '"hello"' | cf cell set ...`);

/**
 * The target-selection surface every piece data command carries: quiet, the
 * combined URL, the API URL and identity with their environment fallbacks,
 * and the space. `piece` declares them as globals its subcommands inherit;
 * `cf cell get`, `cf cell set` and `cf piece call` have no parent globals, so each carries
 * them as its own.
 *
 * A command that acts on no existing space passes `space: false`, and carries
 * neither the space nor the combined URL that can name one, so that neither
 * is accepted and then ignored.
 */
export function targetOptions(
  // deno-lint-ignore no-explicit-any
  cmd: Command<any>,
  opts: { global: boolean; space?: boolean },
  // deno-lint-ignore no-explicit-any
): Command<any> {
  const space = opts.space ?? true;
  const option = (flags: string, description: string) =>
    opts.global
      ? cmd.globalOption(flags, description)
      : cmd.option(flags, description);
  const env = (name: string, description: string) =>
    opts.global
      ? cmd.globalEnv(name, description, { prefix: "CF_" })
      : cmd.env(name, description, { prefix: "CF_" });
  option("-q,--quiet", "Suppress hints and next-step suggestions");
  if (space) {
    option(
      "-u,--url <url:string>",
      "URL representing a host, space, and piece.",
    );
  }
  env("CF_API_URL=<url:string>", "URL of the fabric server instance.");
  option("-a,--api-url <url:string>", "URL of the fabric server instance.");
  env("CF_IDENTITY=<path:string>", "Path to an identity keyfile.");
  option("-i,--identity <path:string>", "Path to an identity keyfile.");
  if (space) {
    // A chain file is what `cf delegation issue` writes for the identity:
    // the delegations its sessions present to open a space another key
    // owns. A command that acts on no existing space holds none.
    env(
      "CF_DELEGATIONS=<path:string>",
      "Path to a delegation chain file the identity holds.",
    );
    const delegations = [
      "--delegations <path:string>",
      "Path to a delegation chain file the identity holds. Repeatable.",
      { collect: true },
    ] as const;
    if (opts.global) cmd.globalOption(...delegations);
    else cmd.option(...delegations);
    env("CF_SPACE=<space:string>", "The space name or DID.");
    option("-s,--space <space:string>", "The space name or DID");
  }
  return cmd;
}

/**
 * An action that refuses a `--` before it runs.
 *
 * `get` and `set` have no callable section, so a marker on their line closes
 * nothing and sets aside whatever follows it. The raw arguments are what carry
 * the marker: a trailing one sets nothing aside, so the literal arguments
 * cannot tell it from a line that wrote none. `call` is not wrapped — it
 * declares `stopEarly()` and its action reads what the marker set aside, which
 * is the boundary the marker is for.
 */
export function withNoSectionMarker<
  // deno-lint-ignore no-explicit-any
  F extends (this: any, ...args: any[]) => unknown,
>(spelling: string, action: F): F {
  // deno-lint-ignore no-explicit-any
  return function (this: any, ...args: any[]) {
    refuseSectionMarker(spelling, this.getRawArgs());
    return action.apply(this, args);
  } as F;
}

/**
 * The definition of `get`, mounted as `cf cell get`. `spelling` is how the
 * command names itself in its own help and refusals.
 */
// deno-lint-ignore no-explicit-any
function buildGetCommand(spelling: string): Command<any> {
  // deno-lint-ignore no-explicit-any
  const command: Command<any> = new Command()
    .description(
      `Get a value from a piece at a specific path. Omit path to return the full result.

PATH FORMAT: Use forward slashes and numeric indices for arrays.
  ✓ items/0/name    ✓ config/db/host    ✗ items[0].name

ADDRESS: The target is best written in the first positional, as a reference
(it begins with "/"): cf ${spelling} /tracker/items 0/name. A reference names
the piece by handle or by slug, and may carry the space by name or by DID
(//my-space/tracker). --cell takes the same word when a flag suits better, and
is where the bare id and slug spellings go. Put #argument on the piece segment,
before qualifiers or path, to select the arguments cell the way --input does.`,
    )
    .usage(`${pieceUsage} [addressOrPath] [path]`)
    .example(
      cliText(`cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} name`),
      `Get the "name" field from piece result "${EX_PIECE}".`,
    )
    .example(
      cliText(`cf ${spelling} ${EX_ID} ${EX_COMP} /tracker/items 0/name`),
      "Read through a positional reference naming the piece by slug; its " +
        "embedded path applies.",
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} --api-url ${EX_HOST} //${EX_SPACE}/tracker`,
      ),
      "Name the space inside the reference instead of on --space.",
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP} '/of:fid1:abc...#argument' draft`,
      ),
      `Read the piece's arguments cell ("#argument" spells --input).`,
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} data/users/0/email --input`,
      ),
      `Get a nested field value from piece input "${EX_PIECE}".`,
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP} --cell ${EX_PIECE}@session draft`,
      ),
      `Get a value from a session-scoped piece instance.`,
    )
    .example(
      cliText(`cf ${spelling} ${EX_ID} ${EX_COMP_PIECE}`),
      `Get the full result of piece "${EX_PIECE}".`,
    )
    .example(
      cliText(`cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} --step`),
      `Start, recompute, and get the result in one CLI session.`,
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} items --filter '.status == "open"'`,
      ),
      "Return only matching items from an array.",
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} items --select id,title`,
      ),
      "Project each returned item to selected fields.",
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} --select 'topic@,topic.title'`,
      ),
      "Return a field's address, and the fields asked for beside it.",
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} items ` +
          `--schema '{"type":"array","items":{"$link":true}}'`,
      ),
      "Return each item's address instead of its contents.",
    )
    .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_PATH_HELP)
    .option(
      "--input",
      "Read from the piece's input cell instead of result cell (the " +
        '"#argument" suffix on the target spells the same selection)',
    )
    .option(
      "--step",
      "Start and recompute the piece in this session before reading. Under " +
        "server execution every read already recomputes, on the server",
    )
    .option(
      "--no-run",
      "Read what the store holds now, without asking the server to recompute " +
        "a derived value or waiting for it. A value nothing has derived yet " +
        "reads as null",
      { conflicts: ["step"] },
    )
    .option(
      "--json",
      "Select JSON output explicitly. This command always outputs JSON.",
    )
    .option(
      "--filter <predicate:string>",
      "Filter an array with a jq-inspired predicate",
    )
    .option(
      "--select <fields:string>",
      "Project output to comma-separated field paths; a trailing @ asks for " +
        "a position's address, and @ alone for the source's own. An address " +
        "comes back as one reference string, which --cell takes back in",
    )
    .option(
      "--schema <schema:string>",
      "Project output with an inline JSON Schema, @file, or the --select " +
        "field list",
      // Both flags carry the one projection, so a command naming both has not
      // said which shape it wants. Refuse before the read rather than pick.
      { conflicts: ["select"] },
    )
    .arguments("[addressOrPath:string] [path:string]")
    .action(withNoSectionMarker(spelling, getCellValueFromCommand));
  return command;
}

/**
 * The one definition of `set`; see {@link buildGetCommand} for the shape.
 */
// deno-lint-ignore no-explicit-any
function buildSetCommand(spelling: string): Command<any> {
  // deno-lint-ignore no-explicit-any
  const command: Command<any> = new Command()
    .description(
      cliText(
        `Set a value in a piece at a specific path. Reads JSON from stdin.

PATH FORMAT: Use forward slashes and numeric indices for arrays.
  ✓ items/0/name    ✓ config/db/host    ✗ items[0].name

JSON VALUES: Strings need quotes: echo '"hello"' | cf ${spelling} ...

ADDRESS: The target is best written in the first positional, as a reference
(it begins with "/"): a path embedded in it counts, so cf ${spelling}
/tracker/title needs no path argument. A reference names the piece by handle
or by slug, and may carry the space (//my-space/tracker). --cell takes the
same word when a flag suits better, and is where the bare id and slug
spellings go. #argument on the piece segment, before qualifiers and the path,
selects the arguments cell the way --input does, on any of them.`,
      ),
    )
    .usage(`${pieceUsage} [addressOrPath] [path]`)
    .example(
      cliText(
        `echo '"New Name"' | cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} name`,
      ),
      `Set the "name" field in piece result "${EX_PIECE}".`,
    )
    .example(
      cliText(
        `echo '{"foo": "bar"}' | cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} config --input`,
      ),
      `Set a nested object value in piece input "${EX_PIECE}".`,
    )
    .example(
      cliText(
        `echo '"Milk"' | cf ${spelling} ${EX_ID} ${EX_COMP} /of:fid1:abc.../title`,
      ),
      "Write through a positional canonical address; the embedded path is the path.",
    )
    .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_PATH_HELP)
    .option(
      "--input",
      "Write to the piece's input cell instead of result cell (the " +
        '"#argument" suffix on the target spells the same selection)',
    )
    .arguments("[addressOrPath:string] [path:string]")
    .action(withNoSectionMarker(spelling, setCellValueFromCommand));
  return command;
}

/**
 * The one definition of `call`; see {@link buildGetCommand} for the
 * shape.
 */
// deno-lint-ignore no-explicit-any
function buildCallCommand(spelling: string): Command<any> {
  // deno-lint-ignore no-explicit-any
  const command: Command<any> = new Command()
    .description(
      `Invoke a callable within a piece.

The callable name opens the callable's section and "--" closes it: piece-call
options come before the name, the callable's own arguments after it, and the
read options (--select, --schema, --filter) past the marker. Arguments in the
section use the same parser as cf exec. Use --json with an optional inline
value for complete JSON input; bare --json reads JSON from stdin. A single
positional JSON value or "-" stdin sentinel is also accepted. Use --help --json
for machine-readable schema help. Handlers interpret piped input when no input
argument is present.

ADDRESS: The target is best written before the callable name, as a reference
(it begins with "/"): cf ${spelling} /tracker addItem '{"title":"Milk"}'. A
reference names the piece by handle or by slug, and may carry the space
(//my-space/tracker). --cell takes the same word when a flag suits better.
A path on the reference is followed through the link stored there, and the
call goes to the piece that link names, in whichever space it names:
cf ${spelling} //my-space/of:fid1:abc.../inbox/piece receive '{...}'. A path
with no link to a piece at it is refused ("names no piece").`,
    )
    .usage(`${pieceUsage} [address] <callable> [input]`)
    .example(
      cliText(`cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} increment`),
      `Call the "increment" handler on piece "${EX_PIECE}".`,
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} setName '{"value":"My Name"}'`,
      ),
      `Call the "setName" handler with JSON arguments on piece "${EX_PIECE}".`,
    )
    .example(
      cliText(
        `echo '{"value":"My Name"}' | cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} setName -`,
      ),
      `Read the JSON payload from stdin ("-" is the stdin sentinel).`,
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} setName --json '{"value":"My Name"}'`,
      ),
      "Call a handler with explicit inline JSON input.",
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} search --query milk`,
      ),
      `Run the "search" tool using schema-derived flags, which the callable ` +
        `name opens the section for.`,
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP} /of:fid1:abc... addItem '{"title":"Milk"}'`,
      ),
      "Name the target as a positional canonical address before the callable.",
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} addTopic ` +
          `'{"title":"Ship it"}' -- --select topic.title`,
      ),
      "Return only the selected fields of the verb's result.",
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} addTopic ` +
          `'{"title":"Ship it"}' -- ` +
          `--schema '{"properties":{"topic":{"$link":true}}}'`,
      ),
      "Return the address of what the verb returned instead of its contents.",
    )
    .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
    .option(
      "--invocation <id:string>",
      "Idempotency key for a handler call (before the callable name), and " +
        "requires an invocation session. A retry naming the same pair cannot " +
        "commit twice — it settles on the original outcome — but the " +
        "handler body does re-run, so effects outside the transaction " +
        "repeat. Both are minted for the one call when neither is given.",
    )
    .env(
      "CF_INVOCATION_SESSION=<id:string>",
      "Invocation session that this run's invocation ids belong to. The form " +
        "to reach for: a session is what makes an outcome's address " +
        "unguessable, and an environment variable stays out of the process " +
        "listing an argument shows up in.",
      { prefix: "CF_" },
    )
    .option(
      "--invocation-session <id:string>",
      "Override CF_INVOCATION_SESSION for this one call (before the callable " +
        "name): the session this call's invocation id was chosen within, " +
        "since an invocation id is the caller's own word and another caller " +
        "can pick the same one. The pair decides which outcome a replay " +
        "reads, so the same id under another session is another invocation. " +
        "Mint a session per agent run with `cf invocation-session new`, and " +
        "carry that one session on every call of the run.",
    )
    .option(
      "--verbose",
      "Print per-phase wall-clock timings to stderr (before the callable " +
        "name). stdout still carries only the command output.",
    )
    .option(
      "--await",
      "Wait for settlement and receipt readback (before the callable name). " +
        "This is the default; the flag exists so a script can say so " +
        "explicitly. Contradicts --no-wait.",
    )
    .option(
      "--wait <seconds:number>",
      "Bound the settlement wait by a chosen patience, in seconds (before " +
        "the callable name). On expiry the exit is nonzero with the " +
        "invocation id and furthest phase on stderr; the invocation may not " +
        "have executed or committed. Re-invoking under the same id and " +
        "session cannot commit twice — but it runs the handler body again, " +
        "so effects outside the transaction repeat. An expiry is exactly the " +
        "case where you cannot tell whether it committed.",
    )
    .option(
      "--no-wait",
      "Exit once this handling's commit is acknowledged (before the callable " +
        "name), skipping only the receipt readback: stdout reports status " +
        '"committed" plus the receipt address, so `cf cell get --cell <that ' +
        "address>` collects the outcome later without re-running the handler; " +
        "a call naming the same session and --invocation recovers it too, but " +
        "runs the handler body again. The handler still executes here and its " +
        "commit is durable. Handler invocations only.",
    )
    .option(
      "--show-links",
      "Annotate the Invocation JSON with a links dictionary mapping result " +
        "paths to their backing cell addresses, each one reference string " +
        "--cell takes back in (before the callable name). " +
        'The root "/" entry is the result\'s own backing document — the ' +
        "receipt, unless the result is itself a reference, in which case a " +
        'separate "receipt" entry keeps the receipt address; other entries ' +
        "appear only where a path is backed by a different document. Handler " +
        "invocations only — a tool already reports its result cell on stderr.",
    )
    // The three read options are declared so this page names them and a
    // caller who writes one before the callable meets a refusal that can say
    // where it belongs. They are READ from the words past `--`, which is the
    // one position the grammar accepts them in; see lib/verb-section.ts.
    .option(
      "--filter <predicate:string>",
      'Filter an array with a jq-inspired predicate (past the "--" that ' +
        "closes the callable's section)",
    )
    .option(
      "--select <fields:string>",
      'Project output to comma-separated field paths (past the "--" that ' +
        "closes the callable's section)",
    )
    .option(
      "--schema <schema:string>",
      "Project output with an inline JSON Schema, @file, or the --select " +
        'field list (past the "--" that closes the callable\'s section)',
      // Both flags carry the one projection, so a command naming both has not
      // said which shape it wants. Refuse before the call rather than pick.
      { conflicts: ["select"] },
    )
    .stopEarly()
    .arguments("<callable:string> [tail...:string]")
    .action(function (
      options: PieceCallCLIOptions,
      callableArg: string,
      ...tailArgs: string[]
    ) {
      // Both argv-derived arrays are returned by methods on the command
      // Cliffy binds as this action's `this`, so they are read here and
      // handed on as values: the raw arguments a grammar refusal quotes
      // back, and the words past `--` the read step parses. Nothing below
      // this line needs the binding.
      return callFromCommand(
        options,
        spelling,
        callableArg,
        tailArgs,
        this.getRawArgs(),
        this.getLiteralArgs(),
      );
    });
  return command;
}

/**
 * The spelling each data command is mounted at, under the noun it acts on.
 *
 * A command names itself by this in its own help, examples and refusals,
 * because a caller reads back the line they typed rather than the key the
 * command is registered under.
 */
const PIECE_DATA_SPELLINGS = {
  get: "cell get",
  set: "cell set",
  call: "piece call",
} as const;

/**
 * One of the three data commands: `cf cell get`, `cf cell set` or
 * `cf piece call`, picked by `name`.
 */
// deno-lint-ignore no-explicit-any
export function pieceDataCommand(name: "get" | "set" | "call"): Command<any> {
  const builders = {
    get: buildGetCommand,
    set: buildSetCommand,
    call: buildCallCommand,
  };
  return targetOptions(
    builders[name](PIECE_DATA_SPELLINGS[name]),
    { global: false },
  );
}

/**
 * Refuse `--json` on a command that has no machine-readable output.
 *
 * `cf space` declares `--json` globally, so its two target-scoped subcommands
 * inherit an option they have nothing to answer with. Accepting it silently
 * would hand a caller human text where they asked for something to parse.
 */
function refuseJsonOutput(spelling: string, options: { json?: boolean }): void {
  if (!options.json) return;
  throw new ValidationError(
    `'cf ${spelling}' has no machine-readable output, so '--json' does ` +
      `nothing here. Drop it, and read the printed result.`,
    { exitCode: 1 },
  );
}

/**
 * The shared target options, plus the flags the space-level commands add.
 *
 * `quiet` and `label` reach an action from Cliffy's parse rather than from
 * {@link PieceCLIOptions}, which describes only what a target is named with.
 */
interface SpaceCommandCLIOptions extends PieceCLIOptions {
  quiet?: boolean;
  label?: string;
  confirm?: string;
}

/** What the space-level commands below act and report through. */
export interface SpaceCommandDependencies {
  recreateSpaceRootPattern?: typeof recreateSpaceRootPattern;
  createSpace?: typeof createSpace;
  deleteSpace?: typeof deleteSpace;

  /** Where the result goes, stdout unless the caller says otherwise. */
  render?: (value: string) => void;

  /** Where the next steps go, stderr unless the caller says otherwise. */
  hint?: (message: string) => void;
}

/**
 * `recreate-root`, which rebuilds a space's root pattern.
 *
 * `spelling` is how the command names itself in its own help and examples.
 *
 * The target options are attached per command rather than globally, because
 * `cf space` is not a target-scoped noun the way `cf piece` is: its other
 * subcommands read a store on disk and take no server, identity or space.
 */
export function buildRecreateRootCommand(
  spelling: string,
  deps: SpaceCommandDependencies = {},
  // deno-lint-ignore no-explicit-any
): Command<any> {
  const act = async (options: SpaceCommandCLIOptions) => {
    refuseJsonOutput(spelling, options);
    setQuietMode(!!options.quiet);
    const spaceConfig = parseSpaceOptions(options);
    const pieceId = await (
      deps.recreateSpaceRootPattern ?? recreateSpaceRootPattern
    )(spaceConfig);
    (deps.render ?? render)(pieceId);
    (deps.hint ?? hint)(cliText(`NEXT STEPS:
  → Open space in browser: ${spaceConfig.apiUrl}/${spaceConfig.space}/${pieceId}
  → Inspect state:         cf piece inspect --cell ${pieceId} ...`));
  };
  // The options arrive from targetOptions() below, after this chain is built,
  // so the chain is named as `Command<any>` rather than letting Cliffy infer
  // an empty option set for the action from what it can see here.
  // deno-lint-ignore no-explicit-any
  const command: Command<any> = new Command()
    .description(
      "Recreate the root pattern for the explicitly targeted space. Existing identity Home roots require an in-place source update.",
    )
    .usage(spaceUsage)
    .example(
      cliText(`cf ${spelling} ${EX_ID} ${EX_COMP}`),
      `Recreate the root pattern for "${EX_SPACE}".`,
    )
    .example(
      cliText(`cf ${spelling} ${EX_ID} ${EX_URL}`),
      `Recreate the root pattern for "${EX_SPACE}".`,
    );
  return targetOptions(command.action(act), { global: false });
}

/**
 * `space create`, which creates a space owned by the identity and records it
 * in the identity's Home space list.
 */
export function buildCreateSpaceCommand(
  spelling: string,
  deps: SpaceCommandDependencies = {},
  // deno-lint-ignore no-explicit-any
): Command<any> {
  const act = async (options: SpaceCommandCLIOptions) => {
    refuseJsonOutput(spelling, options);
    setQuietMode(!!options.quiet);
    const baseConfig = parseIdentityTargetOptions(options);
    const space = await (deps.createSpace ?? createSpace)(
      baseConfig,
      options.label,
    );
    (deps.render ?? render)(space);
    (deps.hint ?? hint)(cliText(`NEXT STEPS:
  → Open space in browser: ${baseConfig.apiUrl}/${space}
  → Create a piece in it:  cf piece new --space ${space} ...`));
  };
  // deno-lint-ignore no-explicit-any
  const command: Command<any> = new Command()
    .description(
      "Create a new space owned by the identity, with a new random DID, and " +
        "add it to the identity's Home space list. Opening a name or a DID " +
        "never creates a space; this is how one comes into being.",
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} -a http://localhost:${ports.toolshed} --label "Team lunch"`,
      ),
      'Create a space listed as "Team lunch" and print its DID.',
    )
    .option(
      "--label <label:string>",
      "What the space is called in the Home space list.",
    );
  return targetOptions(command.action(act), { global: false, space: false });
}

/**
 * `space delete`, which deletes a space as its sole member
 * (`docs/specs/random-space-identities.md`, "Deleting a space from the command
 * line"). It runs only with `--confirm` naming the space's own DID.
 *
 * `spelling` carries the meaning it has in {@link buildRecreateRootCommand}.
 */
export function buildDeleteSpaceCommand(
  spelling: string,
  deps: SpaceCommandDependencies = {},
  // deno-lint-ignore no-explicit-any
): Command<any> {
  const act = async (options: SpaceCommandCLIOptions) => {
    refuseJsonOutput(spelling, options);
    setQuietMode(!!options.quiet);
    if (options.confirm === undefined) {
      throw new ValidationError(
        "Deleting a space cannot be undone: --confirm <space-DID> has to " +
          "name the space's own DID.",
        { exitCode: 1 },
      );
    }
    const config = parseSpaceOptions(options);
    await (deps.deleteSpace ?? deleteSpace)(config, options.confirm);
    (deps.render ?? render)(`Deleted ${options.confirm}.`);
  };
  // deno-lint-ignore no-explicit-any
  const command: Command<any> = new Command()
    .description(
      "Delete a space, for everyone and for good, as its sole member: the " +
        "one principal its access list names. Each other member is removed " +
        "first with `acl remove`. Runs only with --confirm naming the " +
        "space's own DID.",
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} -a http://localhost:${ports.toolshed} ` +
          "--space did:key:z6Mk... --confirm did:key:z6Mk...",
      ),
      "Delete a space whose access list names only the identity.",
    )
    .option(
      "--confirm <space-did:string>",
      "The space's own DID, which a mistyped --space never resolves to.",
    );
  return targetOptions(command.action(act), { global: false });
}

/**
 * `id retire`, which deletes the identity's data on a server that nobody else
 * can read, then its Home space
 * (`docs/specs/random-space-identities.md`, "Retiring an identity"). It runs
 * only with `--confirm` naming the identity's own DID.
 */
export function buildRetireIdentityCommand(
  deps: {
    retireIdentity?: typeof retireIdentity;
    render?: (value: string) => void;
  } = {},
  // deno-lint-ignore no-explicit-any
): Command<any> {
  const act = async (options: SpaceCommandCLIOptions) => {
    refuseJsonOutput("id retire", options);
    setQuietMode(!!options.quiet);
    if (options.confirm === undefined) {
      throw new ValidationError(
        "Retiring an identity cannot be undone: --confirm <identity-DID> " +
          "has to name the identity's own DID.",
        { exitCode: 1 },
      );
    }
    const show = deps.render ?? render;
    await (deps.retireIdentity ?? retireIdentity)(
      parseIdentityTargetOptions(options),
      options.confirm,
      ({ space, outcome, reason }) =>
        show(
          reason === undefined
            ? `${outcome} ${space}`
            : `${outcome} ${space}: ${reason}`,
        ),
    );
    show(
      "Only spaces nobody else can read were deleted. Every space anyone " +
        "else can read was kept, with what the identity wrote there, and so " +
        "was every space such a space records.",
    );
  };
  // deno-lint-ignore no-explicit-any
  const command: Command<any> = new Command()
    .description(
      "Delete, for good, the identity's spaces on the server that nobody " +
        "else can read, among those its Home space lists and those they " +
        "record through inSpace, then its Home space. A space anyone else " +
        "can read is kept, and a space none of these records name is left " +
        "in place. Each line names a space and whether it was deleted, already " +
        "deleted, absent, or kept, with why. A failure stops before the " +
        "Home space; running again carries on. Runs only with --confirm " +
        "naming the identity's own DID.",
    )
    .example(
      cliText(
        `cf id retire ${EX_ID} -a http://localhost:${ports.toolshed} ` +
          "--confirm did:key:z6Mk...",
      ),
      "Retire the identity in the keyfile from that server.",
    )
    .option(
      "--confirm <identity-did:string>",
      "The identity's own DID, which no other keyfile has.",
    );
  return targetOptions(command.action(act), { global: false, space: false });
}

/**
 * `get-label`, which reports the effective CFC label view at a cell path.
 *
 * `spelling` carries the meaning it has in {@link buildRecreateRootCommand}.
 */
// deno-lint-ignore no-explicit-any
export function buildGetLabelCommand(spelling: string): Command<any> {
  // deno-lint-ignore no-explicit-any
  const command: Command<any> = new Command()
    .description(
      `Get the effective CFC label view for a piece data path.

The returned paths are relative to the selected path. The view includes
declared, derived, and link-carried labels. Omit path to inspect the root.`,
    )
    .usage(`${pieceUsage} [path]`)
    .example(
      cliText(`cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} messages/0/body`),
      "Get the effective label on a nested result value.",
    )
    .example(
      cliText(`cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} secret --input`),
      "Get the effective label on an input value.",
    )
    .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_PATH_HELP)
    .option(
      "--input",
      "Read from the piece's input cell instead of result cell (the " +
        '"#argument" reference suffix spells the same selection)',
    )
    .option(
      "--json",
      "Select JSON output explicitly. This command always outputs JSON.",
    )
    .arguments("[path:string]");
  return targetOptions(command.action(getCellCfcLabelFromCommand), {
    global: false,
  });
}

/**
 * `set-label`, which records a declared CFC label at a cell path.
 *
 * `spelling` carries the meaning it has in {@link buildRecreateRootCommand}.
 */
// deno-lint-ignore no-explicit-any
export function buildSetLabelCommand(spelling: string): Command<any> {
  // deno-lint-ignore no-explicit-any
  const command: Command<any> = new Command()
    .description(
      cliText(
        `Set the declared CFC label at a piece data path from JSON on stdin.

INPUT: An object with confidentiality and/or integrity arrays, plus an optional
observes value: value, shape, enumerate, or followRef.

The command records the label through the same checked write operation used for
piece data. Without --dangerously-allow-lowering-confidentiality it never changes
raw CFC metadata, and confidentiality may only become more restrictive. An
integrity update may keep or remove existing claims, but cannot add trust.
Conflicting observation classes are rejected. If observes is omitted, an
existing unambiguous class is preserved. The command returns the updated
effective label view.

With --dangerously-allow-lowering-confidentiality, the command lowers
confidentiality at the path instead, rewriting the stored CFC metadata: every
stored clause the input's confidentiality list does not name is removed from
the declared label, from the labels derived from what was written there (the
shape and value entries get-label shows), and from a link's own label. The
input holds confidentiality alone, naming only clauses the path already
stores. Labels at other paths, an ancestor's included, are not changed. A write
redirect at the path is followed, as a write follows it, and the labels where
it leads are lowered; with --link-slot, the labels of the link stored at the
path are lowered instead. Use --link-slot when a lowering refuses on the label
of a write redirect the path follows: the clause is on the link itself, not on
where it leads.`,
      ),
    )
    .usage(`${pieceUsage} [path]`)
    .example(
      cliText(
        `echo '{"confidentiality":["team"]}' | cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} notes`,
      ),
      "Add a confidentiality requirement to a result value.",
    )
    .example(
      cliText(
        `echo '{"integrity":[],"observes":"value"}' | cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} draft --input`,
      ),
      "Remove declared integrity claims from an input value.",
    )
    .example(
      cliText(
        `echo '{"confidentiality":[]}' | cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} queue --dangerously-allow-lowering-confidentiality`,
      ),
      "Remove every confidentiality clause stored at a value you own.",
    )
    .example(
      cliText(
        `echo '{"confidentiality":[]}' | cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} profile --dangerously-allow-lowering-confidentiality --link-slot`,
      ),
      "Remove the confidentiality clauses a link stores on itself.",
    )
    .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_PATH_HELP)
    .option(
      "--input",
      "Write to the piece's input cell instead of result cell (the " +
        '"#argument" reference suffix spells the same selection)',
    )
    .option(
      "--dangerously-allow-lowering-confidentiality",
      "Remove every confidentiality clause stored at the path that the " +
        "input does not name, from every label there. Allowed only in the " +
        "identity's own space (the space whose DID is the identity's), and " +
        "only for clauses whose every alternative stands for the identity " +
        "alone: its DID, User, Context or Resource naming it, or its own " +
        "space as Space or PersonalSpace. Refused when the path also shows " +
        "a clause the input does not name from an ancestor's or wildcard " +
        "label, a write redirect's own label, or the piece's own schema. " +
        "Records a receipt of the removal, readable by the identity alone, " +
        "in that space.",
    )
    .option(
      "--link-slot",
      "With --dangerously-allow-lowering-confidentiality, lower the labels " +
        "of a link stored at the path itself, write redirect included, " +
        "rather than following a write redirect there to the labels where " +
        "it leads. The labels of the link's target are left as they are. " +
        "Needed when a lowering refuses on the label of a write redirect the " +
        "path follows.",
    )
    .option(
      "--json",
      "Select JSON output explicitly. This command always outputs JSON.",
    )
    .arguments("[path:string]");
  return targetOptions(command.action(setCellCfcLabelFromCommand), {
    global: false,
  });
}

/**
 * `release-by-intent`, which releases named confidentiality clauses stored at
 * a cell path on the signed request of the space's owner (spec §8.12.7 route
 * 2d).
 *
 * `spelling` carries the meaning it has in {@link buildRecreateRootCommand}.
 */
// deno-lint-ignore no-explicit-any
export function buildReleaseByIntentCommand(spelling: string): Command<any> {
  // deno-lint-ignore no-explicit-any
  const command: Command<any> = new Command()
    .description(
      cliText(
        `Release CFC clauses stored at a piece data path, as its space's owner.

Without --clause, the command lists every confidentiality clause stored at the
path, each with its canonical clause digest and the labels holding it, and the
document's other stored positions holding any of them, and changes nothing.

With --clause, it releases the clauses named, whoever they stand for: each
comes off every label stored at the path, the declared label, the labels
derived from what was written there (existence and membership included), and
a link's own label. Labels at other paths, an ancestor's included, the value,
and integrity labels are not changed. The path names one stored position: the
links it crosses are followed to the document it lands in, a link stored at
the path is not, and a "*" segment names the wildcard position stored there,
such as a list's per-element templates, and none of the elements it covers.
Each other position holding a clause is a release of its own, and the command
names them.

The command shows the document, the path, and each clause that comes off and
stays, and asks you to type "release". Only then does it sign the request
with the identity, which must be the space's owner, and commit the release
together with a record of it, holding the signed request. The space's owner is
the owner its access list names; with no access list stored, it is the space's
own DID, as in a home space; and a stored list naming no valid owner has none,
so no release is possible there. With --clause it runs only with standard
input and standard error at a terminal, and only for the space's owner, and
nothing skips the confirmation. The store checks the signature, the owner,
and that the labels are still the ones you were shown; a request is used
once.`,
      ),
    )
    .usage(`${pieceUsage} [path]`)
    .example(
      cliText(`cf ${spelling} ${EX_ID} ${EX_COMP_PIECE}`),
      "List the clauses stored at a result's root, with their digests.",
    )
    .example(
      cliText(
        `cf ${spelling} ${EX_ID} ${EX_COMP_PIECE} --clause 3gYWzS --clause oYjOtO`,
      ),
      "Release two clauses at the root, named by digest prefixes.",
    )
    .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_PATH_HELP)
    .option(
      "--input",
      "Release at the piece's input cell instead of result cell (the " +
        '"#argument" reference suffix spells the same selection)',
    )
    .option(
      "--clause <digest:string>",
      "The canonical clause digest of a clause to release, or a prefix of " +
        "it that names one stored clause alone. Repeat for each clause.",
      { collect: true },
    )
    .option(
      "--json",
      "Select JSON output explicitly. This command always outputs JSON.",
    )
    .arguments("[path:string]");
  return targetOptions(
    command.action(releaseCellConfidentialityByIntentFromCommand),
    { global: false },
  );
}

export const piece = targetOptions(
  new Command()
    .name("piece")
    .description(pieceDescription)
    .error((error, command) => {
      const args = command.getMainCommand().getRawArgs();
      if (reservesStdoutForCommandOutput(args)) {
        throw error;
      }
    })
    .default("help"),
  { global: true },
)
  /* piece ls */
  .command("ls", "List pieces registered in the space.")
  .usage(spaceUsage)
  .example(
    cliText(`cf piece ls ${EX_ID} ${EX_COMP}`),
    `Display the registered pieces in "${EX_SPACE}".`,
  )
  .example(
    cliText(`cf piece ls ${EX_ID} ${EX_URL}`),
    `Display the registered pieces in "${EX_SPACE}".`,
  )
  .option("--json", "Output machine-readable JSON.")
  .action(listPiecesFromCommand)
  /* piece slugs */
  .command(
    "slugs",
    "List the space's slugs and the piece each resolves to. The index " +
      "covers slugs assigned since it existed; an older slug still " +
      "resolves but is not listed.",
  )
  .usage(spaceUsage)
  .example(
    cliText(`cf piece slugs ${EX_ID} ${EX_COMP}`),
    `List the slugs of "${EX_SPACE}".`,
  )
  .option("--json", "Output machine-readable JSON.")
  .action(listSlugsFromCommand)
  /* piece search */
  .command("search", "Search input and result data in registered pieces.")
  .usage(`${spaceUsage} <query>`)
  .example(
    cliText(`cf piece search ${EX_ID} ${EX_COMP} "meeting notes"`),
    `Find pieces containing "meeting notes" in nested input or result data.`,
  )
  .example(
    cliText(`cf piece search ${EX_ID} ${EX_URL} invoice --json`),
    `Return matching pieces as machine-readable JSON.`,
  )
  .arguments("<query:string>")
  .option("--json", "Output machine-readable JSON.")
  .action(searchPiecesFromCommand)
  /* piece new */
  .command("new", "Create a new piece with a pattern.")
  .usage(`${spaceUsage} [main]`)
  .example(
    cliText(`cf piece new ${EX_ID} ${EX_COMP} ./main.tsx`),
    `Create a new piece, using ./main.tsx as source.`,
  )
  .example(
    cliText(`cf piece new ${EX_ID} ${EX_URL} ./main.tsx`),
    `Create a new piece, using ./main.tsx as source.`,
  )
  .example(
    cliText(
      `cf piece new ${EX_ID} ${EX_COMP} --root ./patterns ./patterns/wip/main.tsx`,
    ),
    `Create a piece that can import from parent directories within ./patterns.`,
  )
  .example(
    cliText(
      `cf piece new ${EX_ID} ${EX_COMP} ./main.tsx --slug project-notes --force`,
    ),
    `Create a piece and take "project-notes" from whatever it names now.`,
  )
  .example(
    cliText(
      `cf piece new ${EX_ID} ${EX_COMP} --from-index <patternId> --pattern-index-url https://index.example`,
    ),
    `Create a piece from a published pattern, deployed the way run_pattern deploys one.`,
  )
  .example(
    cliText(`cf piece new ${EX_ID} ${EX_COMP} --from-link a-k3x9AbCdEf@beta`),
    `Create a piece from what a shared link names now, here its beta.`,
  )
  .arguments("[main:string]")
  .option(
    "--from-index <patternId:string>",
    "Create the piece from this published pattern instead of local source.",
    {
      conflicts: [
        "version-entry",
        "main-export",
        "root",
        "repository",
        "test",
        "datafile",
      ],
    },
  )
  .option(
    "--from-link <link:string>",
    "Create the piece from the shared version a pattern link names now, as --from-index would; cf pattern link prints one.",
    {
      conflicts: [
        "from-index",
        "request-key",
        "version-entry",
        "main-export",
        "root",
        "repository",
        "test",
        "datafile",
      ],
    },
  )
  .env(
    "CF_PATTERN_INDEX_URL=<url:string>",
    "Base URL of the pattern index --from-index and --from-link read.",
    { prefix: "CF_" },
  )
  .option(
    "--pattern-index-url <url:string>",
    "Base URL of the pattern index --from-index and --from-link read; the deployment's by default.",
  )
  .option("--no-index-version", NO_INDEX_VERSION_HELP)
  .option("--keep-private", KEEP_PRIVATE_HELP)
  .option("--version-entry <path:string>", VERSION_ENTRY_HELP)
  .option("--version-origin <origin:string>", VERSION_ORIGIN_HELP)
  .option("--version-description <text:string>", VERSION_DESCRIPTION_HELP)
  .option("--built-from <patternId:string>", BUILT_FROM_HELP)
  .option(
    "--request-key <key:string>",
    "Reuse a creation request after an uncertain result without creating another piece.",
  )
  .option(
    "--input-file <path:string>",
    "Initialize the piece with a JSON object from this file before starting or registering it.",
  )
  .option("--no-start", "Only set up the piece without starting it")
  .option(
    "--main-export <export:string>",
    'Named export from entry for pattern definition. Defaults to "default".',
  )
  .option(
    "--root <path:string>",
    "Root directory for imports and authored source paths. Use a repository root to preserve repository-relative paths.",
  )
  .option(
    "--repository <repository:string>",
    "Repository locator associated with the authored source (stored exactly as supplied).",
  )
  .option(
    "--test <path:string>",
    "Attach a test pattern source file to the deployed source package. Repeatable.",
    { collect: true },
  )
  .option(
    "--datafile <path:string>",
    "Attach a data file to the deployed source package. Repeatable.",
    { collect: true },
  )
  .option("--slug <slug:string>", "Slug URL/address for this piece.")
  .option(
    "--force",
    "Take the slug even when it already points somewhere.",
    { depends: ["slug"] },
  )
  .option(
    "--dangerously-allow-incompatible-schema",
    "Accepted for deploy-script symmetry; a new piece has no previous schema to compare.",
  )
  .option(
    "--json",
    'Output {"pieceId", "name"} as JSON; name only from the index, when it has one.',
  )
  .action(newPieceFromCommand)
  /* piece set-slug */
  .command(
    "set-slug",
    "Set a slug redirect to a piece or cell link.",
  )
  .usage(`${spaceUsage} <slug> <source>`)
  .example(
    cliText(`cf piece set-slug ${EX_ID} ${EX_COMP} project-notes fid1:piece1`),
    `Set slug "project-notes" to piece "fid1:piece1".`,
  )
  .example(
    cliText(
      `cf piece set-slug ${EX_ID} ${EX_COMP} latest-note old-slug --resolve-before-linking`,
    ),
    `Set slug "latest-note" to the cell currently resolved by "old-slug".`,
  )
  .example(
    cliText(
      `cf piece set-slug ${EX_ID} ${EX_COMP} project-notes fid1:piece2 --force`,
    ),
    `Take "project-notes" from whatever it names now.`,
  )
  .arguments("<slug:string> <source:string>")
  .option(
    "--resolve-before-linking",
    "Resolve the source cell before writing it as the slug redirect target.",
  )
  .option(
    "--force",
    "Take the name even when it already points somewhere.",
  )
  .action(setPieceSlugFromCommand)
  /* piece step */
  .command("step", "Run a single scheduling step: start → idle → synced → stop")
  .usage(pieceUsage)
  .example(
    cliText(`cf piece step ${EX_ID} ${EX_COMP_PIECE}`),
    `Start, wait for idle+synced, then stop piece "${EX_PIECE}".`,
  )
  .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
  .action(stepPieceFromCommand)
  /* piece apply */
  .command("apply", "Pass in new inputs to the target piece")
  .usage(pieceUsage)
  .example(
    cliText(`echo '{"foo":5}' | cf piece apply ${EX_ID} ${EX_COMP_PIECE}`),
    `Applies the input '{"foo":5}' to piece "${EX_PIECE}".`,
  )
  .example(
    cliText(`echo '{"foo":5}' | cf piece apply ${EX_ID} ${EX_URL}`),
    `Applies the input '{"foo":5}' to piece "${EX_PIECE}".`,
  )
  .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
  .action(applyPieceInputFromCommand)
  /* piece call */
  .command("call", pieceDataCommand("call"))
  /* piece getsrc */
  .command("getsrc", "Retrieve the pattern source for the given piece.")
  .usage(`${pieceUsage} <outpath>`)
  .example(
    cliText(`cf piece getsrc ${EX_ID} ${EX_COMP_PIECE} ./out`),
    `Retrieve the source for "${EX_PIECE}" and place in ./out`,
  )
  .example(
    cliText(`cf piece getsrc ${EX_ID} ${EX_URL} ./out`),
    `Retrieve the source for "${EX_PIECE}" and place in ./out`,
  )
  .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
  .option(
    "--json",
    "Print the source state the saved files were read at as JSON: piece, patternIdentity, symbol, revisionId when the piece keeps a source log, and origin when it follows one.",
  )
  .arguments("<outpath:string>")
  .action(savePiecePatternFromCommand)
  /* piece setsrc */
  .command(
    "setsrc",
    cliText(`Update the pattern source for the given piece.

--expect makes the update conditional on the pattern a caller read ('cf piece
inspect --pattern-identity --json' or 'cf piece getsrc --json' reports it): a
piece on another pattern when the update reads it, or whose source any other
write changes between that read and the commit, is refused, leaving the
piece's source as it was, with exit status 3. A serving deployment whose
runtime predates this refuses the second case as a failure, with exit status
1. --expect-revision does the same for the revision the piece's source log
ends at ('getsrc --json' reports it as revisionId; none for an empty log),
which also catches a piece moved off a pattern and back. --revision-id gives
the revision the update appends the caller's id; a log that already holds it
is refused with exit status 3. A serving deployment that does not take these
two is sent nothing, and the command exits 5. --json prints the update's
receipt as JSON, or in its place an object whose code says why there is none:
source-moved or revision-exists (exit 3), revision-unsupported (exit 5),
incompatible (the piece's retained state cannot take the source; exit 1),
invalid-arguments (refused before anything was sent), or outcome-unknown.`),
  )
  .usage(`${pieceUsage} <main>`)
  .example(
    cliText(`cf piece setsrc ${EX_ID} ${EX_COMP_PIECE} ./main.tsx`),
    `Update the source for "${EX_PIECE}" with ./main.tsx`,
  )
  .example(
    cliText(`cf piece setsrc ${EX_ID} ${EX_URL} ./main.tsx`),
    `Update the source for "${EX_PIECE}" with ./main.tsx`,
  )
  .example(
    cliText(`cf piece setsrc ${EX_ID} ${EX_COMP_PIECE} --check ./main.tsx`),
    `Check whether ./main.tsx can replace the source for "${EX_PIECE}" without writing.`,
  )
  .example(
    cliText(
      `cf piece setsrc ${EX_ID} ${EX_COMP_PIECE} --expect <identity>#default --json ./main.tsx`,
    ),
    `Update the source only while "${EX_PIECE}" runs that pattern, and print the receipt as JSON.`,
  )
  .example(
    cliText(
      `cf piece setsrc ${EX_ID} ${EX_COMP_PIECE} --expect <identity>#default --expect-revision <revision> --revision-id <new-id> --json ./main.tsx`,
    ),
    `Update the source only while "${EX_PIECE}" runs that pattern at that revision, recording the update as revision <new-id>.`,
  )
  .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
  .option(
    "--main-export <export:string>",
    'Named export from entry for pattern definition. Defaults to "default".',
  )
  .option(
    "--root <path:string>",
    "Root directory for imports and authored source paths. Use a repository root to preserve repository-relative paths.",
  )
  .option(
    "--repository <repository:string>",
    "Repository locator associated with the authored source (stored exactly as supplied).",
  )
  .option(
    "--test <path:string>",
    "Attach a test pattern source file to the deployed source package. Repeatable.",
    { collect: true },
  )
  .option(
    "--datafile <path:string>",
    "Attach a data file to the deployed source package. Repeatable.",
    { collect: true },
  )
  .option(
    "--dangerously-allow-incompatible-schema",
    "Replace the source even when pattern or retained-link schema compatibility cannot be proven, or when the current pattern cannot be loaded at all.",
  )
  .option(
    "--origin <origin:string>",
    "Record this origin (a system: ref or fabric URL) with the revision, so the piece follows it from then on. Without it, setsrc detaches the piece.",
  )
  .option("--no-index-version", NO_INDEX_VERSION_HELP)
  .option("--keep-private", KEEP_PRIVATE_HELP)
  .option("--version-entry <path:string>", VERSION_ENTRY_HELP)
  .option("--version-origin <origin:string>", VERSION_ORIGIN_HELP)
  .option("--version-description <text:string>", VERSION_DESCRIPTION_HELP)
  .option("--built-from <patternId:string>", BUILT_FROM_HELP)
  .option(
    "--expect <pattern:string>",
    "Update only while the piece runs this pattern, as <identity>#<symbol>, and no other write changes its source during the update.",
  )
  .option(
    "--expect-revision <revision:string>",
    "Update only while the piece's source log ends at this revision, or is empty for none, and no other write changes its source during the update.",
  )
  .option(
    "--revision-id <id:string>",
    "Record the update as the source revision with this id (1 to 128 letters, digits, '.', '_', ':' or '-'), refused if the piece's source log already holds it.",
  )
  .option(
    "--check",
    "Report whether the source could replace the piece's current one, without issuing storage writes. Exits non-zero when it could not.",
  )
  .option(
    "--json",
    "Print the update's receipt as JSON: piece, patternIdentity, symbol, revisionId, seq, origin when the piece follows one, and refresh. A receipt means the source was committed, whatever the exit status. Without one, prints { code, message }, code being source-moved, revision-exists, revision-unsupported, incompatible, invalid-arguments or outcome-unknown.",
    { conflicts: ["check"] },
  )
  .arguments("<main:string>")
  .error(printSetsrcUsageErrorJson)
  .action(setsrcFromCommand)
  /* piece follow */
  .command(
    "follow",
    cliText(
      `Point a piece at a source origin and adopt what it serves now.

From then on the piece follows the origin: opening it adopts each later
release. This is how a piece created detached is put on the lifecycle a
release reaches — a profile made before the runtime claimed origins for
the children of system pieces, say:

  cf piece follow --cell <profile> system:system/profile-home/profile-home.tsx

The origin is recorded with the revision, and the source adopted is what it
serves now. A plain 'setsrc' detaches instead; 'setsrc --origin' records an
origin over source you supply. Against a deployment that serves piece
lifecycle verbs, its serving runtime resolves the origin, reviews what it
serves, and commits the follow; there, a piece addressed at a scope
(<id>@user, <id>@session) is followed on your instance of it.

--expect and --expect-revision make the follow conditional on the source state
a caller inspected ('cf piece inspect --pattern-identity --json' reports both):
a piece that is off either pin is refused, writing nothing, with exit status 3.`,
    ),
  )
  .example(
    cliText(
      `cf piece follow ${EX_ID} ${EX_COMP_PIECE} system:system/profile-home/profile-home.tsx`,
    ),
    `Make "${EX_PIECE}" follow the deployment's profile pattern.`,
  )
  .example(
    cliText(
      `cf piece follow ${EX_ID} ${EX_COMP_PIECE} --expect <identity>#default --expect-revision none system:system/fabrichat/room.tsx`,
    ),
    `Follow only while "${EX_PIECE}" runs that pattern and its source log is empty.`,
  )
  .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
  .option(
    "--expect <pattern:string>",
    "Follow only while the piece runs this pattern, as <identity>#<symbol>.",
  )
  .option(
    "--expect-revision <revision:string>",
    "Follow only while the piece's source log ends at this revision, or is " +
      "empty for none.",
  )
  .option(
    "--dangerously-allow-incompatible-schema",
    "Accept the reviewed incompatibility, including a current pattern " +
      "that cannot be loaded. Stored-input validation and " +
      "source-transition protections still apply.",
  )
  .arguments("<origin:string>")
  .action(followPieceSourceAction)
  /* piece inspect */
  .command("inspect", "Inspect detailed information about a piece")
  .usage(pieceUsage)
  .example(
    cliText(`cf piece inspect ${EX_ID} ${EX_COMP_PIECE}`),
    `Inspect detailed information about piece "${EX_PIECE}".`,
  )
  .example(
    cliText(`cf piece inspect ${EX_ID} ${EX_URL}`),
    `Inspect detailed information about piece "${EX_PIECE}".`,
  )
  .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
  .option("--json", "Output raw JSON data")
  .option(
    "--summary",
    "Show a compact summary: scalars only, arrays/objects replaced with type descriptors, $-prefixed internal keys omitted",
  )
  .option(
    "--pattern-identity",
    "Print the piece's source pin and nothing else — pattern identity, export symbol, current source revision, and whether the reference's source is verifiably retained — without running the piece or pulling its input, result, or link graph",
    { conflicts: ["summary"] },
  )
  .action(inspectPieceFromCommand)
  /* piece survey */
  .command(
    "survey",
    "Survey a holder's collection into a plan: one cheap read per piece, cross-checked against the piece registry (a --list survey claims no containment and is not cross-checked). Read-only.",
  )
  .usage(pieceUsage)
  .example(
    cliText(
      `cf piece survey ${EX_ID} ${EX_COMP_PIECE} --path topics --out plan.jsonl`,
    ),
    "Survey the holder's topics collection into plan.jsonl.",
  )
  .option(
    "-c,--cell, --piece <cell:string>",
    `${PIECE_OPTION_HELP} The holder whose collection is surveyed.`,
  )
  .option(
    "--path <path:string>",
    "Path to the collection inside the holder's document; segments joined with '/'.",
  )
  .option(
    "--side <side:string>",
    "Which document holds the collection: input (the default) or result.",
  )
  .option(
    "--list <piece:string>",
    "Survey this piece instead of a collection. Repeatable.",
    { collect: true, conflicts: ["cell", "path", "side"] },
  )
  .option(
    "--retarget <spec:string>",
    "Stamp a retarget onto one phase's rows, as <phase>=<main.tsx>[@rev]. A collection's members carry the path's last segment as their phase; the holder carries 'holder'. Repeatable.",
    { collect: true },
  )
  .option(
    "--root <path:string>",
    "Root directory for every --retarget source.",
  )
  .option(
    "--test <path:string>",
    "Attach a test source file to every --retarget source. Repeatable.",
    { collect: true },
  )
  .option(
    "--datafile <path:string>",
    "Attach a data file to every --retarget source. Repeatable.",
    { collect: true },
  )
  .option(
    "--main-export <symbol:string>",
    "The export every --retarget source runs, recorded as each row's symbol; the default export otherwise.",
  )
  .option(
    "--dangerously-allow-incompatible-schema",
    "Stamp allowIncompatible onto every retarget row. The apply honors only the row field, so the plan shows exactly which rows run with the compatibility gate open.",
  )
  .option(
    "--validator <path:string>",
    "A JSON-schema file each piece's result is read under; pieces that fail it are named on stderr.",
  )
  .option(
    "--diff <plan:string>",
    "Report this survey against the plan it verifies instead of emitting it: every planned piece as moved as planned, still outstanding, or moved to something the plan did not ask for. Exits nonzero unless every planned row converged.",
  )
  .option("--out <file:string>", "Write the plan to a file instead of stdout.")
  .option(
    "--json",
    "Write the full survey result as JSON to stdout instead of the plan, or the diff when --diff names a plan.",
    { conflicts: ["out"] },
  )
  .action(surveyFromCommand)
  /* piece repair */
  .command(
    "repair",
    "Run a caller-supplied fixer over the selection's stored input documents",
  )
  .usage(pieceUsage)
  .example(
    cliText(
      `cf piece repair ${EX_ID} ${EX_COMP_PIECE} --path topics --fixer fix.ts`,
    ),
    "Report what the fixer would change, writing nothing.",
  )
  .option(
    "-c,--cell, --piece <cell:string>",
    `${PIECE_OPTION_HELP} The holder whose collection is repaired.`,
  )
  .option(
    "--path <path:string>",
    "Path to the collection inside the holder's document; segments joined with '/'.",
  )
  .option(
    "--side <side:string>",
    "Which document holds the collection: input (the default) or result.",
  )
  .option(
    "--list <piece:string>",
    "Repair this piece instead of a collection. Repeatable.",
    { collect: true, conflicts: ["cell", "path", "side"] },
  )
  .option(
    "--fixer <path:string>",
    "A TypeScript module whose default export is the fixer: a pure transform from a piece's stored input document to the document it should hold.",
    { required: true },
  )
  .option(
    "--plan <file:string>",
    "Execute this plan's rows, in its order, under its document-hash preconditions.",
  )
  .option(
    "--apply",
    "Write the documents the fixer produces. Without it the run is the dry report: the exact per-piece diff, and no write at all.",
  )
  .option(
    "--out <file:string>",
    "Write the emitted plan to a file instead of stdout.",
  )
  .option(
    "--json",
    "Write the full repair report to stdout instead of the plan, in the canonical FabricValue JSON encoding — a diffed document may hold values plain JSON cannot carry.",
    { conflicts: ["out"] },
  )
  .action(repairFromCommand)
  /* piece retarget */
  .command(
    "retarget",
    "Apply a plan's retarget rows: serial, in plan order, each row's precondition proved before its write, stopping at the first failure with every unattempted piece named. Dry by default.",
  )
  .usage(spaceUsage)
  .example(
    cliText(`cf piece retarget ${EX_ID} ${EX_COMP} --plan plan.jsonl --apply`),
    "Move every piece the plan names onto the source its row resolves.",
  )
  .option(
    "--plan <file:string>",
    "The plan this run applies. It is the whole input: it names the pieces, the reference each must still be on, and the source each moves to.",
    { required: true },
  )
  .option(
    "--accept-unretained <piece:string>",
    "Accept, by name, that this piece could not be rolled back once moved — its prior source is not retained — and move it anyway. Required by --apply for every such row; a dry run needs none. The refusal that asks for the acceptance names each such piece in exactly the form this flag takes. Repeatable, one piece at a time: there is no flag that accepts all of them. The other way past is to supply the legacy source, so a reversal has something to restore.",
    { collect: true },
  )
  .option(
    "--apply",
    "Write each row's source. Without it the run is the classification alone: where every piece stands against its own row, and no write at all.",
  )
  .option(
    "--group-size <count:integer>",
    "Pieces one session serves before it is replaced, so the warm-up amortizes while the pieces live at once stay bounded. A group boundary is a resume point.",
  )
  .option(
    "--out <file:string>",
    "Write the report to a file instead of streaming it to stdout, in the canonical FabricValue JSON encoding.",
  )
  .option(
    "--json",
    "Write the whole report to stdout as one document in the canonical FabricValue JSON encoding, instead of streaming a line per row.",
    { conflicts: ["out"] },
  )
  .action(retargetFromCommand)
  /* piece rollback */
  .command(
    "rollback",
    "Reverse a retarget from its own plan: each row returns to the retained revision carrying the reference it recorded, under the same preconditions, stop, and resume the retarget runs on. Dry by default.",
  )
  .usage(spaceUsage)
  .example(
    cliText(`cf piece rollback ${EX_ID} ${EX_COMP} --plan plan.jsonl --apply`),
    "Return every piece the retarget moved to the revision it was on.",
  )
  .option(
    "--plan <file:string>",
    "The retarget plan this run reverses. There is no second artifact: the rollback is derived from it, each row's precondition being the reference that row produced.",
    { required: true },
  )
  .option(
    "--accept-unretained <piece:string>",
    "Accept, by name, that this piece cannot be rolled back — its prior source is not retained — and leave it out of the reversal. The refusal that asks for the acceptance names each such piece in exactly the form this flag takes. Repeatable, one piece at a time: there is no flag that accepts all of them. The other way past an unretained row is to supply its legacy source and retarget onto it.",
    { collect: true },
  )
  .option(
    "--apply",
    "Restore each row's revision. Without it the run is the classification alone: where every piece stands against its own row, and no write at all.",
  )
  .option(
    "--group-size <count:integer>",
    "Pieces one session serves before it is replaced, so the warm-up amortizes while the pieces live at once stay bounded. A group boundary is a resume point.",
  )
  .option(
    "--out <file:string>",
    "Write the report to a file instead of streaming it to stdout, in the canonical FabricValue JSON encoding.",
  )
  .option(
    "--json",
    "Write the whole report to stdout as one document in the canonical FabricValue JSON encoding, instead of streaming a line per row.",
    { conflicts: ["out"] },
  )
  .action(rollbackFromCommand)
  /* piece restore */
  .command(
    "restore",
    "Return one piece to a retained revision of its own source log. Dry by default: without --revision the run lists what the piece could be returned to, and with one but without --apply it is the preflight for that revision.",
  )
  .usage(pieceUsage)
  .example(
    cliText(`cf piece restore ${EX_ID} ${EX_COMP_PIECE}`),
    "List the revisions this piece could be returned to.",
  )
  .option(
    "-c,--cell, --piece <cell:string>",
    `${PIECE_OPTION_HELP} The piece to restore.`,
  )
  .option(
    "--revision <id:string>",
    "The revision to restore, from the piece's own source log. Without it the run lists them.",
  )
  .option(
    "--apply",
    "Restore the named revision. Without it nothing is written.",
  )
  .option(
    "--json",
    "Write the whole outcome to stdout as JSON instead of a line per revision.",
  )
  .action(restoreFromCommand)
  /* piece view */
  .command("view", "Display the rendered view for a piece")
  .usage(pieceUsage)
  .example(
    cliText(`cf piece view ${EX_ID} ${EX_COMP_PIECE}`),
    `Display the view for piece "${EX_PIECE}".`,
  )
  .example(
    cliText(`cf piece view ${EX_ID} ${EX_URL}`),
    `Display the view for piece "${EX_PIECE}".`,
  )
  .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
  .option("--json", "Output raw JSON data")
  .action(viewPieceFromCommand)
  /* piece render */
  .command("render", "Render a piece's UI to HTML")
  .usage(pieceUsage)
  .example(
    cliText(`cf piece render ${EX_ID} ${EX_COMP_PIECE}`),
    `Render the UI for piece "${EX_PIECE}" to HTML.`,
  )
  .example(
    cliText(`cf piece render ${EX_ID} ${EX_URL}`),
    `Render the UI for piece "${EX_PIECE}" to HTML.`,
  )
  .example(
    cliText(`cf piece render ${EX_ID} ${EX_COMP_PIECE} --watch`),
    `Watch and re-render piece "${EX_PIECE}" when UI changes.`,
  )
  .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
  .option("--json", "Output HTML as JSON")
  .option("-w,--watch", "Watch for changes and re-render")
  .option(
    "--no-start",
    "Render without starting the piece (useful when another instance is running it)",
  )
  .action(renderPieceFromCommand)
  /* piece link */
  .command(
    "link",
    `Link a field from one piece to another for reactive data flow.

WELL-KNOWN IDS: System-level data (like pieceRegistry) can be linked using
well-known IDs. See docs/common/concepts/well-known-ids.md for IDs and usage.`,
  )
  .usage(`${spaceUsage} <source> <target>`)
  .example(
    cliText(
      `cf piece link ${EX_ID} ${EX_COMP} fid1:piece1/outputEmails fid1:piece2/emails`,
    ),
    `Link outputEmails field from piece "fid1:piece1" to emails field in piece "fid1:piece2".`,
  )
  .example(
    cliText(
      `cf piece link ${EX_ID} ${EX_COMP} fid1:piece1/data/users/0/email fid1:piece2/config/primaryEmail`,
    ),
    `Link deep nested field including array access.`,
  )
  .example(
    cliText(
      `cf piece link ${EX_ID} ${EX_COMP} fid1:piece1@user/profile fid1:piece2@session/currentProfile`,
    ),
    `Link scoped cell instances using @user or @session on the piece ID.`,
  )
  .example(...PIECE_REGISTRY_LINK_EXAMPLE)
  .example(
    cliText(
      `cf piece link ${EX_ID} ${EX_COMP} sqlite:/data/reference.db fid1:piece1/refDb`,
    ),
    `Inject a read-only on-disk SQLite file as a piece's SqliteDb input (Phase 7).`,
  )
  .arguments("<source:string> <target:string>")
  .option("--no-start", "Only link without starting the pieces")
  .option(
    "--allow-non-existing",
    "Allow missing pieces or endpoint values, without overriding target input schemas",
  )
  .action(linkPiecesFromCommand)
  /* piece map */
  .command("map", "Show registered pieces and the connections between them")
  .usage(spaceUsage)
  .example(
    cliText(`cf piece map ${EX_ID} ${EX_COMP}`),
    `Display registered pieces and connections in "${EX_SPACE}".`,
  )
  .example(
    cliText(`cf piece map ${EX_ID} ${EX_COMP} --format dot`),
    `Output Graphviz DOT format for the space.`,
  )
  .option(
    "-f,--format <format:string>",
    "Output format: ascii (default) or dot (Graphviz)",
    { default: "ascii" },
  )
  .action(mapSpaceFromCommand)
  /* piece verbs */
  .command(
    "verbs",
    "List a piece's callable verbs (handlers and tools) with their schemas.",
  )
  .usage(pieceUsage)
  .example(
    cliText(`cf piece verbs ${EX_ID} ${EX_COMP_PIECE}`),
    `List every verb piece "${EX_PIECE}" exposes.`,
  )
  .example(
    cliText(`cf piece verbs ${EX_ID} ${EX_URL} --json`),
    "Machine-readable listing: name, kind, and input schema per verb.",
  )
  .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
  .option("--json", "Output machine-readable JSON.")
  .option(
    "--all",
    "Include wrapper-tier and deprecated verbs the default listing hides. " +
      "Hidden verbs stay callable either way.",
  )
  .action(listPieceVerbsFromCommand)
  /* piece describe */
  .command(
    "describe",
    "Show a piece's documentation: name, purpose, state, inputs, and verbs.",
  )
  .usage(pieceUsage)
  .example(
    cliText(`cf piece describe ${EX_ID} ${EX_COMP_PIECE}`),
    `Document piece "${EX_PIECE}" from its own pattern.`,
  )
  .example(
    cliText(`cf piece describe ${EX_ID} ${EX_URL} --json`),
    "Machine-readable description: purpose, fields, and verb rows.",
  )
  .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
  .option("--json", "Output machine-readable JSON.")
  .option(
    "--all",
    "Include wrapper-tier and deprecated verbs the default view hides. " +
      "Hidden verbs stay callable either way.",
  )
  .action(describePieceFromCommand)
  /* piece rm */
  .command("rm", "Remove a piece")
  .alias("remove")
  .usage(pieceUsage)
  .example(
    cliText(`cf piece rm ${EX_ID} ${EX_COMP_PIECE}`),
    `Remove piece "${EX_PIECE}".`,
  )
  .example(
    cliText(`cf piece rm ${EX_ID} ${EX_URL}`),
    `Remove piece "${EX_PIECE}".`,
  )
  .option("-c,--cell, --piece <cell:string>", PIECE_OPTION_HELP)
  .action(removePieceFromCommand);

/**
 * The collaborators the `piece` actions below connect, read, and report
 * through. Each defaults to what the command line uses: a connection opened
 * from the parsed options, standard input, stdout for the value, stderr for
 * hints and data errors, and `Deno.exit` for a data error's exit.
 */
export interface PieceCommandDependencies extends PieceResolutionDeps {
  /** Where `piece apply` reads its input from, standard input by default. */
  drainStdin?: typeof drainStdin;

  /** Where the value goes, stdout unless the caller says otherwise. */
  render?: typeof render;

  /** Where the next steps go, stderr unless the caller says otherwise. */
  hint?: (message: string) => void;

  /** Where a data error's message goes, stderr unless the caller says so. */
  printError?: (message: string) => void;

  /** How a data error ends the caller, `Deno.exit` by default. */
  exit?: (code: number) => never;

  /**
   * Resolves when `piece render --watch` is asked to stop, which is at
   * `SIGINT` by default.
   */
  interrupted?: () => Promise<void>;
}

/** The flags `cf piece set-slug` takes beyond the shared piece flags. */
export interface SetSlugCLIOptions extends PieceCLIOptions {
  quiet?: boolean;
  resolveBeforeLinking?: boolean;
  force?: boolean;
}

/** The `cf piece set-slug <slug> <source>` action. */
export async function setPieceSlugFromCommand(
  options: SetSlugCLIOptions,
  slug: string,
  sourceRef: string,
  deps: PieceCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const spaceConfig = parseSpaceOptions(options);
  const source = parseLink(sourceRef, { space: spaceConfig.space });
  collectEmbeddedSpace(spaceConfig, source);
  await setPieceSlug(
    spaceConfig,
    slug,
    source.pieceId,
    source.path || [],
    {
      sourceScope: source.scope,
      resolveBeforeLinking: !!options.resolveBeforeLinking,
      force: !!options.force,
    },
    deps,
  );
  (deps.render ?? render)(`Set slug ${slug} to ${sourceRef}`);
  (deps.hint ?? hint)(cliText(`NEXT STEPS:
  → Open in browser: ${spaceConfig.apiUrl}/${spaceConfig.space}/${slug}`));
}

/** The `cf piece step` action. */
export async function stepPieceFromCommand(
  options: PieceCLIOptions,
  deps: PieceCommandDependencies = {},
): Promise<void> {
  const pieceConfig = parsePieceOptions(options);
  await stepPiece(pieceConfig, deps);
  (deps.render ?? render)(`Stepped piece ${pieceConfig.piece}`);
}

/** The `cf piece apply` action, which reads the new input from stdin. */
export async function applyPieceInputFromCommand(
  options: PieceCLIOptions,
  deps: PieceCommandDependencies = {},
): Promise<void> {
  await applyPieceInput(
    parsePieceOptions(options),
    await (deps.drainStdin ?? drainStdin)(),
    deps,
  );
}

/**
 * The `cf piece getsrc <outpath>` action. Under `--json` it prints the source
 * state the files were read at, which `setsrc --expect` takes as its pin.
 */
export async function savePiecePatternFromCommand(
  options: PieceCLIOptions,
  outPath: string,
  deps: PieceCommandDependencies = {},
): Promise<void> {
  const saved = await savePiecePattern(
    parsePieceOptions(options),
    absPath(outPath),
    deps,
  );
  if (options.json) (deps.render ?? render)(saved, { json: true });
}

/** The flags `cf piece setsrc` takes beyond the shared piece flags. */
export interface SetsrcCLIOptions extends PieceCLIOptions {
  quiet?: boolean;
  check?: boolean;
}

/** The two halves of `cf piece setsrc`, and where `--check` reports. */
export interface SetsrcCommandDependencies {
  checkPieceSourceFromCommand?: typeof checkPieceSourceFromCommand;
  applyPieceSourceCommandAction?: typeof applyPieceSourceCommandAction;
  render?: typeof render;
  hint?: (message: string) => void;
}

/**
 * The `cf piece setsrc <main>` action. With `--check` it reports whether the
 * source could replace the piece's, and a refusal exits 1 from inside the
 * check, so `--check` gates a deploy script as well as informing a person.
 */
export async function setsrcFromCommand(
  options: SetsrcCLIOptions,
  mainPath: string,
  deps: SetsrcCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  if (options.check) {
    // What applying the same command line would refuse is refused here too,
    // so a check never passes an invocation the apply rejects.
    versionEntryOf(options, mainPath);
    versionFactsOf(options);
    const { config, summary } = await (
      deps.checkPieceSourceFromCommand ?? checkPieceSourceFromCommand
    )(options, mainPath);
    (deps.render ?? render)(summary);
    (deps.hint ?? hint)(cliText(`NEXT STEPS:
  → Apply it: cf piece setsrc --cell ${config.piece} ${mainPath} ...`));
    return;
  }
  await (deps.applyPieceSourceCommandAction ?? applyPieceSourceCommandAction)(
    options,
    mainPath,
  );
}

/** The `cf piece view` action. */
export async function viewPieceFromCommand(
  options: PieceSummaryCLIOptions,
  deps: PieceCommandDependencies = {},
): Promise<void> {
  const print = deps.render ?? render;
  const view = await getPieceView(parsePieceOptions(options), deps);
  if (options.json) {
    print(view ?? null, { json: true });
  } else {
    print(view ? formatViewTree(view) : "<no view data>");
  }
}

/** The flags `cf piece render` takes beyond the shared piece flags. */
export interface PieceRenderCLIOptions extends PieceSummaryCLIOptions {
  watch?: boolean;
  start?: boolean;
}

/** The part of the `Deno` namespace {@link untilInterrupted} listens through. */
export type SignalListeners = Pick<
  typeof Deno,
  "addSignalListener" | "removeSignalListener"
>;

/** Resolves at the next `SIGINT` `signals` delivers, the process's own by
 * default, and stops listening then. */
export function untilInterrupted(
  signals: SignalListeners = Deno,
): Promise<void> {
  return new Promise((resolve) => {
    const listener = () => {
      signals.removeSignalListener("SIGINT", listener);
      resolve();
    };
    signals.addSignalListener("SIGINT", listener);
  });
}

/**
 * The `cf piece render` action. With `--watch` the render stays mounted and
 * prints each settled tree until {@link PieceCommandDependencies.interrupted}
 * resolves.
 */
export async function renderPieceFromCommand(
  options: PieceRenderCLIOptions,
  deps: PieceCommandDependencies = {},
): Promise<void> {
  const pieceConfig = parsePieceOptions(options);
  const print = deps.render ?? render;
  const json = !!options.json;
  try {
    // Rendering is the one thing here that needs the HTML renderer and its
    // worker protocol, and every other `piece` command should not pay for them.
    // deno-lint-ignore cf-imports/no-inline-module-import
    const { renderPiece } = await import("../lib/piece-render.ts");
    if (!options.watch) {
      const html = await renderPiece(pieceConfig, {
        start: options.start,
      }, deps) as string;
      if (json) print({ html }, { json: true });
      else print(html);
      return;
    }
    writePieceRenderStatus(
      "Watching for changes... Press Ctrl+C to exit.\n",
      json,
    );
    const pieceData = await inspectPiece(pieceConfig, deps);
    writePieceRenderStatus(
      `Rendering piece: ${pieceData.name || pieceConfig.piece}`,
      json,
    );
    let renderCount = 0;
    const cleanup = await renderPiece(pieceConfig, {
      watch: true,
      start: options.start,
      onUpdate: (html) => {
        renderCount++;
        writePieceRenderStatus(`\n--- Render #${renderCount} ---`, json);
        if (json) print({ html, renderCount }, { json: true });
        else print(html);
      },
    }, deps) as () => void;
    await (deps.interrupted ?? untilInterrupted)();
    writePieceRenderStatus("\nStopping watch mode...", json);
    cleanup();
  } catch (error) {
    if (error instanceof Error && error.message.includes("has no UI")) {
      handlePieceRenderNoUi(error, json, print);
    } else {
      throw error;
    }
  }
}

/** The flags `cf piece link` takes beyond the shared piece flags. */
export interface PieceLinkCLIOptions extends PieceCLIOptions {
  quiet?: boolean;
  start?: boolean;
  allowNonExisting?: boolean;
}

/**
 * The `cf piece link <source> <target>` action. A source spelled
 * `sqlite:<absPath>` injects a read-only on-disk SQLite source into the
 * target field rather than linking a piece.
 */
export async function linkPiecesFromCommand(
  options: PieceLinkCLIOptions,
  sourceRef: string,
  targetRef: string,
  deps: PieceCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const spaceConfig = parseSpaceOptions(options);
  const print = deps.render ?? render;
  const printHint = deps.hint ?? hint;
  const targetPath = (
    target: { path?: (string | number)[] },
  ): (string | number)[] => {
    if (!target.path) {
      throw new ValidationError(
        `Target reference must include a path. Expected: pieceId/path/to/field`,
        { exitCode: 1 },
      );
    }
    return target.path;
  };

  // The sqlite: scheme is not a piece reference, so it is detected before
  // the source is parsed as one.
  const sqliteSource = parseSqliteSource(sourceRef);
  if (sqliteSource) {
    const target = parseLink(targetRef, { space: spaceConfig.space });
    collectEmbeddedSpace(spaceConfig, target);
    await linkSqliteDiskSource(
      spaceConfig,
      sqliteSource.path,
      target.pieceId,
      targetPath(target),
      { start: options.start, targetScope: target.scope },
      deps,
    );
    print(`Linked ${sourceRef} to ${targetRef} (read-only on-disk source)`);
    printHint(cliText(`NEXT STEPS:
  → Inspect target piece:  cf piece inspect --cell ${target.pieceId} ...`));
    return;
  }

  // A source may be a well-known ID or a piece, with or without a path; a
  // source without one links the whole result cell.
  const source = parseLink(sourceRef, {
    allowWellKnown: true,
    space: spaceConfig.space,
  });
  const target = parseLink(targetRef, { space: spaceConfig.space });
  collectEmbeddedSpace(spaceConfig, source);
  collectEmbeddedSpace(spaceConfig, target);
  const path = targetPath(target);

  try {
    await linkPieces(
      spaceConfig,
      source.pieceId,
      source.path || [],
      target.pieceId,
      path,
      {
        start: options.start,
        allowNonExisting: !!options.allowNonExisting,
        sourceScope: source.scope,
        targetScope: target.scope,
      },
      deps,
    );
  } catch (error) {
    // A link that fails validation is a data error (the pieces/paths read
    // over the network don't support the link), not a usage error — report
    // it like `cf cell get` does instead of letting Cliffy dump the help
    // screen over it.
    const report = pieceLinkDataErrorReport(error, {
      sourcePieceId: source.pieceId,
      targetPieceId: target.pieceId,
    });
    if (report) {
      exitWithDataError(report, {
        printError: deps.printError,
        printHint: deps.hint,
        exit: deps.exit,
      });
    }
    throw error;
  }

  print(`Linked ${sourceRef} to ${targetRef}`);
  printHint(cliText(`NEXT STEPS:
  → Visualize connections: cf piece map -i ... -a ... -s ...
  → Inspect target piece:  cf piece inspect --cell ${target.pieceId} ...`));
}

/** The `cf piece map` action. */
export async function mapSpaceFromCommand(
  options: PieceCLIOptions & { format?: string },
  deps: PieceCommandDependencies = {},
): Promise<void> {
  const format = options.format === "dot" ? MapFormat.DOT : MapFormat.ASCII;
  (deps.render ?? render)(
    await generateSpaceMap(parseSpaceOptions(options), format, deps),
  );
}

/** The flags `cf piece verbs` takes beyond the shared piece flags. */
export interface PieceVerbsCLIOptions extends PieceSummaryCLIOptions {
  quiet?: boolean;
  all?: boolean;
}

/**
 * The `cf piece verbs` action. The default view omits wrapper-tier
 * (session-UI affordances) and deprecated verbs, and always prints the hidden
 * counts, so nothing is silently invisible. Rows carry their marks in both
 * views, and `cf piece call` never consults them. The same rule covers the
 * other way this listing can be short, which `verbListingNotes` prints beside
 * them.
 */
export async function listPieceVerbsFromCommand(
  options: PieceVerbsCLIOptions,
  deps: PieceCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const print = deps.render ?? render;
  const pieceConfig = parsePieceOptions(options);
  const listing = await listPieceCallables(pieceConfig, deps);
  if (options.json) {
    print(verbListingJson(listing, !!options.all), { json: true });
    return;
  }
  for (const line of verbListingLines(listing, !!options.all)) print(line);
  const shown = options.all
    ? listing.verbs
    : partitionVerbListing(listing.verbs).shown;
  // No rows means no per-verb help to point at.
  if (shown.length === 0) return;
  (deps.hint ?? hint)(
    cliText(
      `TIP: --json includes each verb's input schema; 'cf piece call --cell ${pieceConfig.piece} <verb> --help --json' has the full command spec.`,
    ),
  );
}

/** The `cf piece rm` action. */
export async function removePieceFromCommand(
  options: PieceCLIOptions,
  deps: PieceCommandDependencies = {},
): Promise<void> {
  const pieceConfig = parsePieceOptions(options);
  await removePiece(pieceConfig, deps);
  (deps.render ?? render)(`Removed piece ${pieceConfig.piece}`);
}

/** Shared flags accepted by piece commands that resolve a target or source. */
export interface PieceCLIOptions {
  /**
   * The target cell, as `--cell` or its deprecated name `--piece` — one
   * option under two names, so the two can never disagree. Cliffy keys it by
   * the leading name.
   */
  cell?: string;

  apiUrl?: string;
  identity?: string;

  /**
   * Delegation chain files the identity holds: one path from
   * `CF_DELEGATIONS`, or each `--delegations` written.
   */
  delegations?: string | string[];

  space?: string;

  /**
   * Whether `space` was written on the command line rather than supplied by
   * `CF_SPACE`. Cliffy merges an environment value into the option and keeps
   * no record of which it was, and only an explicit one refuses `--url`.
   * Defaults to reading the process arguments; a caller driving this function
   * directly states it.
   */
  explicitSpace?: boolean;

  url?: string;
  mainExport?: string;
  repository?: string;
  root?: string;
  test?: string[];
  datafile?: string[];
  dangerouslyAllowIncompatibleSchema?: boolean;

  /** `setsrc`: the origin the piece follows from then on. */
  origin?: string;

  /**
   * `setsrc` and `follow`: the pattern the piece must still run, as
   * `<identity>#<symbol>`.
   */
  expect?: string;

  /**
   * `setsrc` and `follow`: the revision the piece's source log must still
   * end at, or `none`.
   */
  expectRevision?: string;

  /** `setsrc`: the id the revision the update appends gets. */
  revisionId?: string;

  /** `setsrc` and `new`: `false` under `--no-index-version`. */
  indexVersion?: boolean;

  /** `setsrc` and `new`: the kept version is never shared automatically. */
  keepPrivate?: boolean;

  /**
   * `setsrc` and `new`: the entry whose version history the deploy
   * continues, in place of the file deployed.
   */
  versionEntry?: string;

  /** `setsrc` and `new`: who wrote the source (`agent`), for its version. */
  versionOrigin?: string;

  /** `setsrc` and `new`: what the kept version says the pattern does. */
  versionDescription?: string;

  /** `setsrc` and `new`: the index pattern the source was built from. */
  builtFrom?: string;
  json?: boolean;
}

export interface PieceSummaryCLIOptions extends PieceCLIOptions {
  json?: boolean;
}

export interface PieceLabelCLIOptions extends PieceCLIOptions {
  input?: boolean;
  quiet?: boolean;
}

/** The options `set-label` takes beyond those `get-label` takes. */
export interface PieceSetLabelCLIOptions extends PieceLabelCLIOptions {
  /** Lower confidentiality at the path rather than adding to it. */
  dangerouslyAllowLoweringConfidentiality?: boolean;

  /**
   * In a lowering, lower the labels of a link stored at the path itself
   * rather than following a write redirect there.
   */
  linkSlot?: boolean;
}

export interface PieceLabelCommandDependencies {
  getCellCfcLabel?: typeof getCellCfcLabel;
  setCellCfcLabel?: typeof setCellCfcLabel;
  drainStdin?: typeof drainStdin;
  render?: typeof render;
}

export interface PieceGetCLIOptions extends PieceLabelCLIOptions {
  step?: boolean;
  run?: boolean;
  filter?: string;
  select?: string;
  schema?: string;
}

/**
 * The collaborators {@link getCellValueFromCommand} and
 * {@link setCellValueFromCommand} read, write, and report through.
 */
export interface PieceCellCommandDependencies {
  /** The read, which a caller holding its own connection supplies. */
  getCellValue?: typeof getCellValue;

  /** The write, which a caller holding its own connection supplies. */
  setCellValue?: typeof setCellValue;

  /** Where the written value comes from, standard input by default. */
  drainStdin?: typeof drainStdin;

  /** Where the value goes, stdout unless the caller says otherwise. */
  render?: typeof render;

  /** Where the next steps go, stderr unless the caller says otherwise. */
  hint?: typeof hint;

  /** The data-error report itself, for a caller replacing the whole exit. */
  exitWithDataError?: typeof exitWithDataError;

  /** Where a data error's message goes, stderr unless the caller says so. */
  printError?: (message: string) => void;

  /**
   * How a data error ends the caller. `Deno.exit` by default, which a shell
   * replaces with a shim that throws, so the error arrives as a value.
   */
  exit?: (code: number) => never;
}

/**
 * The `cf cell get` action: the target may ride `--cell` or sit in the
 * first positional as a canonical address ({@link readTargetPositionals}
 * decides which the positionals name). `#argument` on the piece segment,
 * before qualifiers or path, reads the arguments cell the way `--input` does.
 *
 * A named export with seams rather than an arrow function at the `.action()`
 * call: what the intake decided is the thing under test — which spelling
 * named the target, the path segments it merged, the read options it
 * settled — and a caller supplying its own `getCellValue` reads all three
 * off the call it receives, with no runtime, socket, or server behind it.
 */
export async function getCellValueFromCommand(
  options: PieceGetCLIOptions,
  first?: string,
  second?: string,
  deps: PieceCellCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const target = readTargetPositionals(options, first, second);
  const initialConfig = {
    ...parsePieceOptions(
      target.address ? { ...options, cell: target.address } : options,
      { acceptsPath: true, acceptsArgument: true },
    ),
    jsonOutput: true,
  };
  const { pieceConfig, pathSegments } = resolvePiecePath(
    options.input ? { ...initialConfig, pieceInput: true } : initialConfig,
    target.pathString,
  );
  const input = pieceConfig.pieceInput;
  try {
    const selection = await parseCellSelectionOptions(options);
    const value = await (deps.getCellValue ?? getCellValue)(
      pieceConfig,
      pathSegments,
      {
        input,
        step: options.step,
        ...(options.run === false ? { run: false } : {}),
        ...(selection === undefined ? {} : { selection }),
      },
    );
    (deps.render ?? render)(value, { json: true });
  } catch (error) {
    // A read that fails on a data condition — the path doesn't resolve, or
    // the result schema can't project the stored data (PieceResultProjection
    // Error) — is a data error, not a usage error. Report it on stderr
    // instead of letting Cliffy dump the help screen over it.
    const report = pieceGetDataErrorReport(error, {
      input,
      piece: pieceConfig.piece,
    });
    if (report) {
      (deps.exitWithDataError ?? exitWithDataError)(report, {
        printError: deps.printError,
        printHint: deps.hint,
        exit: deps.exit,
      });
    }
    throw error;
  }
}

/**
 * The `cf cell set` action, with the same positional-address intake as
 * {@link getCellValueFromCommand}. The write needs a path inside the piece it
 * reaches, spelled in the address, positionally, or both. An explicit empty
 * positional (`""`) is the exception, and the only spelling under which a
 * write lands on a whole cell: it has always named the root, and the fuse
 * integration writes a whole input cell with it. Everything else that reaches
 * a root is refused, so no address silently overwrites a cell.
 *
 * Refused at two points, because the two halves are known at different
 * moments. A line carrying no path at all is refused here, before stdin is
 * drained; a line whose path a collection spends reaching a member is refused
 * by the write, which is where what the address resolves to is known.
 */
export async function setCellValueFromCommand(
  options: PieceLabelCLIOptions,
  first?: string,
  second?: string,
  deps: PieceCellCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const target = readTargetPositionals(options, first, second);
  const initialConfig = parsePieceOptions(
    target.address ? { ...options, cell: target.address } : options,
    { acceptsPath: true, acceptsArgument: true },
  );
  const { pieceConfig, pathSegments } = resolvePiecePath(
    options.input ? { ...initialConfig, pieceInput: true } : initialConfig,
    target.pathString,
  );
  // An empty positional is the one spelling that names the root, so it is
  // the one spelling under which a write may land on a whole cell.
  const rootSpelled = target.pathString === "";
  if (pathSegments.length === 0 && target.pathString === undefined) {
    throw new ValidationError(pathRequiredRefusal(), { exitCode: 1 });
  }
  const value = await (deps.drainStdin ?? drainStdin)();
  const written = await (deps.setCellValue ?? setCellValue)(
    pieceConfig,
    pathSegments,
    value,
    {
      input: pieceConfig.pieceInput,
      refuseRootWrite: !rootSpelled,
    },
  );
  (deps.render ?? render)(`Set value at path: ${written.path.join("/")}`);
  // The address as written is what a reader pastes into the next command, and
  // it still names the piece written to whenever the walk spent none of the
  // path. Where the walk spent some, the address names a collection and only
  // the piece it reached says what was written.
  const wroteTo = written.path.length === pathSegments.length
    ? pieceConfig.piece
    : written.piece;
  // Under server execution a later read pulls the recomputed value.
  if (written.served === true) return;
  (deps.hint ?? hint)(
    cliText(
      `TIP: Computed values may be stale. Run 'cf piece step --cell ${wroteTo} ...' to trigger recomputation.`,
    ),
  );
}

/**
 * The flags `cf piece call` reads. Spelled out rather than read off the command
 * chain because `targetOptions` attaches the target options after the builder
 * returns, so what the builder declares on its own is not the whole surface
 * the action receives.
 */
export interface PieceCallCLIOptions
  extends PieceCLIOptions, PieceCallReadbackFlags {
  /** Suppress hints and next-step suggestions. */
  quiet?: boolean;

  /** Stream one wall-clock span per observed phase transition to stderr. */
  verbose?: boolean;

  /**
   * The explicit spelling of the default wait, which `wait: false`
   * contradicts.
   */
  await?: boolean;

  /**
   * Patience bound in seconds, or `false` for `--no-wait`, which exits once
   * this handling's commit is acknowledged and skips the receipt readback.
   */
  wait?: number | boolean;

  /** Idempotency key for this dispatch, which needs a session beside it. */
  invocation?: string;

  /**
   * Session the invocation id was chosen within, over
   * `CF_INVOCATION_SESSION`.
   */
  invocationSession?: string;
}

/** The collaborators {@link callFromCommand} dispatches and reports through. */
export interface PieceCallCommandDependencies {
  /** The dispatch, which a caller holding its own connection supplies. */
  executePieceCallable?: typeof executePieceCallable;

  /** Where the outcome goes, stdout unless the caller says otherwise. */
  render?: typeof render;

  /** Where the next steps go, stderr unless the caller says otherwise. */
  hint?: typeof hint;

  /** Where a failure's report goes, stderr unless the caller says so. */
  printError?: (message: string) => void;

  /**
   * Where the call's in-flight lines go, stderr unless the caller says
   * otherwise: the invocation pair as the dispatch happens, the spans under
   * `--verbose`, and the per-phase lines `CF_TEST_ANNOUNCE_INVOCATION_PHASES`
   * adds. One sink rather than several because the three interleave in one
   * temporal stream, and splitting them would leave a caller rendering them
   * as ordered events to reassemble an order it was handed already sorted.
   *
   * Distinct from `printError` because these are published while the call
   * is in flight and whether or not it goes on to fail.
   */
  announce?: (message: string) => void;

  /**
   * How a failed call ends the caller. `Deno.exit` by default, which a shell
   * replaces with a shim that throws, so the failure arrives as a value.
   */
  exit?: (code: number) => never;
}

/**
 * The `cf piece call` action: settle the grammar against the argv, resolve the
 * target, dispatch the named callable, and report what came back.
 *
 * `spelling` is how the mount names itself, the word a caller writes after
 * `cf`. Both the corrected line a grammar refusal prints and the callable's
 * own help page are written in terms of it.
 *
 * `rawArgs` is this command's own arguments — the line past `cf <spelling>`,
 * as they were typed — and `literalArgs` the words past `--`, as Cliffy split
 * them. A refusal prepends `cf <spelling>` itself, so a caller handing in the
 * whole line gets it printed twice; nothing checks the two arrays against
 * each other either, so they come from one split or the corrected line names
 * words the caller never wrote. Taking both as parameters leaves every input
 * an ordinary argument, so a caller with no command to bind drives the whole
 * action: a test over a stubbed dispatch, or a sibling holding a connection
 * of its own.
 */
export async function callFromCommand(
  options: PieceCallCLIOptions,
  spelling: string,
  callableArg: string,
  tailArgs: string[],
  rawArgs: readonly string[],
  literalArgs: readonly string[],
  deps: PieceCallCommandDependencies = {},
): Promise<void> {
  // The grammar and the positional-address intake come first, and both are
  // facts about the argv alone: a projection written before the verb, the
  // words past the marker, and an address standing where `--cell` would, are
  // all settled before an invocation exists for a refusal to name a phase to
  // retry from.
  refuseProjectionBeforeSection(spelling, "the verb", rawArgs, options);
  // `-- --help` reaches the verb's own page rather than this command's, so
  // those words rejoin the section rather than being read here.
  const asksVerbHelp = readSectionAsksVerbHelp(literalArgs);
  const readSection = asksVerbHelp
    ? {}
    : await parseReadSection(spelling, rawArgs, literalArgs);
  const { cell, callableName, tail: sectionTail } = readCallTarget(
    options,
    callableArg,
    tailArgs,
  );
  // Into the section, at the position the verb's parser reads `--help`. The
  // address intake runs first, since it may take the section's own first word
  // as the callable name.
  const tail = asksVerbHelp
    ? sectionWithVerbHelp(sectionTail, literalArgs)
    : sectionTail;
  const readback = { ...readSection, showLinks: options.showLinks };
  const identity = resolveInvocationIdentity(
    options.invocation,
    options.invocationSession,
  );
  const invocationId = identity.id;
  const waitControl = resolveWaitControl({ ...options, ...readback });
  let phase: InvocationPhase = "initial_sync";
  // The in-flight lines — the invocation pair as the dispatch happens, and
  // the spans under --verbose — go where `announce` puts them. Raw stderr
  // suits a command that owns the terminal for the length of one
  // invocation; a caller drawing its own screen is corrupted by a line
  // written behind the frame, and it needs these as events it can place.
  //
  // They stay apart from `printError` for all that: both are published
  // while the call is in flight and whether or not it goes on to fail, so a
  // failure sink would be naming a failure that has not happened.
  const observer = pieceCallPhaseObserver(
    !!options.verbose,
    (next) => phase = next,
    deps.announce,
  );
  setQuietMode(!!options.quiet);
  // Both data-error reports below end the caller, so each goes to the
  // caller's own sinks rather than to the process's: a shell supplies an
  // `exit` that throws, and reads the report as the value it acts on.
  //
  // A supplied `exit` throws, where `Deno.exit` does not come back at all,
  // and that difference is what `exitTaken` is for: the payload rejection is
  // reported from inside the dispatch's promise chain, so its throw lands in
  // the catch at the bottom of this function, which would otherwise describe
  // the caller's own exit as a second, invented failure of the call.
  let exitTaken = false;
  const dataErrorSinks = {
    printError: deps.printError,
    printHint: deps.hint,
    exit: (code: number): never => {
      exitTaken = true;
      return (deps.exit ?? Deno.exit)(code);
    },
  };
  // Read outside the invocation's failure wrapper below. Nothing is
  // dispatched here — no callable resolved, no id spent — so a malformed
  // selection is a data error about the flags, the same one `cf cell get` reports.
  // Inside the wrapper it would name an id and a phase to retry from for a
  // call that was never made; a selection that fails against a RESULT does sit
  // inside it, and does name one.
  let selection: CellSelection | undefined;
  try {
    selection = await parsePieceCallSelection(readback);
  } catch (error) {
    // Both exits below leave without reaching the catch clause underneath, so
    // the verbose in-flight span is closed here.
    observer.finish("failed");
    if (error instanceof CellSelectionError) {
      exitWithDataError({ message: error.message }, dataErrorSinks);
    }
    throw error;
  }
  try {
    const invocation = pieceCallInvocation(tail);
    // A path on the target is kept rather than refused: the dispatch follows
    // the link stored there to the piece it names, and refuses a path that
    // leads to none.
    const pieceConfig = parsePieceOptions({
      ...options,
      ...(cell !== undefined && { cell }),
      json: invocation.jsonOutput,
    }, { acceptsPath: true });
    const result = await boundedSettlement(
      (deps.executePieceCallable ?? executePieceCallable)(
        pieceConfig,
        callableName,
        invocation.rawArgs,
        {
          invocation: identity,
          // The verb help page names the command as it was invoked.
          helpCommandPrefix: cliCommand(
            [...spelling.split(" "), "...", callableName],
          ),
          skipReadback: waitControl.mode === "commit",
          showLinks: !!options.showLinks,
          ...(selection === undefined ? {} : { selection }),
          onPhase: invocationPhaseReporter(
            identity,
            observer.onPhase,
            deps.announce,
            Boolean(Deno.env.get("CF_TEST_ANNOUNCE_INVOCATION_PHASES")),
          ),
        },
      ).catch((error) => {
        if (error instanceof LinkedPieceRefusal) {
          observer.finish("failed");
          suppressDeferredSkewNote();
          exitWithDataError({ message: error.message }, dataErrorSinks);
        }
        if (error instanceof UnknownPieceVerbError) {
          observer.finish("failed");
          suppressDeferredSkewNote();
          exitWithDataError({ message: error.message }, dataErrorSinks);
        }
        return reportVerbInputErrorOrRethrow(
          error,
          pieceConfig.piece,
          dataErrorSinks,
          observer,
        );
      }),
      waitControl.boundSeconds,
    );
    // The bag goes whole, here and at the failure exit below. Re-listing the
    // fields a callee accepts is a claim about that callee's type which
    // nothing rechecks when it grows a sink, and a dropped one is invisible:
    // the default writes to the process and the caller sees no gap.
    renderPieceCallOutcome(
      observer,
      result,
      callableName,
      result.resolved?.linkedPiece ?? pieceConfig.piece,
      deps,
      { detached: waitControl.mode === "commit", invocation: identity },
    );
  } catch (error) {
    if (exitTaken) throw error;
    exitPieceCallFailure(observer, error, invocationId, phase, deps);
  }
}

export async function getCellCfcLabelFromCommand(
  options: PieceLabelCLIOptions,
  pathString?: string,
  deps: PieceLabelCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const initialConfig = {
    ...parsePieceOptions(options, { acceptsPath: true, acceptsArgument: true }),
    jsonOutput: true,
  };
  const { pieceConfig, pathSegments } = resolvePiecePath(
    options.input ? { ...initialConfig, pieceInput: true } : initialConfig,
    pathString,
  );
  const label = await (deps.getCellCfcLabel ?? getCellCfcLabel)(
    pieceConfig,
    pathSegments,
    { input: pieceConfig.pieceInput },
  );
  (deps.render ?? render)(label, { json: true });
}

export async function setCellCfcLabelFromCommand(
  options: PieceSetLabelCLIOptions,
  pathString?: string,
  deps: PieceLabelCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const initialConfig = {
    ...parsePieceOptions(options, { acceptsPath: true, acceptsArgument: true }),
    jsonOutput: true,
  };
  const { pieceConfig, pathSegments } = resolvePiecePath(
    options.input ? { ...initialConfig, pieceInput: true } : initialConfig,
    pathString,
  );
  const update = await (deps.drainStdin ?? drainStdin)();
  const label = await (deps.setCellCfcLabel ?? setCellCfcLabel)(
    pieceConfig,
    pathSegments,
    update,
    {
      input: pieceConfig.pieceInput,
      ...(options.dangerouslyAllowLoweringConfidentiality === true
        ? { lowerConfidentiality: true }
        : {}),
      ...(options.linkSlot === true ? { linkSlot: true } : {}),
    },
  );
  (deps.render ?? render)(label, { json: true });
}

/** The options `release-by-intent` takes beyond those `get-label` takes. */
export interface PieceReleaseByIntentCLIOptions extends PieceLabelCLIOptions {
  /** The digests, or digest prefixes, of the clauses to release. */
  clause?: string[];
}

/** The collaborators the `release-by-intent` action goes through. */
export interface PieceReleaseByIntentCommandDependencies {
  releaseCellConfidentialityByIntent?:
    typeof releaseCellConfidentialityByIntent;
  render?: typeof render;
}

export async function releaseCellConfidentialityByIntentFromCommand(
  options: PieceReleaseByIntentCLIOptions,
  pathString?: string,
  deps: PieceReleaseByIntentCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const initialConfig = {
    ...parsePieceOptions(options, { acceptsPath: true, acceptsArgument: true }),
    jsonOutput: true,
  };
  const { pieceConfig, pathSegments } = resolvePiecePath(
    options.input ? { ...initialConfig, pieceInput: true } : initialConfig,
    pathString,
  );
  const outcome = await (deps.releaseCellConfidentialityByIntent ??
    releaseCellConfidentialityByIntent)(
      pieceConfig,
      pathSegments,
      options.clause ?? [],
      { input: pieceConfig.pieceInput },
    );
  (deps.render ?? render)(outcome, { json: true });
}

export interface PieceListCommandDependencies {
  listPieces?: typeof listPieces;
  renderPieceSummaries?: typeof renderPieceSummaries;
}

export async function listPiecesFromCommand(
  options: PieceSummaryCLIOptions,
  deps: PieceListCommandDependencies = {},
): Promise<void> {
  const pieces = await (deps.listPieces ?? listPieces)(
    parseSpaceOptions(options),
  );
  (deps.renderPieceSummaries ?? renderPieceSummaries)(pieces, !!options.json);
}

export interface PieceInspectCommandDependencies {
  inspectPiece?: typeof inspectPiece;
  readSourcePin?: typeof readSourcePin;
  render?: typeof render;
  printError?: (message: string) => void;
  exit?: (code: number) => never;
}

export async function inspectPieceFromCommand(
  options: PieceCLIOptions & { summary?: boolean; patternIdentity?: boolean },
  deps: PieceInspectCommandDependencies = {},
): Promise<void> {
  const pieceConfig = parsePieceOptions(options);
  const print = deps.render ?? render;
  if (options.patternIdentity) {
    const pin = await (deps.readSourcePin ?? readSourcePin)(pieceConfig);
    if (pin === undefined) {
      exitWithDataError(
        { message: `Piece ${pieceConfig.piece} carries no pattern identity.` },
        deps,
      );
    }
    if (options.json) {
      print(pin, { json: true });
      return;
    }
    print(
      [
        `piece:    ${pin.piece}`,
        `identity: ${pin.patternIdentity}`,
        `symbol:   ${pin.symbol}`,
        ...(pin.revisionId === undefined
          ? []
          : [`revision: ${pin.revisionId}`]),
        // Absent for a detached piece, which is what a retarget leaves
        // behind: the pin reports the origin the piece follows now, not
        // one it once did.
        ...(pin.origin === undefined ? [] : [`origin:   ${pin.origin}`]),
        `retained: ${pin.retained}`,
      ].join("\n"),
    );
    return;
  }
  const pieceData = await (deps.inspectPiece ?? inspectPiece)(pieceConfig);
  const displayData = options.summary
    ? {
      ...pieceData,
      source: summarizeForDisplay(pieceData.source),
      result: summarizeForDisplay(pieceData.result),
    }
    : pieceData;
  if (options.json) {
    print(displayData, { json: true });
    return;
  }
  print(renderPieceInspection(pieceData, options.summary === true));
}

/**
 * Parse one `--retarget` flag: `<phase>=<main>[@rev]`. The `@rev` label is
 * recorded for readers and for diffing plans, never enforced — the identity
 * computed from the source is the pin.
 */
export function parseRetargetFlag(spec: string): PhaseRetarget {
  const eq = spec.indexOf("=");
  if (eq <= 0 || eq === spec.length - 1) {
    throw new ValidationError(
      `--retarget takes <phase>=<main>[@rev], got "${spec}".`,
      { exitCode: 1 },
    );
  }
  const phase = spec.slice(0, eq);
  const rest = spec.slice(eq + 1);
  // Only an `@` after the last path separator is a rev label — paths with
  // `@`-named directories (scoped packages, vendor trees) stay whole.
  const at = rest.lastIndexOf("@");
  const usable = at > 0 && at > rest.lastIndexOf("/");
  const main = usable ? rest.slice(0, at) : rest;
  const rev = usable ? rest.slice(at + 1) : undefined;
  return {
    phase,
    source: { main: absPath(main) },
    ...(rev === undefined || rev === "" ? {} : { rev }),
  };
}

export interface SurveyCLIOptions extends BulkSelectionOptions {
  retarget?: string[];
  validator?: string;

  /** A plan this survey is reported against rather than emitted beside. */
  diff?: string;

  out?: string;
}

export interface SurveyCommandDependencies {
  runSurvey?: typeof runSurvey;
  render?: typeof render;
  readTextFile?: (path: string) => Promise<string>;
  writeTextFile?: typeof Deno.writeTextFile;
  printError?: (message: string) => void;
  printHint?: (message: string) => void;
  exit?: (code: number) => never;
}

/**
 * Each diff verdict in the words the design names it in. The three a planned
 * row can carry lead; the rest belong to a row the plan recorded without an
 * operation, or to a piece the after-survey no longer holds.
 */
const PLAN_DIFF_LABELS: Readonly<Record<PieceDiffStatus, string>> = {
  landed: "moved as planned",
  outstanding: "still outstanding",
  "moved-elsewhere": "moved to something the plan did not ask for",
  unchanged: "unchanged, with no operation planned",
  changed: "changed, with no operation planned",
  missing: "gone from the selection",
};

/** The verdicts a converged after-survey holds, and only those. */
const CONVERGED_DIFF_STATUSES: readonly PieceDiffStatus[] = [
  "landed",
  "unchanged",
];

function formatDiffRef(ref: PatternRef | undefined): string {
  return ref === undefined ? "nothing" : `${ref.patternIdentity}#${ref.symbol}`;
}

/**
 * The diff as a person reads it. All three planned verdicts print, whatever
 * their counts: "still outstanding: 0" is a fact the reader is owed, and an
 * absent line is one they would have to infer. The remaining classes print
 * only when a run produced one.
 */
export function planDiffLines(diff: PlanDiff): string[] {
  const lines = (["landed", "outstanding", "moved-elsewhere"] as const).map(
    (status) => `${PLAN_DIFF_LABELS[status]}: ${diff.counts[status]}`,
  );
  for (const status of ["unchanged", "changed", "missing"] as const) {
    if (diff.counts[status] > 0) {
      lines.push(`${PLAN_DIFF_LABELS[status]}: ${diff.counts[status]}`);
    }
  }
  if (diff.unplanned.length > 0) {
    lines.push(
      `held by the space but not by the plan: ${diff.unplanned.length}`,
    );
  }
  return lines;
}

/**
 * Every piece whose verdict is not the converged one, named with the
 * references behind it — a count of them is not something an operator can
 * act on.
 */
export function planDiffFindings(diff: PlanDiff): string[] {
  return diff.rows.filter((row) =>
    !CONVERGED_DIFF_STATUSES.includes(row.status)
  ).map((row) =>
    `${PLAN_DIFF_LABELS[row.status]}: ${row.piece} ` +
    `${formatDiffRef(row.before)} -> ${formatDiffRef(row.after)}`
  );
}

/** Whether every planned row reached what its plan asked of it. */
export function planDiffConverged(diff: PlanDiff): boolean {
  return diff.rows.every((row) => CONVERGED_DIFF_STATUSES.includes(row.status));
}

/** The selection surface the bulk piece commands share. */
export interface BulkSelectionOptions extends PieceCLIOptions {
  /** Inherited from the `piece` mount's global target options. */
  quiet?: boolean;

  path?: string;
  side?: string;
  list?: string[];
}

/**
 * Read a bulk command's selection off its flags — one function for the
 * survey and the repair, so the two cannot drift in what an address means
 * or what they refuse. A `--list` entry is either the canonical reference
 * form or the bare id; a canonical entry may embed the target space, which
 * supplies the space when `--space` is absent and must otherwise agree —
 * at parse time against a DID, through validateEmbeddedSpaces against a
 * name still to be resolved. Bulk operations read whole pieces, so a
 * scope, a path, or the #argument suffix on an entry is refused rather
 * than dropped.
 */
export function readBulkSelection(
  options: BulkSelectionOptions,
): { selector: PieceSelector; spaceConfig: SpaceConfig } {
  if (options.list !== undefined && options.list.length > 0) {
    let listSpace = options.space;
    const embedded: string[] = [];
    const entries = options.list.map((entry) => {
      const ref = normalizeLLMFriendlyRef(entry, { space: listSpace });
      if (ref === undefined) {
        // The bare alias grammar reads @ as its scope marker.
        if (entry.includes("@")) {
          throw new ValidationError(
            `A scoped piece cannot be selected for a bulk operation; drop ` +
              `the @scope suffix on ${JSON.stringify(entry)}.`,
            { exitCode: 1 },
          );
        }
        const bare = splitArgumentSuffix(entry);
        if (bare.input) {
          throw new ValidationError(
            `A bulk operation reads whole pieces; drop the #argument suffix ` +
              `on ${JSON.stringify(entry)}.`,
            { exitCode: 1 },
          );
        }
        return bare.target;
      }
      if (ref.scope !== undefined) {
        throw new ValidationError(
          `A scoped piece cannot be selected for a bulk operation; drop ` +
            `the @scope suffix on ${JSON.stringify(entry)}.`,
          { exitCode: 1 },
        );
      }
      if (ref.path.length > 0) {
        throw new ValidationError(
          `A bulk operation reads whole pieces; drop the path on ` +
            `${JSON.stringify(entry)}.`,
          { exitCode: 1 },
        );
      }
      if (ref.input) {
        throw new ValidationError(
          `A bulk operation reads whole pieces; drop the #argument suffix ` +
            `on ${JSON.stringify(entry)}.`,
          { exitCode: 1 },
        );
      }
      if (ref.embeddedSpace !== undefined) {
        embedded.push(ref.embeddedSpace);
        // A --url names the space itself; leave the deferred check to
        // settle an entry against it rather than manufacturing a --space
        // beside it.
        if (listSpace === undefined && options.url === undefined) {
          listSpace = ref.embeddedSpace;
        }
      }
      return ref.pieceId;
    });
    const spaceConfig = parseSpaceOptions(
      listSpace === options.space ? options : { ...options, space: listSpace },
    );
    if (embedded.length > 0) {
      spaceConfig.embeddedSpaces = [
        ...(spaceConfig.embeddedSpaces ?? []),
        ...embedded,
      ];
    }
    return { selector: { kind: "list", pieces: entries }, spaceConfig };
  }
  const pieceConfig = parsePieceOptions(options);
  if (pieceConfig.pieceScope !== undefined) {
    throw new ValidationError(
      "A scoped piece cannot hold the selected collection; drop the " +
        "@scope suffix.",
      { exitCode: 1 },
    );
  }
  // The holder is a piece, and `--path` is what names the collection inside
  // it, so a path on the address has nowhere to go. Refused here rather than
  // carried, because this is where the selector is built and a path it does
  // not carry is a path the run would drop. The `--list` branch above refuses
  // its own entries' paths for the same reason.
  if (pieceConfig.piecePath?.length) {
    throw new ValidationError(
      `A bulk operation reads whole pieces; drop the path on ` +
        `${JSON.stringify(pieceConfig.piecePath.join("/"))} and name the ` +
        `collection with --path.`,
      { exitCode: 1 },
    );
  }
  const path = (options.path ?? "").split("/").filter((s) => s !== "");
  if (path.length === 0) {
    throw new ValidationError(
      "--path names the collection; use --list to select pieces directly.",
      { exitCode: 1 },
    );
  }
  if (
    options.side !== undefined && options.side !== "input" &&
    options.side !== "result"
  ) {
    throw new ValidationError(
      `--side takes input or result, got "${options.side}".`,
      { exitCode: 1 },
    );
  }
  return {
    selector: {
      kind: "collection",
      holder: pieceConfig.piece,
      path,
      ...(options.side === undefined
        ? {}
        : { side: options.side as "input" | "result" }),
    },
    spaceConfig: pieceConfig,
  };
}

export async function surveyFromCommand(
  options: SurveyCLIOptions,
  deps: SurveyCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const { selector, spaceConfig } = readBulkSelection(options);
  const shared = {
    ...(options.root === undefined ? {} : { root: absPath(options.root) }),
    ...(options.test === undefined
      ? {}
      : { testPaths: options.test.map((p) => absPath(p)) }),
    ...(options.datafile === undefined
      ? {}
      : { dataFilePaths: options.datafile.map((p) => absPath(p)) }),
    ...(options.mainExport === undefined
      ? {}
      : { mainExport: options.mainExport }),
  };
  const retargets = (options.retarget ?? []).map((spec) => {
    const parsed = parseRetargetFlag(spec);
    return { ...parsed, source: { ...parsed.source, ...shared } };
  });

  const result = await (deps.runSurvey ?? runSurvey)(spaceConfig, {
    selector,
    ...(retargets.length === 0 ? {} : { retargets }),
    ...(options.dangerouslyAllowIncompatibleSchema
      ? { allowIncompatible: true }
      : {}),
    ...(options.validator === undefined
      ? {}
      : { validatorPath: absPath(options.validator) }),
  });

  const print = deps.render ?? render;
  const printHint = deps.printHint ?? hint;
  // A diff needs an after-survey that accounts for everything, so an
  // incomplete one takes the refusal below instead of being compared: a
  // verdict from a survey that dropped a piece is not a verdict.
  const diff = options.diff === undefined || !result.complete
    ? undefined
    : diffPlan(
      decodePlan(
        await (deps.readTextFile ?? Deno.readTextFile)(absPath(options.diff)),
      ),
      result.plan,
    );
  if (options.out !== undefined) {
    // The after-survey's own plan, whatever this run reports: it is the
    // artifact the next run's diff is taken against.
    const plan = encodePlan(result.plan);
    await (deps.writeTextFile ?? Deno.writeTextFile)(options.out, plan);
    printHint(`Wrote ${result.plan.rows.length} plan rows to ${options.out}`);
  }
  if (options.json) {
    print(diff ?? result, { json: true });
  } else if (diff !== undefined) {
    for (const line of planDiffLines(diff)) print(line);
  } else if (options.out === undefined) {
    print(encodePlan(result.plan).trimEnd());
  }
  for (const address of diff?.unplanned ?? []) {
    printHint(`held by the space but not by the plan: ${address}`);
  }
  for (const entry of result.tally) {
    printHint(
      `${entry.phase}: ${entry.count} on ` +
        `${entry.patternIdentity}#${entry.symbol}`,
    );
  }
  for (const failure of result.validatorFailures) {
    printHint(`validator: ${failure.piece} ${failure.problem}`);
  }
  if (!result.complete) {
    exitWithDataError(
      {
        message: [
          "Survey is incomplete; a write stage must refuse this plan.",
          ...result.problems.map(
            (problem) => `  unreadable: ${problem.piece} ${problem.problem}`,
          ),
          ...result.outside.map(
            (outside) =>
              `  registered outside the selection: ${outside.piece} on ` +
              `${outside.patternIdentity}#${outside.symbol}`,
          ),
        ].join("\n"),
      },
      deps,
    );
  }
  if (diff !== undefined && !planDiffConverged(diff)) {
    // A verification that finds work left is not a verification, so it does
    // not exit zero. The findings ride the message rather than a hint: a
    // quiet script is the caller most in need of which pieces they are.
    exitWithDataError(
      {
        message: [
          "The after-survey is not what the plan asked for.",
          ...planDiffFindings(diff).map((finding) => `  ${finding}`),
        ].join("\n"),
      },
      deps,
    );
  }
}

export interface RepairCLIOptions extends BulkSelectionOptions {
  fixer: string;
  plan?: string;
  apply?: boolean;
  out?: string;
}

export interface RepairCommandDependencies {
  runRepair?: typeof runRepair;
  render?: typeof render;
  writeTextFile?: typeof Deno.writeTextFile;
  printError?: (message: string) => void;
  printHint?: (message: string) => void;
  exit?: (code: number) => never;

  /** The process-end guard's effects; see {@link ApplyCommandDependencies}. */
  guard?: UnreportedRunDeps;
}

export async function repairFromCommand(
  options: RepairCLIOptions,
  deps: RepairCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const { selector, spaceConfig } = readBulkSelection(options);
  const request: RepairRunRequest = {
    selector,
    fixerPath: absPath(options.fixer),
    fixerName: options.fixer,
    ...(options.plan === undefined ? {} : { planPath: absPath(options.plan) }),
    ...(options.apply === true ? { apply: true } : {}),
    onRow: (row: RepairRow) => countApplyRow(progress, row),
  };
  // The repair runs one session rather than the retarget's grouped ones, but
  // it ends the same way: an await that stops settling drains the process at
  // code 0 with the fixer's writes half-made and nothing said about them.
  //
  // Watched, through the row reporter `repairPieces` offers: a run that stops
  // settling can then be described by the rows that did, rather than by an
  // admission that this process cannot see any.
  const progress = newApplyRunProgress(true);
  const guard = guardRunReport(
    () => describeUnreportedApplyRun("Repair", progress),
    deps.guard ?? {},
  );
  let report: RepairReport;
  try {
    report = await (deps.runRepair ?? runRepair)(spaceConfig, request);
  } catch (error) {
    guard.reported();
    throw error;
  }
  // As the retarget does: the guard stays armed over the writing of what the
  // engine returned, and says that is where the process ended.
  progress.phase = "reporting";
  // Before any of the reporting below, which writes files and renders: a
  // throw there must not swallow the receipt for writes that already landed.
  // `applied` is the engine's own count of rows it wrote, which settles what
  // a row's verdict alone cannot — a failed row may have failed at the write,
  // after it, or before reaching one.
  if (report.applied > 0) noteWroteTo(spaceConfig.space);
  const print = deps.render ?? render;
  const printHint = deps.printHint ?? hint;
  if (options.json) {
    // The canonical FabricValue encoding, not a JSON.stringify: a diffed
    // document's values may be Fabric specials — bytes, a hash — that a
    // plain serializer flattens into empty shells.
    print(jsonFromFabricValue(report as unknown as FabricValue));
  } else {
    const plan = encodePlan(report.plan);
    if (options.out !== undefined) {
      await (deps.writeTextFile ?? Deno.writeTextFile)(options.out, plan);
      printHint(`Wrote ${report.plan.rows.length} plan rows to ${options.out}`);
    } else {
      print(plan.trimEnd());
    }
  }
  const tally = new Map<string, number>();
  for (const row of report.rows) {
    tally.set(row.verdict, (tally.get(row.verdict) ?? 0) + 1);
  }
  printHint(
    [...tally.entries()].map(([verdict, count]) => `${verdict}: ${count}`)
      .join(" · "),
  );
  // Reported; the guard stands down before the exit below, which never
  // returns. See {@link reportApplyRun} for the same placement.
  guard.reported();
  if (options.apply !== true) {
    // The dry run's product is the exact per-piece diff, so every changed
    // position renders — through the data-model's own debug stringifier,
    // which shows a Fabric special value as itself.
    for (const row of report.rows) {
      for (const change of row.changes ?? []) {
        if (change.kind === "added") {
          printHint(
            `+ ${row.piece} ${change.path} ` +
              toCompactDebugString(change.after),
          );
        } else if (change.kind === "removed") {
          printHint(
            `- ${row.piece} ${change.path} ` +
              toCompactDebugString(change.before),
          );
        } else {
          printHint(
            `~ ${row.piece} ${change.path} ` +
              `${toCompactDebugString(change.before)} -> ` +
              toCompactDebugString(change.after),
          );
        }
      }
    }
  }
  for (const row of report.rows) {
    if (row.problem !== undefined) {
      printHint(`${row.verdict}: ${row.piece} ${row.problem}`);
    }
  }
  if (!report.complete) {
    exitWithDataError(
      {
        message: [
          options.apply === true
            ? "Repair did not complete; re-running resumes it."
            : "Repair found rows it must refuse.",
          // The problem rides the message, not a hint: a quiet script is
          // the caller most in need of the why.
          ...report.rows.filter((row) =>
            row.verdict !== "conforms" && row.verdict !== "repaired" &&
            (options.apply === true || row.verdict !== "would-change")
          ).map((row) =>
            `  ${row.verdict}: ${row.piece}` +
            (row.problem === undefined ? "" : ` ${row.problem}`)
          ),
        ].join("\n"),
      },
      deps,
    );
  }
}

export interface RetargetCLIOptions extends PieceCLIOptions {
  /** Inherited from the `piece` mount's global target options. */
  quiet?: boolean;

  plan: string;
  acceptUnretained?: string[];
  apply?: boolean;
  groupSize?: number;
  out?: string;
}

/** What every plan-driven apply command needs to report and to exit. */
export interface ApplyCommandDependencies {
  render?: typeof render;
  writeTextFile?: typeof Deno.writeTextFile;
  printError?: (message: string) => void;
  printHint?: (message: string) => void;
  exit?: (code: number) => never;

  /**
   * The process-end guard's effects. A run that writes arms one for its
   * whole life, so a process that ends before the run reports says so and
   * exits nonzero instead of draining silently at code 0
   * ([../lib/unreported-run.ts](../lib/unreported-run.ts)).
   */
  guard?: UnreportedRunDeps;
}

export interface RetargetCommandDependencies extends ApplyCommandDependencies {
  runRetarget?: typeof runRetarget;
  printNote?: (message: string) => void;
}

/**
 * The origin words on a row's line, which differ by whether this run wrote
 * the row. A row this run wrote reports what the write detached, since that
 * is what re-attaching by hand takes; every other row has no write to report
 * and carries the plan's recorded origin instead, labelled as such. The two
 * disagree exactly when the plan went stale before the run reached the row,
 * and the line then names both rather than picking one.
 */
function originWords(row: ApplyRow): string[] {
  if (row.verdict !== "applied") {
    return row.origin === undefined ? [] : [`origin ${row.origin}`];
  }
  if (row.detachedOrigin === undefined && row.origin === undefined) return [];
  return [
    `detached ${row.detachedOrigin ?? "nothing"}`,
    // Silent on the ordinary row where the plan was right, loud on the one
    // where it was not: a plan that recorded an origin this write did not
    // detach is a plan an operator must not re-attach from.
    ...(row.detachedOrigin === row.origin
      ? []
      : [`(plan recorded ${row.origin ?? "none"})`]),
  ];
}

/**
 * One report row as a line: the verdict, the piece, its phase, what the row
 * cost, what became of the origin, and what it broke. The cost is on the line
 * rather than in a summary because a run whose cost per piece is unknown
 * cannot be improved, and the number has to arrive while there is still a run
 * to reason about. The origin is on the line for the same reason: a
 * retarget's write detaches the piece from it, and the string is what
 * re-attaching by hand takes. See {@link originWords} for which string that
 * is on which row.
 */
export function formatApplyRow(row: ApplyRow): string {
  return [
    row.verdict,
    row.piece,
    ...(row.phase === undefined ? [] : [row.phase]),
    ...(row.elapsedMs === undefined ? [] : [`${row.elapsedMs}ms`]),
    ...originWords(row),
    ...(row.warning === undefined ? [] : [`! ${row.warning}`]),
    ...(row.problem === undefined ? [] : [`- ${row.problem}`]),
  ].join(" ");
}

/**
 * `cf piece retarget`: the plan consumer. The plan is the whole input — it
 * names the pieces, the reference each must still be on, and the source each
 * moves to — so this command carries no selection of its own. Dry by
 * default: without `--apply` the run is the classification alone.
 *
 * The report has exactly one destination. Streamed to stdout it arrives a
 * row at a time, as each row settles; written to a file or emitted as one
 * JSON document it cannot stream, and each row carries its own cost there
 * instead. Applying implies no verdict either way: the verification is
 * `cf piece survey --diff`, a separate invocation by design.
 */
export async function retargetFromCommand(
  options: RetargetCLIOptions,
  deps: RetargetCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  // Every mode reserves stdout for the report — streamed rows, one JSON
  // document, or nothing at all beside `--out` — and this run starts the
  // pieces it writes, so the runtime's console goes to stderr whether or not
  // `--json` is on the line. A pattern's own logging would otherwise land
  // between two rows of a machine-readable stream.
  const spaceConfig = { ...parseSpaceOptions(options), jsonOutput: true };
  const print = deps.render ?? render;
  const streaming = options.json !== true && options.out === undefined;
  // Armed before the first session opens and stood down by the report: a run
  // that stops settling anywhere in between ends the process, and without
  // this that ending is indistinguishable from a clean finish.
  const progress = newApplyRunProgress(true);
  const guard = guardRunReport(
    () => describeUnreportedApplyRun("Retarget", progress),
    deps.guard ?? {},
  );
  let report: ApplyReport;
  try {
    report = await (deps.runRetarget ?? runRetarget)(spaceConfig, {
      planPath: absPath(options.plan),
      ...(options.acceptUnretained === undefined
        ? {}
        : { accept: options.acceptUnretained }),
      ...(options.apply === true ? { apply: true } : {}),
      ...(options.groupSize === undefined
        ? {}
        : { groupSize: options.groupSize }),
      // Every mode watches the rows; only a streaming one prints them. What
      // the document modes cannot do is stream to stdout, and observing is
      // not streaming — they are the modes with the most to lose from a run
      // that never returns, since the document they emit is written from
      // the report and a run that never reports writes nothing at all.
      onRow: (row: ApplyRow) => {
        countApplyRow(progress, row);
        if (streaming) print(formatApplyRow(row));
      },
    });
  } catch (error) {
    // A run that ended by throwing reports through the error it threw, which
    // the CLI prints on its way to a nonzero exit.
    guard.reported();
    throw error;
  }
  // The engine returned; everything below is the writing of what it returned,
  // and that can end the process too — a throw here reaches the operator as
  // an error, but the tally it was about to print does not. The guard stays
  // armed over it and changes what it claims, rather than standing down and
  // leaving this stretch unguarded.
  progress.phase = "reporting";
  // Every accepted piece by name, through the note so `--quiet` cannot
  // silence it: a piece this move could not be reversed for is the fact the
  // operator most needs in front of them, and it is being recorded at the
  // only moment the acceptance is still a decision. The line states that
  // decision rather than an outcome — it is printed before the run's rows
  // are known, and on a dry run nothing moved at all.
  const printNote = deps.printNote ?? note;
  for (const piece of options.acceptUnretained ?? []) {
    printNote(
      `accepted as unrollbackable: ${piece} (moving it leaves no reversal)`,
    );
  }
  await reportApplyRun(
    report,
    {
      verb: "Retarget",
      space: spaceConfig.space,
      ...(options.apply === true ? { apply: true } : {}),
      ...(options.out === undefined ? {} : { out: options.out }),
      ...(options.json === true ? { json: true } : {}),
    },
    deps,
    guard,
  );
}

/**
 * A guarded apply run's row counts, empty before its first row settles.
 * `observed` is whether this run's engine is being handed a row reporter at
 * all: without one its rows settle unseen, and the process-end report must
 * say the count is unknown rather than say zero.
 */
function newApplyRunProgress(observed: boolean): ApplyRunProgress {
  return { observed, verdicts: new Map<string, number>(), phase: "running" };
}

/** Count one settled row toward what a process-end report would say. */
function countApplyRow(
  progress: ApplyRunProgress,
  row: { verdict: string },
): void {
  progress.verdicts.set(
    row.verdict,
    (progress.verdicts.get(row.verdict) ?? 0) + 1,
  );
}

/**
 * The tail every plan-driven apply command shares: the report to its one
 * destination, the verdict tally, and the exit discipline. Retarget and
 * rollback report identically because they run identically — one engine,
 * one vocabulary of verdicts — and a second copy of this would be the place
 * the two started saying different things about the same outcome.
 */
async function reportApplyRun(
  report: ApplyReport,
  run: {
    verb: string;
    apply?: boolean;
    out?: string;
    json?: boolean;
    space?: string;
  },
  deps: ApplyCommandDependencies,
  guard?: RunReportGuard,
): Promise<void> {
  const print = deps.render ?? render;
  const printHint = deps.printHint ?? hint;
  // A dry run classifies and writes nothing, so the receipt follows the
  // applied count rather than the flag: an `--apply` over a plan whose rows
  // have all landed already writes nothing either.
  if (run.space !== undefined && report.applied > 0) noteWroteTo(run.space);
  // The canonical FabricValue encoding, as the repair's report uses: one
  // encoding for one document, whichever destination it goes to.
  const encoded = jsonFromFabricValue(report as unknown as FabricValue);
  if (run.out !== undefined) {
    await (deps.writeTextFile ?? Deno.writeTextFile)(
      run.out,
      `${encoded}\n`,
    );
    printHint(`Wrote ${report.rows.length} report rows to ${run.out}`);
  } else if (run.json) {
    print(encoded);
  }
  const tally = new Map<string, number>();
  for (const row of report.rows) {
    tally.set(row.verdict, (tally.get(row.verdict) ?? 0) + 1);
  }
  printHint(
    [
      ...[...tally.entries()].map(([verdict, count]) => `${verdict}: ${count}`),
      `written: ${report.applied}`,
    ].join(" · "),
  );
  // The run has reported, so the process-end guard stands down here rather
  // than at the end of this function: the exit below never returns, and a
  // guard released after it would still be armed when the process ends.
  guard?.reported();
  // A row that landed and was warned about is a success the operator still
  // has to read. It rides the report itself, so `--json` and `--out` carry
  // it whatever the hint does; this is the human copy.
  for (const row of report.rows) {
    if (row.warning !== undefined) {
      printHint(`${row.verdict}: ${row.piece} warned: ${row.warning}`);
    }
  }
  // What a run detached is counted off what its writes observed, and what an
  // apply WOULD detach off what the plan recorded — the only value a row
  // with no write has. The two lines cannot both fire: a run that writes
  // reports no row as outstanding, and a run that reports one wrote nothing
  // at all, so each line is the whole claim its report supports. A row that
  // landed, was refused, or went unattempted supports neither, and gets
  // neither.
  //
  // One line rather than one per piece: an origin-following row is nearly
  // every row on a board that has one, and a per-row hint would bury the
  // stop lines the operator has to act on. The report itself names each
  // origin, and nothing re-attaches, so the line says where the work goes.
  const detached =
    report.rows.filter((row) => row.detachedOrigin !== undefined).length;
  if (detached > 0) {
    printHint(
      `detached from an origin: ${detached} of ${report.rows.length} rows; ` +
        `the report names each origin, and re-attaching is by hand.`,
    );
  }
  // A row whose write detached something other than what the plan recorded —
  // including nothing at all. The plan is stale for those rows, so an
  // operator re-attaching from the plan file rather than from this report
  // would restore an origin this run never touched.
  const stale =
    report.rows.filter((row) =>
      row.verdict === "applied" && row.detachedOrigin !== row.origin
    ).length;
  if (stale > 0) {
    printHint(
      `the plan's recorded origin was not what the write detached on ` +
        `${stale} of ${report.rows.length} rows; re-attach from this ` +
        `report rather than from the plan.`,
    );
  }
  // The dry run is where this matters most: it is the moment the detach is
  // still a decision, and the only one at which nothing has happened yet.
  const wouldDetach =
    report.rows.filter((row) =>
      row.origin !== undefined && row.verdict === "outstanding"
    ).length;
  if (wouldDetach > 0) {
    printHint(
      `an apply would detach a recorded origin on ${wouldDetach} of ` +
        `${report.rows.length} rows; the report names each origin, and ` +
        `re-attaching is by hand.`,
    );
  }
  if (!report.complete) {
    const settled = (row: ApplyRow) =>
      row.verdict === "landed" || row.verdict === "applied" ||
      (run.apply !== true && row.verdict === "outstanding");
    exitWithDataError(
      {
        message: [
          run.apply === true
            ? `${run.verb} did not complete; re-running resumes it.`
            : `${run.verb} found rows an apply would refuse.`,
          // The run's own trouble, as opposed to any piece's: a session that
          // would not open, would not release, or answered for another space.
          ...(report.stopReason === undefined
            ? []
            : [`  stopped: ${report.stopReason}`]),
          // Every unattempted piece by name, never a count of them: a count
          // is not something the operator of a stopped migration can act on.
          // On the message rather than a hint, for the same reason the
          // repair puts its problems there — a quiet script is the caller
          // most in need of them.
          ...report.rows.filter((row) => !settled(row)).map((row) =>
            `  ${row.verdict}: ${row.piece}` +
            (row.problem === undefined ? "" : ` ${row.problem}`)
          ),
        ].join("\n"),
      },
      deps,
    );
  }
}

export interface RollbackCLIOptions extends PieceCLIOptions {
  /** Inherited from the `piece` mount's global target options. */
  quiet?: boolean;

  plan: string;
  acceptUnretained?: string[];
  apply?: boolean;
  groupSize?: number;
  out?: string;
}

export interface RollbackCommandDependencies extends ApplyCommandDependencies {
  runRollback?: typeof runRollback;
  printNote?: (message: string) => void;
}

/**
 * `cf piece rollback`: the retarget's reversal, run from the retarget's own
 * plan. There is no second artifact — the rollback is derived from the plan
 * the retarget ran from — so this command takes that plan and nothing else
 * about the selection. Dry by default, and reported exactly as the retarget
 * reports, because it runs on the same engine.
 *
 * A piece whose prior source is not retained has no restore to run. Those
 * rows refuse the derivation by name, and the only way past is to name each
 * one on `--accept-unretained`, which leaves that piece out of the reversal
 * and says so. There is deliberately no flag that accepts all of them: one
 * flag over many rows turns many decisions into one.
 */
export async function rollbackFromCommand(
  options: RollbackCLIOptions,
  deps: RollbackCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  // Every mode reserves stdout for the report, as the retarget does and for
  // the same reason: this run starts the pieces it restores.
  const spaceConfig = { ...parseSpaceOptions(options), jsonOutput: true };
  const print = deps.render ?? render;
  const printHint = deps.printHint ?? hint;
  const streaming = options.json !== true && options.out === undefined;
  // The same process-end guard the retarget arms, for the same reason: this
  // runs on the same engine, over the same grouped sessions — and watches
  // its rows in every mode, as the retarget does and for the same reason.
  const progress = newApplyRunProgress(true);
  const guard = guardRunReport(
    () => describeUnreportedApplyRun("Rollback", progress),
    deps.guard ?? {},
  );
  let report: ApplyReport;
  let plan: PiecePlan;
  try {
    ({ report, plan } = await (deps.runRollback ?? runRollback)(
      spaceConfig,
      {
        planPath: absPath(options.plan),
        ...(options.acceptUnretained === undefined
          ? {}
          : { accept: options.acceptUnretained }),
        ...(options.apply === true ? { apply: true } : {}),
        ...(options.groupSize === undefined
          ? {}
          : { groupSize: options.groupSize }),
        onRow: (row: ApplyRow) => {
          countApplyRow(progress, row);
          if (streaming) print(formatApplyRow(row));
        },
      },
    ));
  } catch (error) {
    guard.reported();
    throw error;
  }
  // As the retarget does, and for the same reason: the writing of what the
  // engine returned is guarded too, under a claim that fits it.
  progress.phase = "reporting";
  printHint(`Derived ${plan.rows.length} rollback rows from ${options.plan}`);
  // Every accepted piece by name, on every run that carried one — through
  // the note rather than a hint, so `--quiet` does not silence it. A piece
  // this reversal cannot return is not advice, and it must not be
  // inferable only from a row that is missing.
  const printNote = deps.printNote ?? note;
  for (const piece of options.acceptUnretained ?? []) {
    printNote(
      `accepted as unrollbackable: ${piece} (left out of this reversal)`,
    );
  }
  await reportApplyRun(
    report,
    {
      verb: "Rollback",
      space: spaceConfig.space,
      ...(options.apply === true ? { apply: true } : {}),
      ...(options.out === undefined ? {} : { out: options.out }),
      ...(options.json === true ? { json: true } : {}),
    },
    deps,
    guard,
  );
}

export interface RestoreCLIOptions extends PieceCLIOptions {
  /** Inherited from the `piece` mount's global target options. */
  quiet?: boolean;

  revision?: string;
  apply?: boolean;
}

export interface RestoreCommandDependencies {
  runRestore?: typeof runRestore;
  render?: typeof render;
  printError?: (message: string) => void;
  printHint?: (message: string) => void;
  exit?: (code: number) => never;
}

/**
 * One revision of a piece's source log as a line: when it was accepted,
 * which reference it carries, the transition that recorded it, whether its
 * source is still there to restore, and whether the piece runs it now.
 */
export function formatRestorableRevision(
  revision: RestorableRevision,
): string {
  return [
    revision.revisionId,
    new Date(revision.timestamp).toISOString(),
    `${revision.patternIdentity}#${revision.symbol}`,
    revision.operation,
    revision.retained ? "retained" : "not-retained",
    ...(revision.current ? ["current"] : []),
  ].join(" ");
}

/**
 * `cf piece restore`: the single-piece restore, in front of the runtime's
 * own restore of a retained revision. Dry by default, like every other
 * operation in this group — without `--revision` the run is the listing of
 * what this piece could be returned to, and with one but without `--apply`
 * it is the preflight for that revision alone.
 *
 * A piece already standing where the restore would leave it — running the
 * named revision's reference and following no origin — is reported as such
 * and not rewritten, which is what makes restoring resumable one piece at a
 * time as much as in bulk. A piece that runs the reference while still
 * following an origin is not there: the restore severs the origin, so the
 * run has work to do and says which origin it would cut.
 */
export async function restoreFromCommand(
  options: RestoreCLIOptions,
  deps: RestoreCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  // A restore starts the piece it writes, so the runtime's console goes to
  // stderr and stdout stays the report's, `--json` or not.
  const pieceConfig = { ...parsePieceOptions(options), jsonOutput: true };
  const print = deps.render ?? render;
  const printHint = deps.printHint ?? hint;
  const outcome = await (deps.runRestore ?? runRestore)(pieceConfig, {
    ...(options.revision === undefined ? {} : { revisionId: options.revision }),
    ...(options.apply === true ? { apply: true } : {}),
  });
  // Before the reporting below, which renders and can exit: a restore that
  // landed is named whatever happens to the output describing it.
  if (outcome.restored) noteWroteTo(pieceConfig.space);
  if (options.json) {
    print(outcome, { json: true });
  } else if (options.revision === undefined) {
    // The listing is the answer to "what could this piece be returned to?",
    // so it goes to stdout rather than riding a hint: a script asking that
    // question is asking for these lines.
    for (const revision of outcome.revisions) {
      print(formatRestorableRevision(revision));
    }
  } else if (outcome.selected !== undefined) {
    print(formatRestorableRevision(outcome.selected));
  }
  if (outcome.warning !== undefined) {
    printHint(`the restored source ran with a warning: ${outcome.warning}`);
  }
  if (outcome.problem !== undefined) {
    exitWithDataError({ message: outcome.problem }, deps);
    return;
  }
  if (options.revision === undefined) {
    printHint(
      `${outcome.revisions.length} revision(s); name one with --revision`,
    );
  } else if (outcome.restored) {
    printHint(`restored ${outcome.piece} to ${options.revision}`);
  } else if (outcome.selected?.current === true) {
    // Running the reference is not the same as standing where the restore
    // would leave the piece: one that still follows an origin has the
    // detach ahead of it, so reporting it as needing nothing would hide the
    // write the operator asked for.
    printHint(
      outcome.origin === undefined
        ? `${outcome.piece} already runs ${options.revision}`
        : `${outcome.piece} runs the reference of ${options.revision} but ` +
          `follows ${outcome.origin}; --apply restores it and severs that ` +
          `origin`,
    );
  } else {
    printHint(
      `${outcome.piece} would be restored to ${options.revision}; ` +
        `--apply writes it`,
    );
  }
}

const importVersionModule = async () =>
  // deno-lint-ignore cf-imports/no-inline-module-import
  await import("../lib/pattern-versions.ts");

/** What a deploy uses of `lib/pattern-versions.ts`. */
type VersionModule = Pick<
  Awaited<ReturnType<typeof importVersionModule>>,
  "recordVersionInIndex" | "versionLine" | "versionJson"
>;

/**
 * `lib/pattern-versions.ts`, loaded on first use rather than with the
 * command, since recording reaches the compiler's identity code, which
 * starting `cf piece` must not load. A module that fails to load stands in
 * as one that keeps no version and reports why, so a deploy that committed
 * still succeeds.
 */
export const loadVersionModule = (
  load: () => Promise<VersionModule> = importVersionModule,
): Promise<VersionModule> =>
  load().catch((error): VersionModule => {
    const reason = describeFailure(error);
    return {
      recordVersionInIndex: () => Promise.resolve({ status: "failed", reason }),
      versionLine: (outcome) =>
        outcome.status === "failed"
          ? `Version not kept: ${outcome.reason}. The deploy itself succeeded.`
          : undefined,
      versionJson: (outcome) => ({
        status: outcome.status,
        ...("reason" in outcome ? { reason: outcome.reason } : {}),
      }),
    };
  });

/**
 * Keeps a deploy as a private version: `recordVersionInIndex` in
 * `lib/pattern-versions.ts`, as `loadVersionModule` loads it. Never throws.
 */
export async function recordVersionInIndex(
  identity: string,
  deployed: DeployedSource,
): Promise<VersionOutcome> {
  return await (await loadVersionModule()).recordVersionInIndex(
    identity,
    deployed,
  );
}

/**
 * The entry whose lineage a deploy of `main` continues: `--version-entry`
 * when given, else `main` itself.
 *
 * @throws ValidationError for `--version-entry` beside `--no-index-version`,
 * which keeps no version to place in a lineage.
 */
function versionEntryOf(
  options: Pick<PieceCLIOptions, "indexVersion" | "versionEntry">,
  main: string,
): string {
  if (options.versionEntry === undefined) return absPath(main);
  if (options.indexVersion === false) {
    throw new ValidationError(
      "--version-entry names the history a version continues; --no-index-version keeps none.",
      { exitCode: 1 },
    );
  }
  return absPath(options.versionEntry);
}

/** What a deploy's options say about the version it keeps. */
type VersionFacts = Pick<
  DeployedSource,
  "keepPrivate" | "versionOrigin" | "description" | "builtFrom"
>;

/**
 * What `--keep-private`, `--version-origin`, `--version-description` and
 * `--built-from` say about the version a deploy keeps.
 *
 * @throws ValidationError for a `--version-origin` other than `agent`, an
 * empty value, any of them beside `--no-index-version` (no version to
 * describe) or `--origin` (a piece that follows another pattern keeps no
 * version of its own), or `--version-origin agent` beside `--version-entry`
 * (an agent's version follows the piece, not a file).
 */
function versionFactsOf(
  options: Pick<
    PieceCLIOptions,
    | "indexVersion"
    | "keepPrivate"
    | "versionEntry"
    | "origin"
    | "versionOrigin"
    | "versionDescription"
    | "builtFrom"
  >,
): VersionFacts {
  const { versionOrigin, versionDescription, builtFrom } = options;
  const keepPrivate = options.keepPrivate === true;
  if (
    !keepPrivate && versionOrigin === undefined &&
    versionDescription === undefined && builtFrom === undefined
  ) return {};
  const refuse = (message: string): never => {
    throw new ValidationError(message, { exitCode: 1 });
  };
  if (options.indexVersion === false) {
    refuse(
      "--keep-private, --version-origin, --version-description and --built-from describe the version a deploy keeps; --no-index-version keeps none.",
    );
  }
  if (options.origin !== undefined) {
    refuse(
      "--keep-private, --version-origin, --version-description and --built-from describe a version of the piece's own source; a piece that follows --origin keeps none.",
    );
  }
  if (versionOrigin !== undefined && versionOrigin !== "agent") {
    refuse(
      `--version-origin takes \`agent\`, not "${versionOrigin}"; leave it out for your own source.`,
    );
  }
  if (versionOrigin !== undefined && options.versionEntry !== undefined) {
    refuse(
      "--version-origin agent keeps the version in the piece's history; --version-entry names a file's.",
    );
  }
  const description = versionDescription?.trim();
  const from = builtFrom?.trim();
  if (description === "" || from === "") {
    refuse("--version-description and --built-from take a non-empty value.");
  }
  return {
    ...(keepPrivate ? { keepPrivate } : {}),
    ...(versionOrigin === undefined ? {} : { versionOrigin: "agent" as const }),
    ...(description === undefined ? {} : { description }),
    ...(from === undefined ? {} : { builtFrom: from }),
  };
}

/**
 * Records no version, for `--no-index-version`: a deploy in a tight edit
 * loop makes no index call and never waits on the index.
 */
const skipIndexVersion = (): Promise<VersionOutcome> =>
  Promise.resolve({ status: "skipped", reason: "--no-index-version" });

/**
 * The version a deploy is recording, started from `onDeployed` once the
 * deploy commits; `settle` waits for it, prints its one line, if any, and
 * answers the outcome (`undefined` when nothing was deployed). The deploy
 * has committed by then, so the index adds latency to the command's exit
 * and never changes its outcome; a hung index connection holds the exit
 * for as long as the operating system keeps the connection open.
 */
function versionRecorder(
  record: (deployed: DeployedSource) => Promise<VersionOutcome>,
  entry: string,
  origin: string | undefined,
  print: (line: string) => void,
  facts: VersionFacts = {},
): {
  onDeployed: (deployed: DeployedProgram) => void;
  settle: () => Promise<VersionOutcome | undefined>;
} {
  let pending: Promise<VersionOutcome> | undefined;
  return {
    onDeployed: (deployed) => {
      pending = record({
        entry,
        ...deployed,
        ...facts,
        ...(origin === undefined ? {} : { origin }),
      });
    },
    settle: async () => {
      if (pending === undefined) return undefined;
      const outcome = await pending;
      const line = (await loadVersionModule()).versionLine(outcome);
      if (line !== undefined) print(line);
      return outcome;
    },
  };
}

export interface NewPieceCommandDependencies {
  newPiece?: typeof newPieceWithReceipt;

  /** Where the receipt goes, stdout unless the caller says otherwise. */
  render?: typeof render;

  /** Keeps a deploy as a private version; the pattern index by default. */
  recordVersion?: (deployed: DeployedSource) => Promise<VersionOutcome>;

  /** Where the version's line goes, stderr unless the caller says otherwise. */
  note?: (message: string) => void;

  /** The index `--from-link` asks what a link names; the real one by default. */
  openIndexClient?: (
    patternIndexUrl: string,
    identity: string,
  ) => Promise<Pick<PatternIndexClient, "getPattern">>;

  /** Records which published pattern a piece came from; the local store by default. */
  recordIndexedPiece?: (
    patternIndexUrl: string,
    pieceId: string,
    patternId: string,
  ) => Promise<void>;
}

/**
 * Remembers that `pieceId` was created from `patternId`, in the store for
 * the index under the state directory `env` names, so source saved from it
 * with `cf piece getsrc` and published again credits the original
 * (`remixedFrom`). A record that cannot be written costs that credit and
 * nothing else, so it warns rather than failing a creation that succeeded.
 */
export const recordIndexedPiece = async (
  patternIndexUrl: string,
  pieceId: string,
  patternId: string,
  env: (key: string) => string | undefined = (key) => Deno.env.get(key),
): Promise<void> => {
  try {
    await new PatternIndexStore(patternIndexStoreDir(patternIndexUrl, env))
      .recordIndexedPiece(pieceId, patternId);
  } catch (error) {
    console.error(
      `Could not record that ${pieceId} came from ${patternId}: ${
        describeFailure(error)
      }`,
    );
  }
};

/**
 * The pattern id of the shared version `link` names now, as the index answers
 * `getPattern {ref}`: a bare link is the pattern's stable version, `@beta` its
 * beta, `@<n>` exactly shared version n. The answer is one immutable version,
 * so the deploy that follows reads exactly what was resolved, and the piece
 * records it as `--from-index` would, for remix credit.
 */
export async function patternIdForLink(
  client: Pick<PatternIndexClient, "getPattern">,
  link: string,
): Promise<string> {
  let answer;
  try {
    answer = await client.getPattern({ ref: link });
  } catch (error) {
    if (error instanceof PatternIndexError && error.status === 404) {
      throw new ValidationError(
        `No shared pattern answers to the link ${link}: it may be mistyped, withdrawn, or not shared on that channel yet${
          link.includes("@") ? "" : ` (${link}@beta names its beta)`
        }.`,
        { exitCode: 1 },
      );
    }
    throw new Error(
      `pattern index lookup failed for the link ${link}: ${
        describeFailure(error)
      }`,
      { cause: error },
    );
  }
  // An index that answers without `link` did not read the ref as a link.
  if (answer.link === undefined) {
    throw new Error(
      `the pattern index did not resolve ${link} as a link; it may predate pattern links`,
    );
  }
  return answer.patternId;
}

/**
 * A client for the index at `patternIndexUrl`, signing as the key file
 * `identity` and presenting the chain the store for that index, under the
 * state directory `env` names, keeps for it.
 */
export const openIndexClient = async (
  patternIndexUrl: string,
  identity: string,
  env: (key: string) => string | undefined = (key) => Deno.env.get(key),
): Promise<Pick<PatternIndexClient, "getPattern">> =>
  await openPatternIndexClient({
    baseUrl: patternIndexUrl,
    signer: await loadIdentity(identity),
    store: new PatternIndexStore(patternIndexStoreDir(patternIndexUrl, env)),
  });

/** A shared link `cf piece new --from-link` names, and the index to ask. */
interface LinkedPatternEntry {
  link: string;
  patternIndexUrl: string;
}

/**
 * Where `cf piece new`'s program comes from: the `main` file, or the
 * published pattern `--from-index` (or the link `--from-link`) names, never
 * both and never neither. A
 * published pattern is read from the index the flag or `CF_PATTERN_INDEX_URL`
 * names, else the deployment's, and a malformed URL is refused here rather
 * than when the deploy reaches the network.
 */
function newPieceEntry(
  options: {
    fromIndex?: string;
    fromLink?: string;
    requestKey?: string;
    patternIndexUrl?: string;
    mainExport?: string;
    repository?: string;
    root?: string;
    test?: string[];
    datafile?: string[];
  },
  main: string | undefined,
): PieceEntry | LinkedPatternEntry {
  if (options.fromIndex !== undefined && options.fromLink !== undefined) {
    throw new ValidationError("Pass --from-index or --from-link, not both.");
  }
  const [flag, given] = options.fromLink === undefined
    ? ["--from-index", options.fromIndex]
    : ["--from-link", options.fromLink];
  if (given === undefined) {
    if (main === undefined) {
      throw new ValidationError(
        "Missing a pattern: pass a source file, --from-index <patternId>, or --from-link <link>.",
      );
    }
    return localPatternEntry(main, options);
  }
  if (flag === "--from-link" && options.requestKey !== undefined) {
    throw new ValidationError(
      "--request-key replays a creation of one fixed version, and a link can name a newer one by the retry; pass --from-index <patternId> instead.",
    );
  }
  if (main !== undefined) {
    throw new ValidationError(
      `${flag} creates the piece from a published pattern; drop the source file "${main}", or drop ${flag}.`,
    );
  }
  const named = given.trim();
  if (named === "") {
    throw new ValidationError(
      flag === "--from-index"
        ? "--from-index requires a non-blank pattern id."
        : "--from-link requires a non-blank link.",
    );
  }
  // The same index every cf pattern command uses: the flag, else
  // CF_PATTERN_INDEX_URL, else the deployment's.
  const patternIndexUrl = options.patternIndexUrl?.trim() ||
    DEFAULT_PATTERN_INDEX_URL;
  // The index client appends a function name to the base's path, so it
  // refuses a base with a query or fragment; refused here too, before the
  // space root is touched.
  const base = URL.parse(patternIndexUrl);
  if (
    base === null || (base.protocol !== "https:" && base.protocol !== "http:")
  ) {
    throw new ValidationError(
      `--pattern-index-url must be an http(s) URL: ${patternIndexUrl}`,
    );
  }
  if (base.search !== "" || base.hash !== "") {
    throw new ValidationError(
      `--pattern-index-url must not carry a query or fragment: ${patternIndexUrl}`,
    );
  }
  return flag === "--from-index"
    ? { patternId: named, patternIndexUrl }
    : { link: named, patternIndexUrl };
}

/**
 * `cf piece new`'s action, as a function a test can call.
 *
 * The registration chain around it is not reachable from a test, so an action
 * left inline is not either — and what this one decides is worth reaching:
 * which options become the naming request `newPiece` receives, and that the
 * address it points a reader at is the slug when there is one.
 */
export async function newPieceFromCommand(
  // deno-lint-ignore no-explicit-any
  options: any,
  main: string | undefined,
  deps: NewPieceCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const named = newPieceEntry(options, main);
  const spaceConfig = parseSpaceOptions(options);
  const input = options.inputFile === undefined
    ? undefined
    : JSON.parse(await Deno.readTextFile(options.inputFile));
  if (
    options.inputFile !== undefined &&
    (input === null || typeof input !== "object" || Array.isArray(input))
  ) {
    throw new Error("`--input-file` must contain a JSON object.");
  }
  const facts = versionFactsOf(options);
  if (main === undefined && Object.keys(facts).length > 0) {
    throw new ValidationError(
      "--keep-private, --version-origin, --version-description and --built-from describe the version a deploy of a file keeps; a piece from the index keeps none.",
      { exitCode: 1 },
    );
  }
  // A link is resolved to the one shared version it names now, which then
  // deploys and is recorded exactly as `--from-index` would.
  const entry: PieceEntry = "link" in named
    ? {
      patternId: await patternIdForLink(
        await (deps.openIndexClient ?? openIndexClient)(
          named.patternIndexUrl,
          spaceConfig.identity,
        ),
        named.link,
      ),
      patternIndexUrl: named.patternIndexUrl,
    }
    : named;
  const version = main === undefined ? undefined : versionRecorder(
    options.indexVersion === false ? skipIndexVersion : deps.recordVersion ??
      ((deployed) => recordVersionInIndex(spaceConfig.identity, deployed)),
    versionEntryOf(options, main),
    undefined,
    deps.note ?? note,
    facts,
  );
  const { pieceId, name } = await (deps.newPiece ?? newPieceWithReceipt)(
    spaceConfig,
    entry,
    {
      ...(version === undefined ? {} : { onDeployed: version.onDeployed }),
      start: options.start,
      slug: options.slug,
      force: !!options.force,
      ...(input === undefined ? {} : { input }),
      ...(options.requestKey === undefined
        ? {}
        : { requestKey: options.requestKey }),
    },
  );
  // `--json` is the machine surface: one object naming the piece and, for a
  // piece from the index that has one, the pattern's display name, and for
  // one from a file, what became of its private version.
  const print = deps.render ?? render;
  if (options.json) {
    const kept = await version?.settle();
    print(
      {
        pieceId,
        ...(name === undefined ? {} : { name }),
        ...(kept === undefined
          ? {}
          : { version: (await loadVersionModule()).versionJson(kept) }),
      },
      { json: true },
    );
  } else {
    print(pieceId);
    await version?.settle();
  }
  if ("patternId" in entry) {
    await (deps.recordIndexedPiece ?? recordIndexedPiece)(
      entry.patternIndexUrl,
      pieceId,
      entry.patternId,
    );
  }
  const browserPieceRef = options.slug ?? pieceId;
  // A piece from the index has no local source to update from until it is
  // saved; building on it publishes it as a remix.
  const updateCode = main === undefined
    ? `\n  → Build on it:     cf piece getsrc --cell ${pieceId} ./src, edit, then cf pattern share ./src/<entry file>`
    : `\n  → Update code:     cf piece setsrc --cell ${pieceId} ${main} ...`;
  hint(cliText(`NEXT STEPS:
  → Open in browser: ${spaceConfig.apiUrl}/${spaceConfig.space}/${browserPieceRef}${updateCode}
  → Test a callable: cf piece call --cell ${pieceId} <callableName> ...
  → Inspect state:   cf piece inspect --cell ${pieceId} ...`));
}

export interface SlugListCommandDependencies {
  listSpaceSlugs?: typeof listSpaceSlugs;
  renderSlugSummaries?: typeof renderSlugSummaries;
}

export async function listSlugsFromCommand(
  options: PieceSummaryCLIOptions,
  deps: SlugListCommandDependencies = {},
): Promise<void> {
  const slugs = await (deps.listSpaceSlugs ?? listSpaceSlugs)(
    parseSpaceOptions(options),
  );
  (deps.renderSlugSummaries ?? renderSlugSummaries)(slugs, !!options.json);
}

export interface PieceDescribeCommandDependencies {
  describePiece?: typeof describePiece;

  /** Where the page goes, stdout unless the caller says otherwise. */
  render?: typeof render;

  /** Where the next steps go, stderr unless the caller says otherwise. */
  hint?: typeof hint;
}

/** `cf piece describe`'s action, held apart from the cliffy chain the way
 * `listPiecesFromCommand` is: the seam is what lets a test drive the whole
 * action — quiet mode, config parse, both output shapes, and the hint —
 * without a live piece behind it. */
export async function describePieceFromCommand(
  options:
    & PieceSummaryCLIOptions
    & { all?: boolean; quiet?: boolean },
  deps: PieceDescribeCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const pieceConfig = parsePieceOptions(options);
  const print = deps.render ?? render;
  const description = await (deps.describePiece ?? describePiece)(pieceConfig);
  if (options.json) {
    print(pieceDescribeJson(description, !!options.all), { json: true });
    return;
  }
  for (const line of pieceDescribeLines(description, !!options.all)) {
    print(line);
  }
  (deps.hint ?? hint)(
    cliText(
      `TIP: 'cf piece verbs --cell ${pieceConfig.piece} --json' has each verb's schemas; 'cf piece call --cell ${pieceConfig.piece} <verb> --help' documents one verb.`,
    ),
  );
}

export interface PieceSearchCommandDependencies {
  searchPieces?: typeof searchPieces;
  renderPieceSummaries?: typeof renderPieceSummaries;
}

export async function searchPiecesFromCommand(
  options: PieceSummaryCLIOptions,
  query: string,
  deps: PieceSearchCommandDependencies = {},
): Promise<void> {
  const pieces = await (deps.searchPieces ?? searchPieces)(
    parseSpaceOptions(options),
    query,
  );
  (deps.renderPieceSummaries ?? renderPieceSummaries)(pieces, !!options.json);
}

/** Injectable dependencies for testing the `piece setsrc` command boundary. */
export interface SetPieceSourceCommandDependencies {
  setPiecePattern?: typeof setPiecePattern;

  /** Told what was deployed once storage accepted it. */
  onDeployed?: (deployed: DeployedProgram) => void;
}

/** Injectable effects for testing the `piece setsrc` action. */
export interface ApplyPieceSourceCommandDependencies {
  setPieceSourceFromCommand?: typeof setPieceSourceFromCommand;
  render?: (message: string) => void;
  printError?: (message: string) => void;
  warn?: (message: string) => void;
  hint?: (message: string) => void;
  /** Exit-status seam for a committed source whose running refresh failed. */
  setExitCode?: (code: number) => void;

  /** Keeps a deploy as a private version; the pattern index by default. */
  recordVersion?: (deployed: DeployedSource) => Promise<VersionOutcome>;
}

/** Injectable dependencies for testing `piece setsrc --check`. */
export interface CheckPieceSourceCommandDependencies {
  checkPiecePattern?: typeof checkPiecePattern;

  /** `exitWithDataError`'s seam, so a test can observe the refusal. */
  exit?: Parameters<typeof exitWithDataError>[1];
}

/**
 * Run the `piece setsrc --check` preflight. Applies nothing. A piece off a
 * pin, a held revision id, and a deployment that takes neither revision flag
 * are refused with the exit status the update would end with.
 *
 * Deliberately parses the same options `setsrc` does, so the check is aimed at
 * the piece and entry the apply would have used — a preflight against a
 * different target is worse than none.
 *
 * The refusal is raised here rather than in the command's action so that the
 * decision — including the non-zero exit that lets `--check` gate a deploy
 * script — is reachable by a test. The action only renders what it returns.
 */
export async function checkPieceSourceFromCommand(
  options: PieceCLIOptions,
  mainPath: string,
  deps: CheckPieceSourceCommandDependencies = {},
): Promise<{
  config: PieceConfig;
  report: PatternCompatibilityReport;
  summary: string;
}> {
  const config = parsePieceOptions(options);
  let report: PatternCompatibilityReport;
  try {
    report = await (deps.checkPiecePattern ?? checkPiecePattern)(
      config,
      localPatternEntry(mainPath, options),
      {
        ...setsrcPins(options),
        ...(options.origin === undefined ? {} : { origin: options.origin }),
      },
    );
  } catch (error) {
    const refusal = setsrcRefusal(error);
    if (refusal === undefined) throw error;
    // The refusal the update would give, with the update's exit status.
    (deps.exit?.printError ?? console.error)(
      `${mainPath} cannot replace the source for piece ${config.piece}: ` +
        refusal.message,
    );
    return (deps.exit?.exit ?? Deno.exit)(refusal.exitCode);
  }
  if (!report.compatible) {
    // A refusal is a data condition — this source and this piece's stored
    // state don't fit — not an arg-parse failure, so it reports like the
    // `cf cell get` / `piece link` data errors above: plain stderr and exit 1,
    // never a Cliffy ValidationError, which would dump the usage screen over
    // the verdict.
    exitWithDataError({
      message:
        `${mainPath} cannot replace the source for piece ${config.piece}:\n${report.message}`,
    }, deps.exit);
  }
  return {
    config,
    report,
    summary: `${mainPath} can replace the source for piece ${config.piece}`,
  };
}

/**
 * Apply the parsed `piece setsrc` command while preserving its safety flag.
 *
 * `update` is the accepted setup transaction's receipt. Its pattern pointer
 * names what this command committed even when a concurrent command commits a
 * newer source before this one finishes its post-commit work.
 */
export async function setPieceSourceFromCommand(
  options: PieceCLIOptions,
  mainPath: string,
  deps: SetPieceSourceCommandDependencies = {},
): Promise<{
  config: PieceConfig;
  update: Awaited<ReturnType<typeof setPiecePattern>>;
}> {
  const config = parsePieceOptions(options);
  const update = await (deps.setPiecePattern ?? setPiecePattern)(
    config,
    localPatternEntry(mainPath, options),
    {
      dangerouslyAllowIncompatibleSchema:
        options.dangerouslyAllowIncompatibleSchema,
      ...setsrcPins(options),
      ...(options.origin === undefined ? {} : { origin: options.origin }),
      ...(deps.onDeployed === undefined ? {} : { onDeployed: deps.onDeployed }),
    },
  );
  return { config, update };
}

/**
 * The preconditions `setsrc`'s flags name, as a source update and its check
 * take them: `--expect`, `--expect-revision` and `--revision-id`.
 *
 * @throws ValidationError for a value any of them cannot take.
 */
function setsrcPins(
  options: PieceCLIOptions,
): Pick<
  SetPiecePatternOptions,
  "expectedPattern" | "expectedRevision" | "revisionId"
> {
  return {
    ...(options.expect === undefined
      ? {}
      : { expectedPattern: parsePatternPin(options.expect) }),
    ...(options.expectRevision === undefined
      ? {}
      : { expectedRevision: parseRevisionPin(options.expectRevision) }),
    ...(options.revisionId === undefined
      ? {}
      : { revisionId: parseRevisionId(options.revisionId) }),
  };
}

/** The flags `cf piece follow` takes beyond the shared piece flags. */
export interface FollowPieceSourceCLIOptions extends PieceCLIOptions {
  quiet?: boolean;
}

/**
 * Exit status of a `follow` or `setsrc` refused because the piece is off a
 * pin: the piece's source is unchanged (the candidate program may already be
 * stored in the space), and a script can tell that from a failure.
 */
export const PIN_REFUSED_EXIT_CODE = 3;

/**
 * Exit status of a `setsrc` refused as `revision-unsupported`: it carried
 * `--expect-revision` or `--revision-id` to a serving deployment that takes
 * neither, so nothing was sent, and every retry against that deployment is
 * refused the same way. Its own status so that a script can stop retrying
 * without reading the message; `cf` ends a usage error with 2, a pin refusal
 * with 3 and a `profile repair-root` refusal over server execution with 4.
 */
export const REVISION_UNSUPPORTED_EXIT_CODE = 5;

/**
 * The `code` `piece setsrc --json` prints on stdout in place of a receipt.
 * `source-moved`: a pin (`--expect`, `--expect-revision`) did not hold, or
 * another write changed the source inside the update's window.
 * `revision-exists`: the source log holds the `--revision-id`.
 * `revision-unsupported`: the deployment takes neither revision flag.
 * `incompatible`: the candidate does not fit the piece's retained state (its
 * schemas, its stored argument or the links that argument holds), as
 * `--check` would report.
 * `invalid-arguments`: the command's arguments were refused before anything
 * was sent, a slug's path once the slug was read.
 * After any of those five the piece's source is unchanged; after
 * `source-moved`, `revision-exists` or `incompatible` the candidate program
 * may already be stored in the space.
 * `outcome-unknown`: any other failure, after which the command does not say
 * whether the source changed.
 */
export type SetsrcFailureCode =
  | "source-moved"
  | "revision-exists"
  | "revision-unsupported"
  | "incompatible"
  | "invalid-arguments"
  | "outcome-unknown";

/**
 * The failures `applyPieceSourceCommandAction` has printed its `--json`
 * object for and thrown on. The command's error handler meets those too, and
 * leaves them alone, so that stdout carries one object.
 */
const setsrcFailuresPrinted = new WeakSet<object>();

/**
 * The parser's error handler for `piece setsrc`: under `--json`, a command
 * line the parser refuses prints its `invalid-arguments` object on stdout,
 * as every failure the handler meets does, since the parser refuses it
 * before the handler runs. The error is then thrown on, so the message goes
 * to stderr and the command ends with the usage error's status, without the
 * help screen that would otherwise share stdout with the object. The parser
 * calls this for a failure the handler threw on as well, which already
 * printed its object.
 */
export function printSetsrcUsageErrorJson(
  error: Error,
  command: { getMainCommand(): { getRawArgs(): string[] } },
  printOut: (line: string) => void = console.log,
): void {
  if (!hasJsonArgument(command.getMainCommand().getRawArgs())) return;
  if (
    error instanceof ValidationError && !setsrcFailuresPrinted.has(error)
  ) {
    printOut(
      safeStringify(setsrcFailureJson("invalid-arguments", error.message)),
    );
  }
  throw error;
}

/**
 * What `piece setsrc --json` prints on stdout for an update that printed no
 * receipt: the failure's {@link SetsrcFailureCode} and its message.
 */
export function setsrcFailureJson(
  code: SetsrcFailureCode,
  message: string,
): { code: SetsrcFailureCode; message: string } {
  return { code, message };
}

/**
 * The refusal a failed `setsrc` ends with, with its code and exit status;
 * `undefined` for a failure that leaves the outcome unknown, and for
 * arguments refused before anything was sent. A pinned served update's
 * `source-moved` and `revision-exists` arrive here already as the in-process
 * errors (`updateOnServer`), so an unpinned `source-moved`, a lost race,
 * stays a failure. A served failure is decided by its code alone, and only
 * a failure raised in this process is read for a compatibility refusal
 * ({@link isPieceSourceCompatibilityRefusal}).
 */
function setsrcRefusal(error: unknown):
  | {
    code: Exclude<SetsrcFailureCode, "outcome-unknown">;
    message: string;
    exitCode: number;
  }
  | undefined {
  if (error instanceof PieceSourceRevisionExistsError) {
    return {
      code: "revision-exists",
      message: error.message,
      exitCode: PIN_REFUSED_EXIT_CODE,
    };
  }
  if (error instanceof PieceSourceChangedError) {
    return {
      code: "source-moved",
      message: error.message,
      exitCode: PIN_REFUSED_EXIT_CODE,
    };
  }
  // A serving deployment's code is its answer, whatever the message says.
  if (error instanceof ServedLifecycleError) {
    if (error.code === "revision-unsupported") {
      return {
        code: "revision-unsupported",
        message: error.message,
        exitCode: REVISION_UNSUPPORTED_EXIT_CODE,
      };
    }
    // What the in-process refusal below is answered with.
    if (error.code === "incompatible") {
      return incompatibleRefusal(error.message);
    }
    return undefined;
  }
  // Arguments refused before anything was sent, whatever they quote.
  if (error instanceof ValidationError) return undefined;
  if (error instanceof Error && isPieceSourceCompatibilityRefusal(error)) {
    return incompatibleRefusal(error.message);
  }
  return undefined;
}

/**
 * Helper for {@link setsrcRefusal}: the `incompatible` refusal, with exit
 * status 1, as `--check` and `follow` end an incompatible candidate.
 */
function incompatibleRefusal(
  message: string,
): { code: "incompatible"; message: string; exitCode: number } {
  return { code: "incompatible", message, exitCode: 1 };
}

/** Injectable effects for {@link followPieceSourceAction}. */
export interface FollowPieceSourceCommandDependencies {
  followPieceSource?: typeof followPieceSource;
  render?: (value: unknown) => void;
  hint?: (message: string) => void;
  printError?: (message: string) => void;
  setExitCode?: (code: number) => void;
}

/**
 * The `cf piece follow <origin>` action body: points the piece at the origin
 * and reports the transition. A candidate the piece cannot take is reported
 * with the compatibility message and a non-zero exit, and nothing is written.
 */
export async function followPieceSourceAction(
  options: FollowPieceSourceCLIOptions,
  origin: string,
  deps: FollowPieceSourceCommandDependencies = {},
): Promise<void> {
  setQuietMode(!!options.quiet);
  const config = parsePieceOptions(options);
  const trimmed = origin.trim();
  if (trimmed.length === 0) {
    throw new ValidationError("An origin is required.", { exitCode: 1 });
  }
  const setExitCode = deps.setExitCode ?? ((code: number) => {
    Deno.exitCode = code;
  });
  let result: FollowPieceSourceResult;
  try {
    result = await (deps.followPieceSource ?? followPieceSource)(
      config,
      trimmed,
      {
        dangerouslyAllowIncompatibleSchema:
          options.dangerouslyAllowIncompatibleSchema,
        ...(options.expect === undefined
          ? {}
          : { expectedPattern: parsePatternPin(options.expect) }),
        ...(options.expectRevision === undefined
          ? {}
          : { expectedRevision: parseRevisionPin(options.expectRevision) }),
      },
    );
  } catch (error) {
    if (!(error instanceof PieceSourceChangedError)) throw error;
    // A refusal the caller asked for rather than a failure: the piece moved
    // off what was inspected, nothing was written, and the status says so to
    // a script that has to tell the two apart.
    (deps.printError ?? console.error)(
      `${config.piece} was not pointed at ${trimmed}: ${error.message}`,
    );
    setExitCode(PIN_REFUSED_EXIT_CODE);
    return;
  }
  if (result.status === "incompatible") {
    (deps.printError ?? console.error)(
      `The source ${trimmed} serves now cannot replace what ${config.piece} ` +
        `runs: ${result.message}`,
    );
    if (!options.dangerouslyAllowIncompatibleSchema) {
      (deps.printError ?? console.error)(
        "Review the incompatibility before retrying with " +
          "--dangerously-allow-incompatible-schema. Existing links may no " +
          "longer fit the new pattern.",
      );
    }
    setExitCode(1);
    return;
  }
  if (result.acceptedIncompatibility !== undefined) {
    (deps.render ?? render)(
      `Accepted incompatibility: ${result.acceptedIncompatibility}`,
    );
  }
  (deps.render ?? render)(`${config.piece} now follows ${trimmed}`);
  if (result.executionWarning !== undefined) {
    // The transition is durable, but the piece did not come back up: said
    // where `--quiet` cannot hide it, and exit non-zero so a script cannot
    // read the receipt as a healthy piece — the same shape `setsrc` reports.
    (deps.printError ?? console.error)(
      `The follow committed, but refreshing the running piece failed: ${result.executionWarning}`,
    );
    setExitCode(1);
    return;
  }
  (deps.hint ?? hint)(cliText(`NEXT STEPS:
  → Inspect state: cf piece inspect --cell ${config.piece} ...
  → Open the piece in the shell; each later release of the origin is adopted there.`));
}

/**
 * Parses `--expect`, a pattern written `<identity>#<symbol>`. The
 * `cf:module/` prefix `cf piece inspect` prints before a pattern reference is
 * accepted, so a reference copied from there pins as written.
 *
 * @throws ValidationError when either half is empty or `#` is missing.
 */
export function parsePatternPin(
  spec: string,
): { identity: string; symbol: string } {
  const ref = spec.trim().replace(/^cf:module\//, "");
  const hash = ref.lastIndexOf("#");
  const identity = ref.slice(0, hash);
  const symbol = ref.slice(hash + 1);
  if (hash < 0 || identity.length === 0 || symbol.length === 0) {
    throw new ValidationError(
      `--expect takes <identity>#<symbol>, got "${spec}".`,
      { exitCode: 1 },
    );
  }
  return { identity, symbol };
}

/**
 * Parses `--expect-revision`: a revision id, or `none` for a source log that
 * must be empty, which `changeSource()` pins as `null`.
 *
 * @throws ValidationError for an empty value.
 */
export function parseRevisionPin(spec: string): string | null {
  const revision = spec.trim();
  if (revision.length === 0) {
    throw new ValidationError(
      "--expect-revision takes a revision id, or none.",
      { exitCode: 1 },
    );
  }
  return revision === "none" ? null : revision;
}

/**
 * Parses `--revision-id`: the id the revision a source update appends gets,
 * in the form a source update takes one. The id is taken exactly as given,
 * with nothing trimmed, since a caller looks for it in the log by the value
 * it chose; one the form refuses is refused here as the controller and the
 * wire refuse it.
 *
 * @throws ValidationError for an id not in that form.
 */
export function parseRevisionId(id: string): string {
  if (!isCallerSourceRevisionId(id)) {
    throw new ValidationError(
      `--revision-id takes ${CALLER_SOURCE_REVISION_ID_FORM}, got "${id}".`,
      { exitCode: 1 },
    );
  }
  return id;
}

/**
 * The receipt `piece setsrc --json` prints, named as
 * `cf piece inspect --pattern-identity --json` names a piece's source pin.
 * `refresh` is the receipt's own: a receipt is printed only for a committed
 * update, and `refresh.status` says whether the running piece came back up
 * after it.
 */
export function setsrcReceiptJson(update: PieceSourceUpdate): {
  piece: string;
  patternIdentity: string;
  symbol: string;
  revisionId: string;
  seq: number;
  origin?: string;
  refresh: PieceSourceUpdate["refresh"];
} {
  return {
    piece: update.pieceId,
    patternIdentity: update.ref.identity,
    symbol: update.ref.symbol,
    revisionId: update.revisionId,
    seq: update.seq,
    ...(update.origin === undefined ? {} : { origin: update.origin }),
    refresh: update.refresh,
  };
}

/**
 * Applies `piece setsrc` and renders the receipt returned by the commit, as
 * JSON under `--json`. A piece off the `--expect` pin ends the command with
 * {@link PIN_REFUSED_EXIT_CODE} and one line on stderr, with the piece's
 * source as it was; the program the update carried may already be stored in
 * the space.
 */
export async function applyPieceSourceCommandAction(
  options: PieceCLIOptions,
  mainPath: string,
  deps: ApplyPieceSourceCommandDependencies = {},
): Promise<void> {
  const setExitCode = deps.setExitCode ?? ((code: number) => {
    Deno.exitCode = code;
  });
  let version: ReturnType<typeof versionRecorder>;
  let applied: Awaited<ReturnType<typeof setPieceSourceFromCommand>>;
  // Everything up to the receipt runs inside this one handler, the parsing
  // of the version options included, so that under `--json` every failure
  // prints its object on stdout.
  try {
    version = versionRecorder(
      options.indexVersion === false ? skipIndexVersion : deps.recordVersion ??
        ((deployed) =>
          recordVersionInIndex(parseSpaceOptions(options).identity, deployed)),
      versionEntryOf(options, mainPath),
      options.origin,
      deps.warn ?? note,
      versionFactsOf(options),
    );
    applied = await (
      deps.setPieceSourceFromCommand ?? setPieceSourceFromCommand
    )(options, mainPath, { onDeployed: version.onDeployed });
  } catch (error) {
    const refusal = setsrcRefusal(error);
    if (options.json) {
      // Without a receipt, a script reads what happened from this object's
      // `code` rather than from the prose on stderr. Arguments are refused
      // before anything is sent, a slug's path once the slug is read, which
      // a usage error says by its type.
      (deps.render ?? render)(safeStringify(setsrcFailureJson(
        refusal?.code ??
          (error instanceof ValidationError
            ? "invalid-arguments"
            : "outcome-unknown"),
        error instanceof Error ? error.message : String(error),
      )));
      if (typeof error === "object" && error !== null) {
        setsrcFailuresPrinted.add(error);
      }
    }
    if (refusal === undefined) throw error;
    // A refusal the caller asked for, or one no retry against this
    // deployment escapes, rather than a failure: the piece's source is
    // unchanged.
    (deps.printError ?? console.error)(
      `${parsePieceOptions(options).piece} was not set to ${mainPath}: ` +
        refusal.message,
    );
    setExitCode(refusal.exitCode);
    return;
  }
  const { config, update } = applied;
  (deps.render ?? render)(
    options.json
      ? safeStringify(setsrcReceiptJson(update))
      : setsrcSuccessLine(config, update),
  );
  await version.settle();
  const refreshWarning = setsrcRefreshWarning(update);
  if (refreshWarning !== undefined) {
    (deps.warn ?? note)(refreshWarning);
    (deps.hint ?? hint)(cliText(`RECOVERY CHECKS:
  → Start the piece:  cf piece render --cell ${config.piece} ...
  → Inspect state:    cf piece inspect --cell ${config.piece} ...
  → Read saved source: cf piece getsrc --cell ${config.piece} <outpath> ...

The source commit is durable, but this deploy is not healthy until the piece
starts. The command exits non-zero so scripts cannot mistake the receipt for a
successful refresh.`));
    setExitCode(1);
    return;
  }
  (deps.hint ?? hint)(cliText(`NEXT STEPS:
  → Test in browser: ${config.apiUrl}/${config.space}/${config.piece}
  → Test a callable: cf piece call --cell ${config.piece} <callableName> ...
  → Verify state:    cf cell get --cell ${config.piece} <path> ...
  → Full inspect:    cf piece inspect --cell ${config.piece} ...`));
}

/**
 * Splits the qualifiers off a bare piece id or slug, which the cell reference
 * grammar reads as it reads a reference's piece segment: a scope is written
 * `@user` or `@scope=user`. A segment the grammar refuses is a usage error. A
 * pin is refused, since a target names the piece as it is rather than a
 * pattern it must run, and so is `@inherit`, since a target has no reference
 * to inherit a scope from.
 */
function parseScopedId(id: string): { id: string; scope?: CellScope } {
  let segment;
  try {
    segment = parsePieceSegment(id);
  } catch (error) {
    throw new ValidationError(describeFailure(error), { exitCode: 1 });
  }
  if (segment.pin !== undefined || segment.scope === "inherit") {
    throw new ValidationError(
      `"${id}" carries a \`@pin\` or \`@inherit\` qualifier, which a target does not take.`,
      { exitCode: 1 },
    );
  }
  return segment.scope === undefined
    ? { id: segment.id }
    : { id: segment.id, scope: segment.scope };
}

/**
 * The target of a command that acts on the identity's own Home space: the
 * identity and the server, with no space to name.
 */
function parseIdentityTargetOptions(
  input: PieceCLIOptions,
): Omit<SpaceConfig, "space"> {
  if (!input.identity) {
    throw new ValidationError(
      `Missing required option: "--identity", or "CF_IDENTITY".`,
      { exitCode: 1 },
    );
  }
  const apiUrl = input.apiUrl;
  if (!apiUrl) {
    throw new ValidationError(
      `Missing required option: "--api-url", or "CF_API_URL".`,
      { exitCode: 1 },
    );
  }
  return { identity: absPath(input.identity), apiUrl };
}

export function parsePieceOptions(
  input: PieceCLIOptions,
  parseOptions?: { acceptsPath?: boolean; acceptsArgument?: boolean },
): PieceConfig {
  const options = parseSpaceOptions(input);
  if (!("piece" in options) || !options.piece) {
    throw new ValidationError(
      `Missing required option: ${CELL_FLAG}.`,
      { exitCode: 1 },
    );
  }
  const config = options as PieceConfig;
  // A slug's path is not refused here: a slug may name a collection, whose
  // member the path selects, and only resolution can tell. What the walk
  // leaves is refused there, in these words.
  if (
    config.piecePath?.length && !parseOptions?.acceptsPath &&
    !isSlugAddress(config.piece)
  ) {
    throw new ValidationError(pieceIdOnlyPathRefusal(config.piecePath), {
      exitCode: 1,
    });
  }
  if (config.pieceInput && !parseOptions?.acceptsArgument) {
    throw new ValidationError(
      `The target selects the arguments cell ("#argument") but this ` +
        `command does not take "--input".`,
      { exitCode: 1 },
    );
  }
  return config;
}

/**
 * Decide what a read or write command's positionals name: an address, a
 * path, or nothing.
 *
 * The deciding grammar: a positional address is written in the reference
 * form, which begins with `/` ({@link isReference}), and a relative cell path
 * never does. The bare id, slug, and scoped spellings stay on the flag, where
 * no path competes for the position — a bare slug and a path's first segment
 * are indistinguishable, which is why a slug reaches this position rooted.
 *
 * A caller naming the target twice — the flag beside a positional address —
 * is refused rather than resolved, the same rule an explicitly written
 * `--space` beside `--url` follows. A space that arrived from `CF_SPACE` is
 * not a second naming and does not refuse; `--url` supplies the space itself.
 * So is a second positional behind a path refused: only an address earns a
 * path after it.
 */
export function readTargetPositionals(
  options: { cell?: string },
  first?: string,
  second?: string,
): { address?: string; pathString?: string } {
  if (first === undefined) return {};
  if (isReference(first)) {
    if (options.cell) {
      throw new ValidationError(
        `${CELL_FLAG} cannot be provided when the address is positional.`,
        { exitCode: 1 },
      );
    }
    return {
      address: first,
      ...(second !== undefined && { pathString: second }),
    };
  }
  if (second !== undefined) {
    throw new ValidationError(
      `Unexpected argument "${second}": a second positional belongs after ` +
        `an address (/of:fid1:...), and "${first}" is a path.`,
      { exitCode: 1 },
    );
  }
  return { pathString: first };
}

/**
 * `cf piece call`'s positional intake: when the first positional is a reference it
 * replaces the flag, and the callable name follows it.
 *
 * The `/`-leading grammar decides, as in {@link readTargetPositionals}, but
 * what it decides against differs and so the tie-break does too. There the
 * other reading is a cell path, which never begins with `/`, so a rooted
 * positional can only be a target and the flag beside it is a target named
 * twice. Here the other reading is a callable name, and nothing reserves the
 * shape of one — a verb may be named `/archive`. So the flag disambiguates
 * rather than collides: written, it names the target and the positional is
 * the callable, which is the only spelling that reaches a verb whose name
 * begins with `/`.
 */
export function readCallTarget(
  options: { cell?: string },
  callableName: string,
  tail: string[],
): { cell?: string; callableName: string; tail: string[] } {
  if (options.cell || !isReference(callableName)) {
    return { callableName, tail };
  }
  const [nextCallable, ...rest] = tail;
  if (nextCallable === undefined) {
    throw new ValidationError(
      `Missing argument "callable": the positional address ` +
        `"${callableName}" replaces ${CELL_FLAG}, and the callable name ` +
        `follows it.`,
      { exitCode: 1 },
    );
  }
  return { cell: callableName, callableName: nextCallable, tail: rest };
}

/**
 * Was the space written on the command line? `explicit` answers for a caller
 * driving {@link parseSpaceOptions} directly; otherwise the process arguments
 * do, which is where the distinction actually lives once cliffy has merged the
 * environment into the option.
 */
export function spaceWasWritten(
  explicit?: boolean,
  argv: readonly string[] = Deno.args,
): boolean {
  if (explicit !== undefined) return explicit;
  // Only the command's own section counts. `--` hands everything after it to
  // a callable, where `--space` is that verb's argument and says nothing
  // about which space the command targets.
  const end = argv.indexOf("--");
  const own = end === -1 ? argv : argv.slice(0, end);
  return own.some((arg) =>
    arg === "--space" || arg === "-s" || arg.startsWith("--space=")
  );
}

// With args and env vars shadowing each other, and multiple
// ways of defining service components, we cannot make the options
// "required" with cliffy. Ensure that all required values are
// available after parsing both args and env vars.
//
// The space can arrive four ways: `--url` carries it, `--space` names it,
// `CF_SPACE` supplies it when the flag is absent, and a reference may carry it
// as a `//<space>/` prefix. Only a written `--space` refuses `--url`; an
// ambient one yields to the space the URL carries. A reference's space fills an
// absent `--space`; a present one must agree — checked at parse time when the
// two are written the same way, and at session open through
// `validateEmbeddedSpaces` when only a derivation can compare them. The cell
// arrives through the flag (or the positional address it carries) or inside
// the `--url`: a URL that names a piece excludes the flag, and a piece-less URL
// composes with it.
export function parseSpaceOptions(
  input: PieceCLIOptions,
): SpaceConfig {
  // The refusal is about two explicit spellings of one target, not about an
  // ambient default a more specific spelling overrides: a caller who exports
  // `CF_SPACE` for a session must still be able to paste a URL. `--url`
  // supplies the space itself below, so the ambient value is replaced rather
  // than reconciled.
  //
  // Cliffy merges an environment value into the option and keeps no record of
  // which it was, so provenance is read off the command line. Comparing the
  // value against `CF_SPACE` instead would call an explicit `--space` ambient
  // whenever it happened to name the same space, which is the one case where
  // a caller stated the target twice and deserves the refusal.
  if (input.url && input.space && spaceWasWritten(input.explicitSpace)) {
    throw new ValidationError(
      `"--space" cannot be provided when using "--url".`,
      { exitCode: 1 },
    );
  }

  if (!input.identity) {
    throw new ValidationError(
      `Missing required option: "--identity", or "CF_IDENTITY".`,
      { exitCode: 1 },
    );
  }

  const output: Partial<PieceConfig> = {
    identity: absPath(input.identity),
  };
  if (input.json) output.jsonOutput = true;
  if (input.delegations !== undefined) {
    output.delegations = (typeof input.delegations === "string"
      ? [input.delegations]
      : input.delegations).map((path) =>
        absPath(path)
      );
  }

  // The space the reference below is checked against: `--space`, or the space
  // a `--url` carries.
  let targetSpace = input.space;
  // The reference the command targets, from whichever spelling wrote one.
  let cell = input.cell;

  if (input.url) {
    const decomposed = decomposeUrl(input.url);
    output.apiUrl = decomposed.apiUrl;
    output.space = decomposed.space;
    targetSpace = decomposed.space;
    if (decomposed.reference !== undefined) {
      // Two targets named at once is refused rather than resolved, the same
      // rule "--space" beside "--url" follows: silently preferring either one
      // is how a caller reads a target they did not name. The flag may carry
      // a positional address, so the message names that spelling too.
      if (input.cell) {
        throw new ValidationError(
          `A cell reference (${CELL_FLAG} or a positional address) cannot ` +
            `be provided when the "--url" names a piece.`,
          { exitCode: 1 },
        );
      }
      cell = decomposed.reference;
    }
    // A piece-less URL supplies the host and space; the cell may still
    // arrive through the flag (or the positional address it carries).
  }

  if (cell) {
    // Do not validate here -- the target is only
    // required via `parsePieceOptions`
    const llmRef = normalizeLLMFriendlyRef(cell, {
      space: targetSpace,
    });
    if (llmRef) {
      output.piece = llmRef.pieceId;
      if (llmRef.scope) output.pieceScope = llmRef.scope;
      if (llmRef.path.length > 0) output.piecePath = llmRef.path;
      if (llmRef.input) output.pieceInput = true;
      if (llmRef.embeddedSpace) {
        output.embeddedSpaces = [llmRef.embeddedSpace];
        if (!targetSpace) output.space = llmRef.embeddedSpace;
      }
    } else {
      // A bare id and a slug designate the piece a reference designates, so
      // the suffix means the same on them. It comes off first: left on, it
      // sits inside the id and surfaces as an unknown piece.
      const bare = splitArgumentSuffix(cell);
      if (bare.input) output.pieceInput = true;
      const parsedPiece = parseScopedId(bare.target);
      output.piece = parsedPiece.id;
      if (parsedPiece.scope) output.pieceScope = parsedPiece.scope;
    }
  }

  if (input.url) return output as PieceConfig;

  if (!input.apiUrl) {
    throw new ValidationError(
      `Missing required option: "--api-url", or "CF_API_URL".`,
      { exitCode: 1 },
    );
  }
  if (input.space) output.space = input.space;
  if (!output.space) {
    throw new ValidationError(
      `Missing required option: "--space".`,
      { exitCode: 1 },
    );
  }

  output.apiUrl = normalizeApiUrl(input.apiUrl);
  return output as PieceConfig;
}

/**
 * Fold the space DID embedded in a parsed link reference into the command's
 * config, for the deferred check `loadPieces` runs once the session has
 * resolved the target space to a DID.
 */
function collectEmbeddedSpace(
  config: SpaceConfig,
  ref: { embeddedSpace?: string },
): void {
  if (ref.embeddedSpace === undefined) return;
  config.embeddedSpaces = [
    ...(config.embeddedSpaces ?? []),
    ref.embeddedSpace,
  ];
}

/** Resolves a positional reference against the command's selected cell. */
function resolvePiecePath(
  config: PieceConfig,
  pathString?: string,
): { pieceConfig: PieceConfig; pathSegments: (string | number)[] } {
  if (pathString?.startsWith("/")) {
    throw new ValidationError(
      "A positional reference must be piece-relative; use the target positional or `--cell` for a rooted reference.",
      { exitCode: 1 },
    );
  }
  let parsed;
  try {
    parsed = parseCellReference(pathString || ".", {
      space: config.space,
      id: config.piece,
      member: config.pieceInput ? "argument" : "result",
      scope: config.pieceScope ?? "space",
      path: config.piecePath?.map(String) ?? [],
    });
  } catch (error) {
    throw new ValidationError(
      describeFailure(error),
      { exitCode: 1 },
    );
  }
  const pieceConfig = { ...config };
  if (parsed.scope !== (config.pieceScope ?? "space")) {
    pieceConfig.pieceScope = parsed.scope;
  }
  if ((parsed.member === "argument") !== !!config.pieceInput) {
    pieceConfig.pieceInput = parsed.member === "argument";
  }
  return {
    pieceConfig,
    pathSegments: parsed.path.map(linkPathSegmentToCellPathSegment),
  };
}

/** Returns the path resolved from a positional reference against the selected cell. */
export function mergePiecePath(
  pieceConfig: PieceConfig,
  pathString?: string,
): (string | number)[] {
  return resolvePiecePath(pieceConfig, pathString).pathSegments;
}

export function parseLink(
  ref: string,
  options?: { allowWellKnown?: boolean; space?: string },
): {
  pieceId: string;
  scope?: CellScope;
  path?: (string | number)[];
  embeddedSpace?: string;
} {
  const llmRef = normalizeLLMFriendlyRef(ref, { space: options?.space });
  if (llmRef) {
    if (llmRef.input) {
      throw new ValidationError(
        `The "#argument" suffix does not apply to a link endpoint.`,
        { exitCode: 1 },
      );
    }
    return {
      pieceId: llmRef.pieceId,
      ...(llmRef.scope && { scope: llmRef.scope }),
      ...(llmRef.embeddedSpace && { embeddedSpace: llmRef.embeddedSpace }),
      ...(llmRef.path.length > 0 && { path: llmRef.path }),
    };
  }

  const bare = splitArgumentSuffix(ref);
  if (bare.input) {
    throw new ValidationError(
      `The "#argument" suffix does not apply to a link endpoint.`,
      { exitCode: 1 },
    );
  }
  ref = bare.target;

  const parts = ref.split("/");

  const parsedPiece = parseScopedId(parts[0]);
  const pieceId = parsedPiece.id;

  if (parts.length === 1) {
    // If this is a well-known ID (no path) and allowWellKnown is not explicitly true,
    // we might want to handle it differently in the future
    return { pieceId, ...(parsedPiece.scope && { scope: parsedPiece.scope }) };
  }

  const path = parseCellPath(parts.slice(1).join("/"));
  return {
    pieceId,
    ...(parsedPiece.scope && { scope: parsedPiece.scope }),
    path,
  };
}

/** A URL segment with its percent-encoding removed. */
function decodeUrlSegment(segment: string): string {
  try {
    return decodeURIComponent(segment);
  } catch {
    throw new ValidationError(
      `"--url" segment "${segment}" is not valid percent-encoding.`,
      { exitCode: 1 },
    );
  }
}

/**
 * A URL path segment as the cell key it stands for.
 *
 * Two encodings sit on one segment and both have to come off. A URL escapes
 * with percent-encoding; a path within a cell is a JSON Pointer, which
 * `createLLMFriendlyLink` writes and which escapes `/` as `~1` and `~` as
 * `~0` — so a key holding either arrives doubly escaped, and a segment taken
 * verbatim names a key nothing has. This is the reading `parseFabricUrl`
 * already gives a page URL of this shape.
 */
function decodeUrlPathSegment(segment: string): string {
  return decodeUrlSegment(segment)
    .replace(/~1/g, "/")
    .replace(/~0/g, "~");
}

/**
 * Take a `--url` apart into the two things it carries: the transport it
 * names, and the reference it carries.
 *
 * A browser URL puts a host in front of a target, which conflates the two —
 * the same space and piece are the same space and piece whichever host serves
 * them, and `--api-url` is what names the host. So `--url` is a convenience
 * for pasting rather than a spelling of its own: what it means is an
 * `--api-url` and a reference, and both are read on from here exactly as if
 * they had been written.
 *
 * `reference` is absent for a URL naming only a space, which names no cell.
 * Segments past the piece are its path, which is the reading
 * `parseFabricUrl` already gives a page URL of this shape.
 */
function decomposeUrl(
  input: string,
): { apiUrl: string; space: string; reference?: string } {
  let url;
  try {
    url = new URL(input);
  } catch (_) {
    throw new ValidationError(
      `"--url" "${input}" is not a URL.`,
      { exitCode: 1 },
    );
  }
  const apiUrl = `${url.protocol}//${url.host}`;
  const segments = pagePathSegments(url.pathname);
  // The space is read as the shell reads it, and a segment that cannot be
  // read is refused by `decodeUrlSegment`, which says why.
  const space = segments[0] === undefined
    ? undefined
    : readSpaceSegment(segments[0]) ?? decodeUrlSegment(segments[0]);
  if (!space) {
    throw new ValidationError(
      `"--url" does not contain a space.`,
      { exitCode: 1 },
    );
  }
  if (segments.length === 1) return { apiUrl, space };
  // The space and the piece are words, not paths, so only percent-encoding
  // sits on them; everything after the piece is a cell path and carries the
  // JSON Pointer escaping too.
  const piece = decodeUrlSegment(segments[1]);
  const path = segments.slice(2).map(decodeUrlPathSegment);
  // A hash in the piece would select a document member. Path hashes are data.
  const holdsHash = [space, piece].find((part) => part.includes("#"));
  if (holdsHash !== undefined) {
    throw new ValidationError(
      `The "--url" names "${holdsHash}", and "#" selects a piece member, so it ` +
        `cannot ride one. Write the path as an argument instead.`,
      { exitCode: 1 },
    );
  }
  let reference: string;
  try {
    reference = renderCellReference({
      ...parseCellReference(`/${encodeJsonPointer([piece])}`),
      space,
      path,
    });
  } catch (error) {
    throw new ValidationError(
      describeFailure(error),
      { exitCode: 1 },
    );
  }
  return { apiUrl, space, reference };
}

/**
 * Reads the whole of `input`, standard input by default, as the JSON value a
 * piece takes as input.
 */
export async function drainStdin(
  input: ReadableStream<Uint8Array> = Deno.stdin.readable,
): Promise<object> {
  let out = "";
  for await (const chunk of input) {
    out += decode(chunk);
  }
  try {
    return JSON.parse(out);
  } catch (_e) {
    throw new Error(`Could not parse STDIN as JSON: "${out}".`);
  }
}
