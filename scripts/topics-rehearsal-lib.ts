/**
 * Shared plumbing for the Topics content export/restore pair
 * (`topics-export.ts`, `topics-restore.ts`) — the field vocabulary and the
 * pure functions both sides agree on, plus the `cf` helpers below.
 *
 * The two halves reach their space differently, because they are asking
 * different questions. A restore writes to a LIVE server, which only the CLI
 * can address, so it shells out to `cf` and tracks that contract — the surface
 * the rehearsal runbook already teaches. An export reads an offline snapshot
 * thousands of entities deep, where a subprocess per read costs a `deno task`
 * resolution and a fresh open of a multi-gigabyte database each time, so it
 * opens the store once through `@commonfabric/state-inspector` and uses none
 * of the `cf` helpers here.
 *
 * Because both sides import this file, it carries the narrower side's
 * permissions: nothing here may reach the store reader, whose barrel costs
 * every importer `--allow-ffi` at module load and would make the restore's
 * shebang a lie. That half lives in `topics-snapshot-lib.ts`, which only the
 * export imports, and the test file holds a check that it stayed there.
 */

import { basename } from "@std/path";

import { isDID } from "@commonfabric/identity/did";
import {
  isObjectNotArray,
  isObjectOrArray,
} from "@commonfabric/js-values/types";
import { backtickQuote } from "@commonfabric/text/markdown";

export const repoRoot = new URL("..", import.meta.url);

/** Run `cf` from the repository root and return stdout; throw on failure. */
export async function cf(args: string[]): Promise<string> {
  const command = new Deno.Command("deno", {
    args: ["task", "--quiet", "cf", ...args],
    cwd: repoRoot,
    stdout: "piped",
    stderr: "piped",
  });
  const { code, stdout, stderr } = await command.output();
  const out = new TextDecoder().decode(stdout);
  if (code !== 0) {
    const err = new TextDecoder().decode(stderr);
    throw new Error(
      `cf ${args.join(" ")} exited ${code}\n${err.trim() || out.trim()}`,
    );
  }
  return out;
}

/** Run `cf` and parse its stdout as JSON. */
export async function cfJson<T>(args: string[]): Promise<T> {
  const out = await cf(args);
  try {
    return JSON.parse(out) as T;
  } catch {
    throw new Error(
      `cf ${args.join(" ")} did not return JSON:\n${out.slice(0, 500)}`,
    );
  }
}

/** Run `cf piece apply` with a JSON input document on stdin. Apply REPLACES
 * the piece's whole input document (measured in the restore drill — a
 * partial document zeroes every field it omits), so callers pass the
 * complete document, never a fragment. */
export async function cfApply(
  addr: string[],
  inputDoc: Record<string, unknown>,
): Promise<void> {
  const command = new Deno.Command("deno", {
    args: ["task", "--quiet", "cf", "piece", "apply", "-q", ...addr],
    cwd: repoRoot,
    stdin: "piped",
    stdout: "piped",
    stderr: "piped",
  });
  const child = command.spawn();
  const writer = child.stdin.getWriter();
  await writer.write(new TextEncoder().encode(JSON.stringify(inputDoc)));
  await writer.close();
  const { code, stderr } = await child.output();
  if (code !== 0) {
    const err = new TextDecoder().decode(stderr);
    throw new Error(
      `cf piece apply ${addr.join(" ")} exited ${code}\n${err.trim()}`,
    );
  }
}

/**
 * Whether a `cf` failure says the path is not in the document, as opposed to
 * a read that never landed.
 *
 * The restore reads absence as "the current schema retired this field" and
 * forgives it, so absence has to mean absence. An unreachable server, a
 * refused space, or a `cf` that printed something other than JSON also fail
 * the read, and reading those as retirement would forgive every field at once
 * and report a clean restore over a write nobody checked — a worse lie than
 * the false alarm the retirement rule exists to remove.
 *
 * The runtime spells a missing property one way (`resolveCellPath` in
 * `runtime/runner/src/piece-helpers.ts`, which keeps the distinction between
 * an absent field and a schema-valid `undefined` one), and the CLI already
 * keys on that phrasing to report it as a data error rather than a usage
 * failure (`isPieceGetDataError`). Wording the runtime changes fails this
 * test, which fails the restore loudly — the safe direction of the two.
 */
export function isAbsentPathError(error: unknown): boolean {
  return error instanceof Error &&
    /Cannot access path "[^"]*" - property "[^"]*" not found/.test(
      error.message,
    );
}

/** Whether `value` is a stored link, as a whole-document read prints one. */
export function isStoredLink(value: unknown): boolean {
  return isObjectNotArray(value) && isObjectNotArray(value["/"]) &&
    Object.keys(value["/"]).some((key) => key.startsWith("link@"));
}

/**
 * The top-level fields of a piece's input document that hold a link, read
 * with `cf cell get --input` and the address arguments `addr`
 * (`--piece`, `--space`, `--api-url`).
 *
 * The document is read whole because that is the read that shows a link as
 * stored. A read of the field itself follows the link, and `--select
 * <field>@` answers with the field's own address whether it holds a link or
 * nothing at all, so neither can tell a bound field from an absent one.
 */
export async function linkedInputFields(
  addr: readonly string[],
): Promise<Set<string>> {
  const doc = await cfJson<unknown>([
    "cell",
    "get",
    "-q",
    ...addr,
    "--input",
  ]);
  const linked = new Set<string>();
  if (!isObjectNotArray(doc)) return linked;
  for (const [field, value] of Object.entries(doc)) {
    if (isStoredLink(value)) linked.add(field);
  }
  return linked;
}

