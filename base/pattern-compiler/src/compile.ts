/** Checks authored row workload source without executing it. */

import ts from "typescript";
import { basename, dirname, fromFileUrl, join } from "@std/path";
import { splitSessionPlan } from "./session-plan.ts";
import { checkLanguage } from "./check/language.ts";
import { bindChildSites } from "./child-sites.ts";
import type { TemplateNode } from "./template.ts";
import {
  authoring,
  childImport,
  helperImport,
  permitted,
  prototype,
  search,
} from "./authoring-modules.ts";
import { type Collections, deriveAppendCollections } from "./collections.ts";
import {
  type InputDescriptor,
  Lowering,
  type Plan,
  type PublicReferenceLookup,
  Refusal,
} from "./lower.ts";
import {
  bindEffectSites,
  bindFieldLock,
  type FieldLock,
  FieldLockError,
} from "./field-lock.ts";

import {
  cfcEntry,
  cfcSource,
  freezeTypes,
  UnsupportedPolicy,
} from "./flow/policies.ts";
import { type CheckFlows, flowReport } from "./flow/report.ts";

// The template lowerer checks the actual tags and attributes. Keep the
// permissive TypeScript declarations inside this compiler program.
const templateDeclaration = `
declare namespace JSX {
  type Element = object;
  interface IntrinsicElements {
    [name: string]: Record<string, unknown>;
  }
}
`;

export interface Diagnostic {
  file: string;
  line: number;
  column: number;
  code: string;
  message: string;
  construct?: string;
}

export type CompileResult =
  | {
    ok: true;
    plan: Plan;
    session?: ReturnType<typeof splitSessionPlan>;
    collections: Collections;
    verbInputs: Record<string, { args: Record<string, InputDescriptor> }>;
    source: string;
    sourceModules?: Record<string, string>;
    debugSites?: DebugSite[];
    template?: TemplateNode[];
    publicReferenceLookup?: PublicReferenceLookup;
    queryBinding?: Lowering["queryBinding"];
    publicItemRoute?: Lowering["publicItemRoute"];
    publicActivityWindow?: Lowering["publicActivityWindow"];
    webLinkInput?: Lowering["webLinkInput"];
    publicItemArchive?: Lowering["publicItemArchive"];
    publicItemProseReferences?: Lowering["publicItemProseReferences"];
    publicItemEditedWindow?: Lowering["publicItemEditedWindow"];
    publicItemChildWindow?: Lowering["publicItemChildWindow"];
    publicRecordLookup?: Lowering["publicRecordLookup"];
    publicSearchLookup?: Lowering["publicSearchLookup"];
    publicTextIndex?: Lowering["publicTextIndex"];
    mixedIssuerStorage?: Lowering["mixedIssuerStorage"];
    childApplications: ReturnType<typeof bindChildSites>["applications"];
  }
  | { ok: false; diagnostics: Diagnostic[] };

function position(
  file: ts.SourceFile | undefined,
  start: number,
  code: string,
  message: string,
): Diagnostic {
  const location = file?.getLineAndCharacterOfPosition(start);
  return {
    file: file?.fileName ?? "<compiler>",
    line: (location?.line ?? 0) + 1,
    column: (location?.character ?? 0) + 1,
    code,
    message,
  };
}

interface DebugSite {
  event: string;
  instruction: number;
  module: string;
  line: number;
  column: number;
}

/** Checks the source with TypeScript and emits no plan on any diagnostic. */
export function compilePattern(
  path: string,
  lock?: FieldLock,
  draft = false,
  debug = false,
): CompileResult {
  return checkPattern(path, lock, draft, undefined, debug);
}

interface Batch {
  previous?: ts.SemanticDiagnosticsBuilderProgram;
  generation: number;
}

/** Reuses TypeScript's checked library declarations across a batch of independent roots. */
export function createPatternBatch() {
  const batch: Batch = { generation: 0 };
  return (path: string, lock?: FieldLock): CompileResult =>
    checkPattern(
      path,
      lock,
      false,
      undefined,
      false,
      lock?.declarations,
      batch,
    );
}

