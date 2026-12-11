import { compileArrayKernel } from "./array-kernel.ts";
import { debugDigest } from "./debug-map.ts";
import { viewInputs } from "./view-inputs.ts";
import { compilePattern, type CompileResult } from "./compile.ts";
import {
  addRelationLock,
  createFieldLock,
  evolveFieldLock,
  lockDeclarations,
  migrateLockedRows,
  parseFieldLock,
} from "./field-lock.ts";

const [source, option, value, ...extra] = Deno.args;

async function readLock(path: string) {
  return parseFieldLock(JSON.parse(await Deno.readTextFile(path)));
}

function emit(result: unknown): void {
  console.log(JSON.stringify(result, null, 2));
}

function checked(result: CompileResult): Extract<CompileResult, { ok: true }> {
  if (result.ok) return result;
  for (const diagnostic of result.diagnostics) {
    console.error(
      `${diagnostic.file}:${diagnostic.line}:${diagnostic.column} ${diagnostic.code} ${diagnostic.message}`,
    );
  }
  Deno.exit(1);
}

const debug = source === "--debug-artifact";
const artifact = debug || source === "--artifact" ||
  source === "--artifact-view-inputs";

if (source === "--array-kernel" && option && value === undefined) {
  console.log(
    JSON.stringify(compileArrayKernel(await Deno.readTextFile(option))),
  );
} else if (source === "--view-inputs" && option && !extra.length) {
  const fieldLock = value ? await readLock(value) : undefined;
  const { plan } = checked(compilePattern(option, fieldLock));
  emit({ ...plan, viewInputs: viewInputs(plan) });
} else if (
  (source === "--collections" || artifact) && option &&
  (extra.length === 0 || (artifact && value && extra.length === 1))
) {
  const fieldLock = value ? await readLock(value) : undefined;
  const {
    plan,
    collections,
    source: authoringSource,
    sourceModules,
    verbInputs,
    template,
    debugSites,
  } = checked(
    compilePattern(option, fieldLock, false, debug),
  );
  const title = extra[0]?.trim();
  if (extra.length && (!title || title.length > 128)) {
    throw new Error("Use a display title of 1 to 128 characters");
  }
  const debugMap = debugSites && {
    planDigest: await debugDigest(plan),
    sourceDigest: await debugDigest({
      source: authoringSource,
      sourceModules: sourceModules ?? {},
    }),
    sites: debugSites,
  };
  const debugSection = debugMap &&
    { ...debugMap, digest: await debugDigest(debugMap) };
  emit(
    source === "--collections" ? collections : {
      plan: source === "--artifact-view-inputs"
        ? { ...plan, viewInputs: viewInputs(plan) }
        : plan,
      collections,
      fieldLock,
      source: authoringSource,
      ...(title || template || debugSection
        ? {
          display: {
            title,
            verbs: verbInputs,
            template,
            sourceModules,
            debug: debugSection,
          },
        }
        : {}),
    },
  );
} else if (
  source === "--add-relation" && option && value && extra.length >= 1
) {
  const lock = await readLock(value);
  const { plan } = checked(compilePattern(option, undefined, true));
  emit(await addRelationLock(plan, lock, extra[0], ...extra.slice(1)));
} else if (
  source === "--lock-declarations" && option && value && !extra.length
) {
  const lock = await readLock(value);
  const { plan } = checked(
    compilePattern(option, { ...lock, declarations: undefined }, true),
  );
  emit(await lockDeclarations(plan, lock));
} else if (
  source === "--migrate-rows" && option && value && extra.length === 2
) {
  const [snapshot, defaults] = extra;
  emit(migrateLockedRows(
    await readLock(option),
    await readLock(value),
    JSON.parse(await Deno.readTextFile(snapshot)),
    JSON.parse(await Deno.readTextFile(defaults)),
  ));
} else if (
  source === "--rename-field" && option && value && extra.length === 2
) {
  const [from, to] = extra;
  emit(
    await evolveFieldLock(await readLock(option), [{
      kind: "rename",
      relation: value,
      from,
      to,
    }]),
  );
} else {
  if (
    !source || extra.length ||
    (option !== undefined &&
      (!value || !["--field-lock", "--create-lock"].includes(option)))
  ) {
    console.error(
      "Usage: compile SOURCE.ts [--field-lock FILE | --create-lock LINEAGE]\n" +
        "       compile --collections|--artifact|--debug-artifact SOURCE.ts [FIELD_LOCK [TITLE]]\n" +
        "       compile --rename-field LOCK RELATION FROM TO\n" +
        "       compile --lock-declarations SOURCE.ts LOCK\n" +
        "       compile --view-inputs SOURCE.ts [LOCK]\n" +
        "       compile --artifact-view-inputs SOURCE.ts [LOCK [TITLE]]\n" +
        "       compile --add-relation SOURCE.ts LOCK RELATION [RELATION ...]\n" +
        "       compile --migrate-rows OLD_LOCK NEW_LOCK SNAPSHOT DEFAULTS",
    );
    Deno.exit(2);
  }
  const lock = option === "--field-lock" ? await readLock(value) : undefined;
  const result = checked(
    compilePattern(source, lock, option === "--create-lock"),
  );
  emit(
    option === "--create-lock"
      ? await createFieldLock(result.plan, value)
      : result.plan,
  );
}