/**
 * The path {@link retiredKeys} reports when the live read does not surface the
 * compared value AT ALL, rather than a key inside it — the root node, spelled
 * as {@link findLink} spells it.
 *
 * A migration that retires a whole top-level field leaves no key inside a
 * record to name, so absence has to be sayable about the value itself. It is
 * read as the whole value only at the root, where no key path reaches — save
 * for a top-level key spelled `$` itself, which the runtime's sigil
 * vocabulary (`$link`, `$UI`) never produces and `findLink` refuses anyway.
 */
export const WHOLE_VALUE = "$";

/**
 * Keys the export carries that the live read does not surface at all.
 *
 * A restore across a migration writes content recorded under the OLD pattern
 * and reads it back through the NEW one, so a field the new schema retired
 * comes back absent however faithfully it was written. Comparing the two
 * whole then reports every comment-bearing topic as damaged, which trains an
 * operator to ignore the one signal that matters during an incident.
 *
 * Absence is the discriminator, and it is a sound one: a field the schema
 * still declares reads back present — as its value, its default, or null —
 * even when the data behind it was lost, so real loss shows up as a
 * DIFFERENCE rather than as a gap. Only a field the schema no longer declares
 * disappears entirely.
 *
 * A retired field that was a scalar or an object disappears the same way, but
 * with no surviving record to be missing from: the whole compared value is
 * gone. That is {@link WHOLE_VALUE}, and it is the only place `undefined` is
 * read as absence — a live read that landed carries `null` for a declared but
 * empty field, and the caller is responsible for not handing a read that
 * never landed to this function at all.
 */
export function retiredKeys(
  expected: unknown,
  actual: unknown,
  path = "",
): string[] {
  if (path === "" && actual === undefined) {
    return expected === undefined ? [] : [WHOLE_VALUE];
  }
  if (Array.isArray(expected) && Array.isArray(actual)) {
    const out: string[] = [];
    for (let i = 0; i < Math.min(expected.length, actual.length); i++) {
      for (const retired of retiredKeys(expected[i], actual[i], `${path}[]`)) {
        out.push(retired);
      }
    }
    return [...new Set(out)];
  }
  if (!isPlainRecord(expected) || !isPlainRecord(actual)) return [];
  const out: string[] = [];
  for (const [key, value] of Object.entries(expected)) {
    const where = path === "" ? key : `${path}.${key}`;
    if (!(key in actual)) {
      out.push(where);
    } else {
      for (const retired of retiredKeys(value, actual[key], where)) {
        out.push(retired);
      }
    }
  }
  return [...new Set(out)];
}

/** `expected` with every path in `retired` removed, for comparison. A retired
 * {@link WHOLE_VALUE} removes the value itself, which is `undefined` — what
 * {@link deepEqual} already treats as equal to an absent live read. */
export function withoutKeys(
  expected: unknown,
  retired: ReadonlySet<string>,
  path = "",
): unknown {
  if (path === "" && retired.has(WHOLE_VALUE)) return undefined;
  if (Array.isArray(expected)) {
    return expected.map((v) => withoutKeys(v, retired, `${path}[]`));
  }
  if (!isPlainRecord(expected)) return expected;
  const out: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(expected)) {
    const where = path === "" ? key : `${path}.${key}`;
    if (retired.has(where)) continue;
    out[key] = withoutKeys(value, retired, where);
  }
  return out;
}

const isPlainRecord = (v: unknown): v is Record<string, unknown> =>
  isObjectNotArray(v);

/** The authored scalar fields of a topic's argument document. Everything a
 * restore may write and nothing else: `myName` is per-user state and
 * `mentionable` is a structural link into the board, so neither is content. */
export const SCALAR_CONTENT_FIELDS = [
  "title",
  "body",
  "createdAt",
  "createdBy",
  "createdByName",
  "bodyUpdatedAt",
  "bodyUpdatedBy",
] as const;

/** The authored array fields whose elements the store keeps as links to
 * their own entities, so an export must resolve each element. */
export const LINKED_ARRAY_FIELDS = ["comments", "links"] as const;

export type TopicContent =
  & {
    [K in (typeof SCALAR_CONTENT_FIELDS)[number]]?: unknown;
  }
  & { comments: unknown[]; links: unknown[] };

export interface TopicExportRow {
  fid: string;
  patternIdentity: string;
  argumentId: string;
  content: TopicContent;

  /** The argument document exactly as stored, links unresolved — the
   * forensic copy. Restore consumes `content`, never this. */
  rawArgument: unknown;

  /** The fields inside `content`'s records that held a link to another
   * record's value and are recorded as that value, such as
   * `comments[1].author`. Absent when there were none. */
  aliased?: string[];
}

export interface TopicsExport {
  version: 1;
  exportedAt: string;
  snapshot: string;

  /**
   * The space the snapshot is of, as {@link snapshotSpace} decided it. The
   * export follows a link that names a space only into this one, so an export
   * where this is `null` followed no redirect whose link names a space, and
   * {@link exportedRedirects} refuses it.
   */
  spaceDid: string | null;
  board: {
    fid: string;
    patternIdentity: string;
    argumentId: string;

    /** Stored membership links of the board's `topics` array, in order —
     * evidence of membership and order, never a restore payload. */
    topicsLinks: unknown[];

    /**
     * The board's `names` map: each number to the stored link of the topic
     * it names. Empty for a board whose input holds none.
     */
    names: Record<string, unknown>;

    /**
     * The handle document of the board's indexed collection, for a board
     * that holds its topics in one. Each topic `addTopic` created links it
     * from its `board` input, so the topics whose raw argument links this
     * document are the board's.
     */
    collection?: string;
  } | null;
  topics: TopicExportRow[];