function batchDiagnostics(
  program: ts.Program,
  host: ts.CompilerHost,
  template: string,
  batch: Batch,
) {
  batch.generation++;
  for (const file of program.getSourceFiles()) {
    // Authored imports are resolved relative to each root. Always recheck them.
    const fixed = program.isSourceFileDefaultLibrary(file) ||
      file.fileName === template;
    Object.assign(file, {
      version: fixed ? file.text : String(batch.generation),
    });
  }
  const builder = ts.createSemanticDiagnosticsBuilderProgram(
    program,
    host,
    batch.previous,
  );
  batch.previous = builder;
  return ts.sortAndDeduplicateDiagnostics([
    ...builder.getConfigFileParsingDiagnostics(),
    ...builder.getOptionsDiagnostics(),
    ...builder.getSyntacticDiagnostics(),
    ...builder.getGlobalDiagnostics(),
    ...builder.getSemanticDiagnostics(),
  ]);
}

/** Lowers new declarations while retaining the existing sites as identity evidence. */
export function compileForDeclarationLock(
  path: string,
  lock: FieldLock,
): CompileResult {
  return checkPattern(
    path,
    { ...lock, declarations: undefined },
    true,
    undefined,
    false,
    lock.declarations,
  );
}

type FlowResult =
  | ({ ok: true } & ReturnType<typeof flowReport>)
  | { ok: false; diagnostics: Diagnostic[] };

/** Reports authored flows through the host's portable checker without emitting an executable. */
export function analyzePatternFlows(
  path: string,
  check: CheckFlows,
): FlowResult {
  return checkPattern(path, undefined, false, check);
}

