import { compileArrayKernel } from "./array-kernel.ts";
import { debugDigest } from "./debug-map.ts";
import {
  type ChildPath,
  evolveChildSites,
  renameChildSite,
} from "./child-sites.ts";
import { viewInputs } from "./view-inputs.ts";
import {
  compileForDeclarationLock,
  compilePattern,
  type CompileResult,
} from "./compile.ts";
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
    session,
    collections,
    source: authoringSource,
    sourceModules,
    verbInputs,
    template,
    debugSites,
    queryBinding,
    publicReferenceLookup,
    publicItemRoute,
    publicActivityWindow,
    webLinkInput,
    publicItemArchive,
    publicItemChildWindow,
    publicItemEditedWindow,
    publicItemProseReferences,
    publicRecordLookup,
    publicSearchLookup,
    publicTextIndex,
    mixedIssuerStorage,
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
      plan: session
        ? session.host
        : source === "--artifact-view-inputs"
        ? { ...plan, viewInputs: viewInputs(plan) }
        : plan,
      collections,
      ...(session
        ? {
          sessionPlan: session.client,
          ...(session.inputs.length ? { sessionInputs: session.inputs } : {}),
          ...(session.transfers ? { sessionTransfers: session.transfers } : {}),
        }
        : {}),
      fieldLock,
      source: authoringSource,
      ...(title || template || sourceModules || debugSection || queryBinding ||
          publicReferenceLookup ||
          publicActivityWindow || publicItemRoute || publicItemArchive ||
          publicItemChildWindow || publicItemEditedWindow ||
          webLinkInput || publicItemProseReferences ||
          publicRecordLookup ||
          publicSearchLookup ||
          publicTextIndex ||
          mixedIssuerStorage
        ? {
          display: {
            title,
            verbs: verbInputs,
            template,
            sourceModules,
            debug: debugSection,
            queryBinding,
            publicReferenceLookup,
            publicItemRoute,
            publicActivityWindow,
            webLinkInput,
            publicItemArchive,
            publicItemChildWindow,
            publicItemEditedWindow,
            publicItemProseReferences,
            publicRecordLookup,
            publicSearchLookup,
            publicTextIndex,
            mixedIssuerStorage,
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
    compileForDeclarationLock(option, lock),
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
  (source === "--lock-child-sites" || source === "--adopt-child-sites") &&
  option && value && !extra.length
) {
  const lock = await readLock(value);
  const { childApplications } = checked(compilePattern(option, lock, true));
  emit(
    await evolveChildSites(
      childApplications,
      lock,
      source === "--adopt-child-sites",
    ),
  );
} else if (
  source === "--rename-child-site" && option && value && extra.length === 1
) {
  const path = (input: string): ChildPath => {
    const value: unknown = JSON.parse(input);
    if (
      !Array.isArray(value) || value.length !== 3 ||
      value.some((part) => typeof part !== "string")
    ) {
      throw new Error("Pass a child path as [collection,module,component]");
    }
    return [value[0], value[1], value[2]];
  };
  emit(renameChildSite(await readLock(option), path(value), path(extra[0])));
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
        "       compile --lock-child-sites|--adopt-child-sites SOURCE LOCK\n" +
        "       compile --rename-child-site LOCK OLD_PATH NEW_PATH\n" +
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
  if (option === "--create-lock") {
    const lock = await createFieldLock(result.plan, value);
    const next = await evolveChildSites(result.childApplications, lock, false);
    emit({ ...next, revision: 1 });
  } else emit(result.plan);
}