  /**
   * Each document a topic's `mentioned` entry or `references` destination
   * links that is not a topic and redirects to one, to that topic. A redirect
   * is a document whose whole value is one link, such as the document whose
   * address `addTopic` returns; a chain of them is recorded under its first
   * document, to the topic at its end. Absent when no entry links one.
   */
  redirects?: Record<string, string>;

  /**
   * The `mentioned` entries and `references` destinations whose links the
   * export could not follow to an end. Absent when every one was followed.
   */
  unfollowed?: UnfollowedLink[];

  /** Every piece in the snapshot, so "did I select the right ones?" is
   * answerable from the export alone. */
  manifest: { fid: string; patternIdentity: string; resultKeys: string[] }[];
}

/**
 * The link-valued argument fields a restore re-establishes with
 * `cf piece link` rather than writing as data, mapped to the board path each
 * one points at. A document write cannot carry a `$link`, so these are routed
 * aside and re-linked after the apply.
 *
 * Not every one is re-linked. A {@link RETIRABLE_LINK_FIELDS} entry is retired
 * for a target that does not declare it. Where the caller says which paths the
 * board publishes (`publishedSources`), a field whose board path is not among
 * them is decided before the apply rather than by a refused relink after it:
 * a retirable one is left out and reported, and any other is refused.
 * `buildRestoreDocument` makes each of these decisions.
 *
 * Each field and the board path it links to:
 *
 * - `mentionable` to `mentionable`, the board's mention universe: display
 *   rows with stable strings and unread member references, matching the
 *   wiring the board supplies when it creates a topic.
 * - `board` to `board`, the board's collection of topics, which a topic asks
 *   for the topics that mention it.
 * - `boardCrossrefs` to `crossrefs`, the reference graph a topic read its
 *   backlinks from before the board held a collection.
 * - `boardCrossrefIndex` to `crossrefIndex`, that graph's rows grouped by
 *   topic number.
 * - `boardNames` to `namesTable`, the board's names table.
 *
 * Adding a wiring input to the topic pattern means adding it here. Leaving it
 * out is not silent: `buildRestoreDocument` throws on any link-valued field it
 * does not recognize, because writing one as data would corrupt it and
 * dropping it would destroy it. The restore drill
 * (`runtime/cli/integration/topics-restore-drill.sh`) is what turns that
 * throw into a failing check rather than a surprise mid-incident.
 *
 * A field stays here after the pattern stops declaring it, because whether it
 * is live is a fact about the TARGET rather than about the field's name — see
 * {@link RETIRABLE_LINK_FIELDS}.
 */
export const STRUCTURAL_LINK_SOURCES: Record<string, string> = {
  mentionable: "mentionable",
  board: "board",
  boardCrossrefs: "crossrefs",
  boardCrossrefIndex: "crossrefIndex",
  boardNames: "namesTable",
};

export const STRUCTURAL_LINK_FIELDS = Object.keys(STRUCTURAL_LINK_SOURCES);

/**
 * Link-valued fields declared by some generations of the topic pattern and not
 * others, which a restore retires for a target that does not declare them and
 * re-establishes for one that does.
 *
 * The condition is the point. A restore runs against targets of two vintages
 * at once during a migration: one whose pattern still declares the field and
 * holds a live link there, and one already moved to a pattern without it.
 * Retiring by name alone deletes the first kind's working link — the apply
 * replaces the whole document, so a field left out of both lists is simply
 * gone — while re-linking the second kind's sends `cf piece link` at a path
 * its pattern does not have, which refuses after the apply has landed. So the
 * caller says which fields the target declares and this decides per target;
 * `buildRestoreDocument`'s `declaredLinks` is that answer.
 *
 * `myName` predates the agentName attribution and no pattern declares it.
 * `boardNames` named the board's table a topic read its number from, before a
 * topic stored its own. `boardCrossrefs` is declared by the generations that
 * read their backlinks out of the board's reference graph, and
 * `boardCrossrefIndex` by those among them that look their row up by number;
 * a topic that asks the board's collection declares neither. `board` is
 * declared by the generations that ask the board's collection, and by none
 * before them.
 */
export const RETIRABLE_LINK_FIELDS = [
  "myName",
  "boardNames",
  "boardCrossrefs",
  "boardCrossrefIndex",
  "board",
] as const;

/**
 * Fields a restore carries forward from the LIVE piece rather than from the
 * export, when the export does not name them.
 *
 * `cf piece apply` replaces the whole document, so a field the export cannot
 * describe is removed by a restore that says nothing about it. For content
 * that is the intent — the export is the state being restored to. For a value
 * the piece owns permanently it is destruction: the export predates the field,
 * and no later run puts the value back.
 *
 * One today: `shortName`, the number the topic's board allocated. A number is
 * permanent and never reused, so the live value is the only right one, and a
 * restore that cleared it would leave the board listing the topic under no
 * number.
 */
export const PRESERVED_FIELDS = ["shortName"] as const;