function checkPattern(
  path: string,
  lock: FieldLock | undefined,
  draft: boolean,
  flow?: undefined,
  debug?: boolean,
  prior?: FieldLock["declarations"],
  batch?: Batch,
): CompileResult;
function checkPattern(
  path: string,
  lock: undefined,
  draft: false,
  flow: CheckFlows,
): FlowResult;
function checkPattern(
  path: string,
  lock: FieldLock | undefined,
  draft: boolean,
  flow?: CheckFlows,
  debug = false,
  prior = lock?.declarations,
  batch?: Batch,
): CompileResult | FlowResult {
  const options: ts.CompilerOptions = {
    strict: true,
    noEmit: true,
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    jsx: ts.JsxEmit.Preserve,
    types: [],
    resolveJsonModule: true,
  };
  const host = ts.createCompilerHost(options);
  const sourcePath = ts.sys.resolvePath(path);
  const canonical = (file: string) =>
    host.getCanonicalFileName(ts.sys.resolvePath(file));
  const sourceDirectory = canonical(dirname(sourcePath));
  const moduleDiagnostics: Diagnostic[] = [];
  const authoredFiles = new Set([canonical(sourcePath)]);
  host.resolveModuleNames = (names, containingFile) =>
    names.map((name) => {
      const child = childImport.test(name);
      const helper = helperImport.test(name);
      if (
        canonical(containingFile) === canonical(sourcePath) && (child || helper)
      ) {
        const directory = dirname(containingFile);
        const file = join(directory, name);
        if (
          !host.fileExists(file) || canonical(file) === canonical(sourcePath)
        ) {
          return undefined;
        }
        const actualDirectory = ts.sys.realpath?.(directory) ?? directory;
        const actual = ts.sys.realpath?.(file) ?? file;
        if (
          canonical(dirname(actual)) !== canonical(actualDirectory) ||
          helper &&
            canonical(actual) !==
              canonical(join(actualDirectory, basename(file)))
        ) {
          return undefined;
        }
        authoredFiles.add(canonical(file));
        return {
          resolvedFileName: file,
          extension: child ? ts.Extension.Tsx : ts.Extension.Ts,
        };
      }
      const origin = canonical(containingFile);
      const language = dirname(search);
      if (flow) {
        if (
          origin === canonical(authoring) &&
          name === "@commonfabric/api/cfc-authoring"
        ) {
          return { resolvedFileName: cfcEntry, extension: ts.Extension.Ts };
        }
        if (origin === canonical(cfcEntry) && name === "./cfc.ts") {
          return { resolvedFileName: cfcSource, extension: ts.Extension.Ts };
        }
        if (
          origin === canonical(cfcSource) && name === "@commonfabric/data-model"
        ) {
          return { resolvedFileName: freezeTypes, extension: ts.Extension.Dts };
        }
      }

      if (
        origin === canonical(prototype) && name === "./search.ts" ||
        origin === canonical(search) &&
          ["./search-log.ts", "./tokenizer.ts"].includes(name) ||
        origin === canonical(join(language, "tokenizer.ts")) &&
          name === "./unicode-data.json"
      ) {
        return {
          resolvedFileName: join(language, name),
          extension: name.endsWith(".json")
            ? ts.Extension.Json
            : ts.Extension.Ts,
        };
      }
      const target = permitted.get(name);
      return target &&
          (name !== "./authoring.ts" ||
            canonical(containingFile) === canonical(prototype))
        ? { resolvedFileName: target, extension: ts.Extension.Ts }
        : undefined;
    });
  const templateTypes = fromFileUrl(
    new URL("./template-jsx.d.ts", import.meta.url),
  );
  const readSource = host.getSourceFile;
  host.getSourceFile = (file, target, onError, fresh) => {
    if (canonical(file) === canonical(templateTypes)) {
      return ts.createSourceFile(file, templateDeclaration, target);
    }
    const source = readSource(file, target, onError, fresh);
    if (
      source && canonical(file) !== canonical(sourcePath) &&
      canonical(dirname(file)) === sourceDirectory &&
      helperImport.test(`./${basename(file)}`) &&
      (source.referencedFiles.length || source.typeReferenceDirectives.length ||
        source.libReferenceDirectives.length || source.hasNoDefaultLib)
    ) {
      moduleDiagnostics.push(position(
        source,
        0,
        "Unsupported",
        "A sibling helper module cannot use reference directives",
      ));
      return ts.createSourceFile(file, "", target);
    }
    if (flow && source && canonical(file) === canonical(authoring)) {
      return ts.createSourceFile(
        file,
        source.text +
          '\nexport type { AnyOf, CfcUserAtom, Confidential, MaxConfidentiality } from "@commonfabric/api/cfc-authoring";',
        target,
      );
    }
    return source;
  };
  const program = ts.createProgram([sourcePath, templateTypes], options, host);
  const checked = batch
    ? batchDiagnostics(program, host, templateTypes, batch)
    : ts.getPreEmitDiagnostics(program);
  const typeDiagnostics = checked.filter((item) =>
    item.category === ts.DiagnosticCategory.Error
  )
    .map((item) =>
      position(
        item.file,
        item.start ?? 0,
        `TS${item.code}`,
        ts.flattenDiagnosticMessageText(item.messageText, "\n"),
      )
    );
  const diagnostics = moduleDiagnostics.concat(typeDiagnostics);
  for (const file of program.getSourceFiles()) {
    if (authoredFiles.has(canonical(file.fileName))) {
      for (const diagnostic of checkLanguage(program, file)) {
        diagnostics.push(diagnostic);
      }
    }
  }
  if (diagnostics.length) return { ok: false, diagnostics };
  const source = program.getSourceFile(sourcePath);
  if (!source) {
    return {
      ok: false,
      diagnostics: [position(undefined, 0, "Source", `Cannot read ${path}`)],
    };
  }
  try {
    const compiler = new Lowering(program, flow !== undefined, debug);
    const raw = compiler.module(source);
    if (flow) return { ok: true, ...flowReport(raw, compiler, source, flow) };
    compiler.identifyKeyedWrites(raw.events, prior ?? []);
    const plan = bindEffectSites(
      lock ? bindFieldLock(raw, lock) : raw,
      lock,
      draft,
    );
    const session = splitSessionPlan(plan, compiler.sessionRelations);
    const storageField = (table: string, field: string) =>
      lock?.relations.find((relation) => relation.name === table)?.fields
        .find((candidate) => !candidate.retired && candidate.name === field)
        ?.storage ?? field;
    const links = new Map([...compiler.rowLinks].map(([table, field]) => [
      table,
      storageField(table, field),
    ]));
    const { template, applications } = bindChildSites(
      compiler.template,
      lock,
      draft,
    );
    return {
      ok: true,
      plan,
      ...(session ? { session } : {}),
      childApplications: applications,
      collections: deriveAppendCollections(plan, links),
      verbInputs: compiler.verbInputs,
      source: source.text,
      ...(Object.keys(compiler.sourceModules).length
        ? { sourceModules: compiler.sourceModules }
        : {}),
      ...(template ? { template } : {}),
      ...(compiler.mixedIssuerStorage
        ? { mixedIssuerStorage: compiler.mixedIssuerStorage }
        : {}),
      ...(compiler.publicItemProseReferences
        ? { publicItemProseReferences: compiler.publicItemProseReferences }
        : {}),
      ...(compiler.publicItemEditedWindow
        ? { publicItemEditedWindow: compiler.publicItemEditedWindow }
        : {}),
      ...(compiler.publicItemChildWindow
        ? { publicItemChildWindow: compiler.publicItemChildWindow }
        : {}),
      ...(compiler.publicSearchLookup
        ? { publicSearchLookup: compiler.publicSearchLookup }
        : {}),
      ...(compiler.publicTextIndex
        ? {
          publicTextIndex: {
            ...compiler.publicTextIndex,
            referenceField: storageField(
              compiler.publicTextIndex.relation,
              compiler.publicTextIndex.referenceField,
            ),
          },
        }
        : {}),
      ...(compiler.queryBinding ? { queryBinding: compiler.queryBinding } : {}),
      ...(compiler.publicActivityWindow
        ? { publicActivityWindow: compiler.publicActivityWindow }
        : {}),
      ...(compiler.webLinkInput ? { webLinkInput: compiler.webLinkInput } : {}),
      ...(compiler.publicItemArchive
        ? { publicItemArchive: compiler.publicItemArchive }
        : {}),
      ...(compiler.publicItemRoute
        ? { publicItemRoute: compiler.publicItemRoute }
        : {}),
      ...(compiler.publicRecordLookup
        ? { publicRecordLookup: compiler.publicRecordLookup }
        : {}),
      ...(compiler.publicReferenceLookup
        ? { publicReferenceLookup: compiler.publicReferenceLookup }
        : {}),
      ...(debug
        ? {
          debugSites: Object.entries(raw.events).flatMap(([event, steps]) =>
            steps.flatMap((instruction, index) => {
              const node = compiler.flowSites.get(instruction);
              if (!node || instruction.op !== "require") return [];
              const file = node.getSourceFile();
              const point = file.getLineAndCharacterOfPosition(node.getStart());
              return [{
                event,
                instruction: index,
                module: file === source ? "" : basename(file.fileName),
                line: point.line + 1,
                column: point.character + 1,
              }];
            })
          ),
        }
        : {}),
    };
  } catch (error) {
    if (error instanceof UnsupportedPolicy) {
      return {
        ok: false,
        diagnostics: [
          position(
            error.node.getSourceFile(),
            error.node.getStart(),
            "UnsupportedPolicy",
            error.message,
          ),
        ],
      };
    }
    if (error instanceof FieldLockError) {
      return {
        ok: false,
        diagnostics: [position(source, 0, "FieldLock", error.message)],
      };
    }
    if (!(error instanceof Refusal)) throw error;
    return {
      ok: false,
      diagnostics: [
        position(
          error.node.getSourceFile(),
          error.node.getStart(),
          error.name,
          error.message,
        ),
      ],
    };
  }
}