/**
 * The {@link RETIRABLE_LINK_FIELDS} the TARGET declares —
 * `buildRestoreDocument`'s `declaredLinks`, decided by asking the target
 * rather than by the field's name or the export's vintage.
 *
 * Every retirable field is asked about, which is why the export is not a
 * parameter here. What the export carries bounds neither side of the
 * question: the apply replaces the whole document, so a field the export
 * never mentioned is gone from the target just as surely as one it mentioned
 * and neither list named. A restore runs against targets of two vintages at
 * once, and the export can be the newer of the two as easily as the older.
 *
 * `read` is a targeted read of the target's durable input at one field,
 * answering `undefined` where the read does not land. Anything else means the
 * target declares the path: a declared input carrying a default answers with
 * that default even when nothing is bound there — Topics' `boardNames` reads
 * `[]` for an unbound topic, which the 2026-09-05 clone rehearsal measured —
 * while a path the current pattern does not declare is refused outright.
 *
 * THE EXPORT'S OWN VINTAGE CANNOT DECIDE THIS, and neither can the pattern
 * identity matching. A topic migrated past an input keeps the stored link in
 * its raw argument document, unreachable through the new projection
 * (`runtime/cli/test/piece-link-input-visibility.test.ts`), and an export
 * taken from it afterwards therefore holds a link at a path its own source
 * does not declare, with the identity matching. Reasoning from identity to
 * "declared" sends the restore to `cf piece link` against that path, which
 * refuses — after the content write has landed.
 *
 * The bound on the probe: a declared input that carries NO default and holds
 * nothing reads the same as an undeclared one, so it is reported here as
 * undeclared and retired. That direction is the safe one and costs nothing —
 * the target holds no value at such a path, so retiring it removes nothing —
 * and the run names every field it retired. The other direction ends the
 * restore with the document already replaced.
 */
export async function declaredRetirableLinks(
  read: (field: string) => Promise<unknown>,
): Promise<string[]> {
  const declared: string[] = [];
  for (const field of RETIRABLE_LINK_FIELDS) {
    if (await read(field) !== undefined) declared.push(field);
  }
  return declared;
}

/**
 * The board paths among the {@link STRUCTURAL_LINK_SOURCES} that the board
 * publishes — `buildRestoreDocument`'s `publishedSources`, decided by asking
 * the board.
 *
 * The relink after the apply is `cf piece link <board>/<source>`, which
 * refuses a source path the board's result does not hold. The apply replaces
 * the whole document first, so a refusal there leaves the topic with its
 * content restored and its wiring gone, and every relink after the refused
 * one never runs. A topic and its board are updated separately, and either can
 * be the newer for a while, so a topic can declare an input its board does not
 * yet, or no longer, publish. Asking the board before the apply moves that
 * refusal ahead of it.
 *
 * `read` is a read of the board's result at one path, answering `undefined`
 * where the result holds no such key, which is the check `cf piece link` makes
 * of its source path.
 * Each distinct source is asked once, in table order. The answer can go stale
 * if the board changes between this probe and the relink, and the relink then
 * refuses as it would without the probe.
 */
export async function publishedBoardSources(
  read: (source: string) => Promise<unknown>,
): Promise<string[]> {
  const published: string[] = [];
  for (const source of new Set(Object.values(STRUCTURAL_LINK_SOURCES))) {
    if (await read(source) !== undefined) published.push(source);
  }
  return published;
}

/** What the target's current pattern declares and currently holds. */
export interface RestoreTarget {
  /**
   * The link-valued fields the target's CURRENT pattern declares. A
   * {@link RETIRABLE_LINK_FIELDS} entry named here is re-established; one not
   * named here is left retired. Omitted, every retirable field is retired,
   * which is the answer for a target already migrated past all of them.
   */
  declaredLinks?: readonly string[];

  /**
   * The target's live values at {@link PRESERVED_FIELDS}, for carrying
   * forward. A field absent here is one the target holds no value at.
   */
  preserved?: Record<string, unknown>;

  /**
   * The board paths the target's board publishes, from
   * {@link publishedBoardSources}. A link field whose board path is missing
   * from this list cannot be relinked: a {@link RETIRABLE_LINK_FIELDS} entry is
   * left out and reported in `unpublished`, and any other link field is
   * refused before the apply. Omitted, the board is not asked about and every
   * path is taken to exist.
   */
  publishedSources?: readonly string[];
}

export interface RestoreDocument {
  /** The complete input document a restore applies. */
  doc: Record<string, unknown>;

  /** Link fields present in the raw argument that the caller re-links. */
  structural: string[];

  /** Retirable link fields the target no longer declares, left retired. */
  legacy: string[];

  /**
   * Retirable link fields the target declares and its board publishes no
   * path for, left out of the document and not relinked. The target reads
   * the input's declared default until a later restore or link binds it.
   */
  unpublished: string[];

  /** Preserved fields taken from the live piece because the export names
   * none, which a whole-document apply would otherwise remove. */
  carried: string[];
}

/**
 * The document a restore writes, built from the export's raw argument rather
 * than from a fixed field list: `cf piece apply` replaces the whole document,
 * so a field a list failed to name would be zeroed by the restore — a schema
 * that has since grown a field must not lose it to an older script. Every
 * plain-valued field is carried verbatim; the linked arrays take their
 * resolved values; the known link fields are reported for the caller to
 * handle; and an unrecognized link-valued field throws, because writing it as
 * data would corrupt it and dropping it would destroy it.
 *
 * `target` is what the same whole-document apply costs when the export and the
 * target are of different vintages, which it takes in both directions. A
 * retirable link field is re-established or left retired according to what the
 * target declares rather than its name — including one the export never named,
 * which the walk over the export cannot reach and the apply would therefore
 * erase; it is relinked from the board's path, or refused before the apply
 * where no board path re-establishes it. A {@link PRESERVED_FIELDS} value the
 * target holds and the export does not name is carried forward instead of
 * being written away. An export that names such a field with a different value
 * is refused: the fields are permanent, so two values mean the export and the
 * target are not the same piece, and guessing between them is not this
 * script's to do.
 *
 * Where `target.publishedSources` is given, a link field the target would
 * relink from a board path the board does not publish is decided here rather
 * than by a refused relink after the apply: a retirable one goes to
 * `unpublished`, any other throws. Every such decision is made before the
 * document is returned, so the order of fields in the raw argument does not
 * decide which links survive.
 */
export function buildRestoreDocument(
  rawArgument: Record<string, unknown>,
  resolved: { comments: unknown[]; links: unknown[] },
  target: RestoreTarget = {},
): RestoreDocument {
  const declared = target.declaredLinks ?? [];
  const doc: Record<string, unknown> = {};
  const structural: string[] = [];
  const legacy: string[] = [];
  const unpublished: string[] = [];
  const carried: string[] = [];
  const relink = (field: string, retirable: boolean) => {
    const source = STRUCTURAL_LINK_SOURCES[field];
    const published = target.publishedSources;
    if (published === undefined || published.includes(source)) {
      structural.push(field);
    } else if (retirable) {
      unpublished.push(field);
    } else {
      throw new Error(
        `${field} links to the board's ${source}, and the board publishes no ` +
          `${source}; applying this document would destroy a link nothing ` +
          "can put back",
      );
    }
  };
  for (const [field, value] of Object.entries(rawArgument)) {
    if (value === undefined) continue;
    const retirable = (RETIRABLE_LINK_FIELDS as readonly string[])
      .includes(field);
    if ((LINKED_ARRAY_FIELDS as readonly string[]).includes(field)) {
      doc[field] = resolved[field as (typeof LINKED_ARRAY_FIELDS)[number]];
    } else if (retirable && !declared.includes(field)) {
      // The target's pattern does not declare it, so there is nothing to
      // re-link to and the apply leaving it out is the whole retirement.
      legacy.push(field);
    } else if (
      (STRUCTURAL_LINK_FIELDS as readonly string[]).includes(field)
    ) {
      relink(field, retirable);
    } else if (retirable) {
      // Declared by the target but with no board path to re-link from, which
      // is the shape of a field retired on the board's side first. Reported
      // rather than written: it is a link, so the apply cannot carry it.
      legacy.push(field);
    } else {
      const linkPath = findLink(value);
      if (linkPath) {
        throw new Error(
          `${field} holds a link at ${linkPath} and this restore does not ` +
            "understand it; writing it as data would corrupt it and " +
            "dropping it would destroy it",
        );
      }
      doc[field] = value;
    }
  }
  // A retirable field the TARGET declares and the export never named. The walk
  // above cannot reach it — it walks the export — and the apply replaces the
  // whole document, so leaving it here is how a newer export erases an older
  // target's working link. The relink needs nothing from the export, because
  // it links to the board's own path.
  for (const field of declared) {
    if (Object.hasOwn(rawArgument, field)) continue;
    if (!(STRUCTURAL_LINK_FIELDS as readonly string[]).includes(field)) {
      throw new Error(
        `${field} is declared by the target and absent from the export, and ` +
          "no board path re-establishes it; applying this document would " +
          "destroy a link nothing can put back",
      );
    }
    relink(field, (RETIRABLE_LINK_FIELDS as readonly string[]).includes(field));
  }
  for (const field of PRESERVED_FIELDS) {
    const live = target.preserved?.[field];
    if (live === undefined) continue;
    const exported = doc[field];
    if (exported === undefined) {
      doc[field] = live;
      carried.push(field);
    } else if (!deepEqual(exported, live)) {
      throw new Error(
        `${field} is ${JSON.stringify(live)} on the target and ` +
          `${JSON.stringify(exported)} in the export; it is permanent, so ` +
          "the two are not the same piece and this restore will not choose " +
          "between them",
      );
    }
  }
  return { doc, structural, legacy, unpublished, carried };
}

/** A link as `annotate` renders it in an export's `rawArgument`. */
interface AnnotatedLink {
  id: string;
  path?: string[];
  space?: string;
  scope?: string;
}

/** The link `value` is, as `annotate` renders one, or `undefined`. */
function annotatedLink(value: unknown): AnnotatedLink | undefined {
  const link = isObjectNotArray(value) ? value.$link : undefined;
  return isObjectNotArray(link) && typeof link.id === "string"
    ? link as unknown as AnnotatedLink
    : undefined;
}

/** A link an export could not follow to an end, and why. */
export interface UnfollowedLink {
  /** The topic whose input holds the link. */
  topic: string;

  /** The entry holding it, such as `mentioned[3]` or `references.0`. */
  where: string;

  /** The document the entry links. */
  id: string;

  /**
   * `missing` when the document the entry links, or one a redirect on the
   * way links, is not in the snapshot; `cycle` when the redirects lead back
   * to a document already followed.
   */
  reason: "missing" | "cycle";
}

/** Where the redirects from a document end; see {@link followRedirects}. */
export type RedirectEnd =
  | { reached: "topic"; id: string }
  | { reached: "other" }
  | { reached: "missing"; id: string }
  | { reached: "cycle"; id: string };

/**
 * Follows the redirects from the document `start` to their end. A redirect is
 * a document whose whole value is one link to the root of a document in the
 * same space, at the space scope. The address `addTopic` returns names such a
 * document, which links the topic it created, and a board that stored that
 * address holds links to it where it means the topic.
 *
 * `isTopic` says whether a document is one of the export's topics. `read`
 * returns a document's value as `annotate` renders it, and `undefined` for a
 * document the snapshot does not hold. `space` is the snapshot's space, from
 * {@link snapshotSpace}; a link naming another space is not followed.
 *
 * Returns `topic` with the topic the chain ends at, which is `start` itself
 * when that is a topic; `other` when it ends at a document that is neither a
 * topic nor a redirect; `missing` with the first document the snapshot does
 * not hold; and `cycle` with the first document met twice.
 */
export function followRedirects(
  start: string,
  isTopic: (id: string) => boolean,
  read: (id: string) => { value: unknown } | undefined,
  space: string,
): RedirectEnd {
  const followed = new Set<string>();
  let id = start;
  for (;;) {
    if (isTopic(id)) return { reached: "topic", id };
    if (followed.has(id)) return { reached: "cycle", id };
    followed.add(id);
    const document = read(id);
    if (document === undefined) return { reached: "missing", id };
    const link = annotatedLink(document.value);
    if (
      link === undefined || (link.path ?? []).length > 0 ||
      (link.space !== undefined && link.space !== space) ||
      (link.scope !== undefined && link.scope !== "space")
    ) {
      return { reached: "other" };
    }
    id = link.id;
  }
}

/**
 * The space DID the snapshot file at `path` is named for, or `undefined` where
 * its name is anything else. The memory server names a space's store
 * `<did>.sqlite`, with the DID written literally in directory mode and
 * percent-encoded in single-file mode, and a copy of the store keeps that
 * name unless someone renames it. A name that only contains a DID, such as
 * `topics-<did>.sqlite`, names none.
 */
export function spaceOfSnapshotName(path: string): string | undefined {
  const name = basename(path);
  if (!name.endsWith(".sqlite")) return undefined;
  let stem: string;
  try {
    stem = decodeURIComponent(name.slice(0, -".sqlite".length));
  } catch {
    // A malformed percent-escape is a name the server did not write.
    return undefined;
  }
  return isDID(stem) ? stem : undefined;
}

/** What says which space a snapshot is of; see {@link snapshotSpace}. */
export interface SnapshotSpaceSources {
  /** The DID the export's `--space` option names, where it is given. */
  option?: string;

  /** The snapshot file's path, whose name may be its space's DID. */
  path: string;

  /**
   * The spaces whose access-control documents the snapshot holds. A store
   * holds its own space's, where the space has one, and no other.
   */
  recorded: readonly string[];
}

/** The space a snapshot is of, as {@link snapshotSpace} decided it. */
export interface SnapshotSpace {
  /** The space's DID. */
  did: string;

  /** Where the DID came from. */
  source: "--space" | "file name";

  /** Whether the snapshot holds that space's access-control document. */
  confirmed: boolean;
}

/**
 * The space a snapshot is of: the one `--space` names, or else the one the
 * snapshot's file name names ({@link spaceOfSnapshotName}). Where the snapshot
 * holds a space's access-control document, which is a store's record of its
 * own space, the space decided must be that one, and is returned as
 * confirmed. For a snapshot holding none, it is returned unconfirmed.
 *
 * The export follows a link that names a space only into the space this
 * returns, so a wrong or missing space leaves every such link unfollowed, the
 * redirects among them. Hence the throws: where nothing names a space, where
 * `--space` is not a DID, where `--space` and the file name name different
 * spaces (a copy of a store keeps its space's DID, so one of them is wrong),
 * and where the snapshot holds access-control documents and not the decided
 * space's.
 */
export function snapshotSpace(sources: SnapshotSpaceSources): SnapshotSpace {
  const { option, path, recorded } = sources;
  if (option !== undefined && !isDID(option)) {
    throw new Error(
      `\`--space\` names ${backtickQuote(option)}, which is not a DID`,
    );
  }
  const named = spaceOfSnapshotName(path);
  if (option !== undefined && named !== undefined && option !== named) {
    throw new Error(
      `\`--space\` names ${backtickQuote(option)} and the snapshot's file ` +
        `name names ${backtickQuote(named)}; a copy of a store keeps its ` +
        "space's DID, so one of them is wrong",
    );
  }
  const did = option ?? named;
  const held = recorded.map(backtickQuote).join(" and ");
  if (did === undefined) {
    throw new Error(
      "the snapshot's file name is not a space DID, so the export cannot " +
        "tell which space it is of; name it with `--space <did>`" +
        (recorded.length > 0
          ? `; the snapshot holds the access-control document of ${held}`
          : ""),
    );
  }
  if (recorded.length > 0 && !recorded.includes(did)) {
    throw new Error(
      `the snapshot holds the access-control document of ${held} and not of ` +
        `${backtickQuote(did)}, which ` +
        (option !== undefined ? "`--space`" : "its file name") +
        " names",
    );
  }
  return {
    did,
    source: option !== undefined ? "--space" : "file name",
    confirmed: recorded.includes(did),
  };
}

/** A link in the form the store writes, which a cell write takes as a link. */
export function storedLink(
  id: string,
  path: readonly string[] = [],
  linkSpace?: string,
): Record<string, unknown> {
  return {
    "/": {
      "link@1": {
        id,
        path: [...path],
        ...(linkSpace ? { space: linkSpace } : {}),
      },
    },
  };
}

/**
 * `entry`, a link as an export renders it, as a stored link: to the topic
 * recreated from the topic it names or redirects to, or as it was when it
 * names anything else. `redirects` is the export's, each redirect document to
 * the topic it reaches. `what` names the entry in the error thrown for a
 * value that is not a link.
 */
function recreatedLink(
  entry: unknown,
  recreated: ReadonlyMap<string, string>,
  redirects: ReadonlyMap<string, string>,
  what: string,
): Record<string, unknown> {
  const link = annotatedLink(entry);
  if (link === undefined) throw new Error(`${what} is not a link`);
  const { id, path, space } = link;
  const to = recreated.get(redirects.get(id) ?? id);
  return to !== undefined
    ? storedLink(to, path ?? [])
    : storedLink(id, path ?? [], space);
}

/** Fields {@link recreatedDocument} writes itself rather than copying from
 * the raw argument. */
const RECREATED_FIELDS = new Set<string>([
  ...SCALAR_CONTENT_FIELDS,
  ...LINKED_ARRAY_FIELDS,
  ...STRUCTURAL_LINK_FIELDS,
  ...RETIRABLE_LINK_FIELDS,
  "mentioned",
  "references",
  "shortName",
  "topicStateVersion",
]);

/**
 * The input fields `topics-recreate.ts` writes into the topic recreated from
 * `topic`, numbered `name`. `recreated` maps each topic of the exported board
 * to the topic recreated from it, and every link to one of them is pointed at
 * that topic: in `mentioned`, and in the destination of each `references`
 * entry, the `[Label][key]` mentions in the body. So is a link to a document
 * `redirects` maps to one of them, the export's record of the redirect
 * documents its topics link. A link to anything else is kept as it was. The structural links and the inputs only an earlier topic
 * pattern declared are left out; a plain field no list names is copied, and
 * one that holds a link throws.
 *
 * `createdBy` is always written. The create stored the run's agent as the
 * topic's author, so a topic exported with no author of its own gets
 * `undefined` there, which a reader takes for no author, as it did on the
 * exported board.
 *
 * `topicStateVersion` is always written too, as the version the topic was
 * exported at, and zero for a topic exported before it had one. The create
 * stamped the current version, which would mark the topic's state upgrades
 * done: those rebuild a topic's authors and its activity scalars from its
 * comments and links, so they run when the recreated topic first runs.
 */
export function recreatedDocument(
  topic: TopicExportRow,
  name: string,
  recreated: ReadonlyMap<string, string>,
  redirects: ReadonlyMap<string, string> = new Map(),
): Record<string, unknown> {
  const raw = topic.rawArgument as Record<string, unknown>;
  const doc: Record<string, unknown> = {};
  for (const [field, value] of Object.entries(raw)) {
    if (RECREATED_FIELDS.has(field) || value === undefined) continue;
    const at = findLink(value);
    if (at) {
      throw new Error(`${topic.fid} ${field} holds a link at ${at}`);
    }
    doc[field] = value;
  }
  for (const field of SCALAR_CONTENT_FIELDS) {
    if (topic.content[field] !== undefined) doc[field] = topic.content[field];
  }
  doc.createdBy = topic.content.createdBy;
  doc.comments = topic.content.comments;
  doc.links = topic.content.links;
  doc.shortName = name;
  doc.topicStateVersion = typeof raw.topicStateVersion === "number"
    ? raw.topicStateVersion
    : 0;
  const references = isObjectNotArray(raw.references) ? raw.references : {};
  if (Object.hasOwn(references, "$link")) {
    throw new Error(`${topic.fid} references holds a link at $`);
  }
  doc.references = Object.fromEntries(
    Object.entries(references).map(([key, ref]) => {
      const what = `${topic.fid} references.${key}`;
      if (!isObjectNotArray(ref)) throw new Error(`${what} is not a reference`);
      const { destination, ...rest } = ref;
      const at = findLink(rest);
      if (at) throw new Error(`${what} holds a link at ${at}`);
      return [key, {
        ...rest,
        destination: recreatedLink(destination, recreated, redirects, what),
      }];
    }),
  );
  doc.mentioned = (Array.isArray(raw.mentioned) ? raw.mentioned : []).map(
    (entry, at) =>
      recreatedLink(
        entry,
        recreated,
        redirects,
        `${topic.fid} mentioned[${at}]`,
      ),
  );
  return doc;
}

/** One line of a `topics-recreate.ts` progress file. */
export interface ProgressLine {
  /** The exported topic's number, which the recreated topic has as well. */
  name: string;

  /** The exported topic. */
  from: string;

  /**
   * The topic recreated from it: the topic piece itself, which is what the
   * board's collection holds, and not the redirect document whose address
   * `addTopic` returns.
   */
  to: string;
}

/** What {@link recreateTopics} does to the board and the progress file. */
export interface RecreateSteps {
  /**
   * Files `topic` through the board's `addTopic`, which numbers it `name`,
   * and returns the topic piece it created.
   */
  create(name: string, topic: TopicExportRow): Promise<string>;

  /**
   * Makes the board's `lastNumber` counter at least `highest`, the highest
   * number among the topics the board holds, so that the next topic filed
   * takes the number after it.
   */
  confirmLastNumber(highest: number): Promise<void>;

  /** Appends `line` to the progress file. */
  record(line: ProgressLine): Promise<void>;

  /** Writes `fields` into the input document of the topic `id`. */
  write(id: string, fields: Record<string, unknown>): Promise<void>;
}

/** What one {@link recreateTopics} run did. */
export interface RecreateCounts {
  /** Topics the board held that the progress file did not record. */
  reconciled: number;

  /** Topics created through the board's `addTopic`. */
  created: number;

  /** Topics whose input document was written. */
  written: number;
}

/**
 * The progress lines a recreate run is missing: one for each topic the board
 * holds that `recorded` does not, which is a topic a run created and stopped
 * before recording. `topics` is the export's topics as number and row, in
 * number order; `recorded` maps each exported topic to the topic recreated
 * from it; `held` maps each number the board's collection holds to the topic
 * piece it holds under that number.
 *
 * The board numbers the topics it creates densely from 1, and a run creates
 * them in number order, so the topic the board holds under a number is the
 * one created from the exported topic with that number. Throws where the
 * board and the progress file cannot both describe this run: a number the
 * export does not have, or a recorded topic the board holds under no number
 * or under another topic's.
 */
export function unrecordedCreates(
  topics: readonly (readonly [string, TopicExportRow])[],
  recorded: ReadonlyMap<string, string>,
  held: ReadonlyMap<string, string>,
): ProgressLine[] {
  const exported = new Map(topics);
  for (const name of held.keys()) {
    if (!exported.has(name)) {
      throw new Error(
        `the board holds a topic numbered ${name}, which the export does not ` +
          "have; the board is not the fresh board this run was started on",
      );
    }
  }
  const missing: ProgressLine[] = [];
  for (const [name, topic] of topics) {
    const to = recorded.get(topic.fid);
    const holds = held.get(name);
    if (to !== undefined && to !== holds) {
      throw new Error(
        `the progress file records ${topic.fid} as ${to}, and the board ` +
          `holds ${holds ?? "no topic"} under its number ${name}; the ` +
          "progress file is not this board's",
      );
    }
    if (to === undefined && holds !== undefined) {
      missing.push({ name, from: topic.fid, to: holds });
    }
  }
  return missing;
}

/**
 * The export's `redirects`, each redirect document its topics link to the
 * topic it reaches, as {@link recreateTopics} takes them.
 *
 * Throws for an export that records no space. Such an export followed no
 * redirect whose link names a space, so its `redirects` can be missing every
 * one of them, and a recreate from it would point the mentions that link them
 * at documents the new board does not hold, with nothing to say so.
 */
export function exportedRedirects(
  exported: Pick<TopicsExport, "spaceDid" | "redirects">,
): Map<string, string> {
  if (!isDID(exported.spaceDid)) {
    throw new Error(
      "the export records no space (`spaceDid` is " +
        `${backtickQuote(JSON.stringify(exported.spaceDid ?? null))}), so ` +
        "it followed no redirect document whose link names a space, and a " +
        "recreate from it would leave the mentions that link one pointing " +
        "at documents the new board does not hold. Export the snapshot " +
        "again, naming its space with `--space <did>` where its file name " +
        "is not that DID",
    );
  }
  return new Map(Object.entries(exported.redirects ?? {}));
}

/**
 * Recreates `topics`, the export's topics as number and row in number order,
 * on a fresh board through `steps`, in the two passes `topics-recreate.ts`
 * describes. `recorded` is the progress file, each exported topic to the
 * topic recreated from it, and `held` is the board's collection, each number
 * to the topic it holds under it; a topic the board holds and the progress
 * file does not is recorded first, as {@link unrecordedCreates} finds it,
 * rather than created again. `redirects` is the export's, each redirect
 * document its topics link to the topic it reaches.
 *
 * The board's counter is confirmed twice, against the highest number among
 * the topics created so far: before pass 1, so that a run going on from a
 * stopped one continues the numbering, and after it, so that the board
 * numbers the next topic filed after the last one recreated.
 *
 * Both passes cover the topics numbered 1 to `limit`, so a run stopped at any
 * point is finished by running it again with the same limit, and a run with a
 * larger one goes on from there. Pass 2 writes each of those documents again
 * on every run, which also points their mentions at topics created since.
 */
export async function recreateTopics(
  topics: readonly (readonly [string, TopicExportRow])[],
  recorded: ReadonlyMap<string, string>,
  held: ReadonlyMap<string, string>,
  limit: number,
  steps: RecreateSteps,
  redirects: ReadonlyMap<string, string> = new Map(),
): Promise<RecreateCounts> {
  const created = new Map(recorded);
  const counts: RecreateCounts = { reconciled: 0, created: 0, written: 0 };
  for (const line of unrecordedCreates(topics, recorded, held)) {
    await steps.record(line);
    created.set(line.from, line.to);
    counts.reconciled++;
  }
  const highest = () =>
    topics.reduce(
      (most, [name, topic]) =>
        created.has(topic.fid) ? Math.max(most, Number(name)) : most,
      0,
    );
  await steps.confirmLastNumber(highest());
  const selected = topics.slice(0, limit);
  for (const [name, topic] of selected) {
    if (created.has(topic.fid)) continue;
    const to = await steps.create(name, topic);
    await steps.record({ name, from: topic.fid, to });
    created.set(topic.fid, to);
    counts.created++;
  }
  await steps.confirmLastNumber(highest());
  for (const [name, topic] of selected) {
    await steps.write(
      created.get(topic.fid)!,
      recreatedDocument(topic, name, created, redirects),
    );
    counts.written++;
  }
  return counts;
}

/** The path below any node where a `$link` marker appears, or null. Used to
 * refuse an export that would silently record a reference as content. */
export function findLink(node: unknown, path = "$"): string | null {
  if (!isObjectOrArray(node)) return null;
  if (Object.hasOwn(node, "$link")) return path;
  for (const [key, value] of Object.entries(node)) {
    const hit = findLink(value, `${path}.${key}`);
    if (hit) return hit;
  }
  return null;
}

/** Structural equality over JSON values; `undefined` equals absent. */
export function deepEqual(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (a === undefined || b === undefined || a === null || b === null) {
    return false;
  }
  if (typeof a !== "object" || typeof b !== "object") return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  const keysA = Object.keys(a).filter((k) =>
    (a as Record<string, unknown>)[k] !== undefined
  );
  const keysB = Object.keys(b).filter((k) =>
    (b as Record<string, unknown>)[k] !== undefined
  );
  if (keysA.length !== keysB.length) return false;
  return keysA.every((k) =>
    deepEqual(
      (a as Record<string, unknown>)[k],
      (b as Record<string, unknown>)[k],
    )
  );
}

/** Normalize any accepted piece spelling to its bare `of:fid1:…` id. */
export function normalizeFid(ref: string): string {
  let id = ref.trim();
  if (id.startsWith("/")) id = id.slice(1);
  const hash = id.indexOf("#");
  if (hash >= 0) id = id.slice(0, hash);
  if (id.startsWith("fid1:")) id = `of:${id}`;
  return id;
}
