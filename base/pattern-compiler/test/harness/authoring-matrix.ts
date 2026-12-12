/** Public authoring exports covered by executable fixtures. */

import ts from "typescript";

import { admitted, type AdmittedFixture } from "./fixtures.ts";
import { createHarnessProgram } from "./program.ts";

interface AuthoringCase {
  readonly exports: string;
  readonly test: AdmittedFixture;
}

/** Each defined authoring export has a fixture at its public import site. */
export const authoringMatrix: readonly AuthoringCase[] = [
  {
    exports:
      "PerSpace PerUser PerSession Default Kept Statement Principal Collection Members InstanceRef InterfaceRow PatternState PatternContext HandlerContext Verb Writable PatternRef PerRowRef Pattern handler pattern UI JSX",
    test: admitted(
      `
      import {
        pattern, handler, UI, type Collection, type Default, type HandlerContext, type InstanceRef,
        type InterfaceRow, type JSX, type Kept, type Members, type Pattern, type PatternContext, type PatternRef,
        type PatternState, type PerRowRef, type PerSession, type PerSpace, type PerUser, type Principal,
        type Statement, type Verb, type Writable,
      } from "@commonfabric/pattern-language";
      interface Note extends Statement { title: string }
      interface State {
        notes: PerSpace<Note[]>;
        read: PerUser<Default<number, 0>>;
        expired: PerSession<Default<boolean, false>>;
        target?: Writable<number>;
        members?: Members<{ title: string }>;
      }
      const select = handler<number, State>((event, state, context: HandlerContext) => {
        state.read = event + context.utcDay;
      });
      type Output = { update: Verb<number>; day: number; titles: string[] };
      type Card = PerRowRef<{}, { title: string }>;
      type CardInterface = InterfaceRow<InstanceRef<{ card: Card }>>;
      const probe: Pattern<State, Output> = pattern<State, Output>((state: PatternState<State>, context: PatternContext) => {
        const issuer: Principal = context.viewer;
        const collection: Collection<Note> = state.notes;
        const titles: Kept<{ title: string }[]> = state.notes.map(({ title }) => ({ title }));
        const notes = collection.filter((note) => note.issuer === issuer);
        const view: JSX.Element = <p>{state.read}</p>;
        return { update: select(state), day: context.utcDay, titles: notes.map(({ title }) => title).filter((title) => titles.some((row) => row.title === title)), [UI]: view };
      });
      export const view: PatternRef<State, Output> = probe;
    `,
      { day: 3, titles: ["visible"] },
      {
        requiredSections: ["handlers", "views"],
        probes: [{
          name: "viewer projection",
          inputs: () => {
            const viewer = {};
            return {
              args: [{
                notes: [{ title: "visible", issuer: viewer }, {
                  title: "other",
                  issuer: {},
                }],
                read: 0,
                expired: false,
              }, { viewer, utcDay: 3 }],
            };
          },
          observe: ({ view }, ...args) => {
            if (typeof view !== "function") {
              throw new Error("Missing authoring fixture export");
            }
            const { day, titles } = view(...args);
            return { day, titles };
          },
        }],
      },
    ),
  },
  {
    exports:
      "Available Unavailable UnavailableReason unavailable isUnavailable isPending isSyncing isRefused hasError isObsolete",
    test: admitted(
      `
      import { unavailable, isUnavailable, isPending, isSyncing, isRefused, hasError, isObsolete,
        type Available, type Unavailable, type UnavailableReason } from "@commonfabric/pattern-language";
      export function probe() {
        const reason: UnavailableReason = { reason: "pending" };
        const pending: Unavailable<"pending"> = unavailable(reason);
        const visible: Available<number> = 3;
        return [
          isUnavailable(visible), isPending(pending),
          isSyncing(unavailable({ reason: "syncing" })), isRefused(unavailable({ reason: "refused" })),
          hasError(unavailable({ reason: "error", kind: "unreadable", message: "unreadable" })),
          isObsolete(unavailable({ reason: "obsolete" })),
        ];
      }
    `,
      [false, true, true, true, true, true],
    ),
  },
  {
    exports: "cfcAtom hasIntegrity",
    test: admitted(
      `
      import { cfcAtom, hasIntegrity as check, pattern, type Integrity } from "@commonfabric/pattern-language";
      const evidence = [cfcAtom.user("did:example:reader")] as const;
      export const probe = pattern<{ entry: { text: Integrity<string, typeof evidence> } }>(
        ({ entry }) => ({ result: check<typeof evidence>(entry.text) ? entry.text : "hidden" }),
      );
    `,
      { result: "visible" },
      {
        probes: [{
          name: "probe",
          inputs: () => ({
            args: [{ entry: { text: "visible" } }],
            integrityGuard: (_, origin) => origin?.field === "text",
          }),
        }],
      },
    ),
  },
  {
    exports:
      "Confidential Integrity AddIntegrity RequiresIntegrity MaxConfidentiality AuthoredByCurrentUser RepresentsCurrentUser AnyOf ExactCopy CurrentPrincipal WriteAuthorizedBy",
    test: admitted(
      `
      import {
        type Confidential, type Integrity, type AddIntegrity, type RequiresIntegrity,
        type MaxConfidentiality, type AuthoredByCurrentUser, type RepresentsCurrentUser,
        type AnyOf, type ExactCopy, type CurrentPrincipal, type WriteAuthorizedBy,
        cfcAtom, handler, pattern,
      } from "@commonfabric/pattern-language";
      const evidence = [cfcAtom.user("did:example:reader")] as const;
      type Actor = { type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal };
      type Other = { type: "https://commonfabric.org/cfc/atom/User"; subject: "did:example:other" };
      const setCount = handler<number, { count: number }>((event, state) => { state.count = event; });
      type Alternatives = AnyOf<readonly [Actor, Other]>;
      interface Input {
        count: WriteAuthorizedBy<number, typeof setCount>;
        text: Confidential<string, readonly [readonly [Actor, Other]]>;
        signed: Integrity<string, typeof evidence>;
        written: AddIntegrity<string, typeof evidence>;
        admitted: RequiresIntegrity<string, typeof evidence>;
        ceiling: MaxConfidentiality<string, typeof evidence>;
        author: AuthoredByCurrentUser<string>;
        profile: RepresentsCurrentUser<string>;
        copied: ExactCopy<string, readonly ["text"]>;
      }
      export const probe = pattern<Input, { count: number }>((state) => ({ count: state.count }));
    `,
      { count: 7 },
      {
        requiredSections: ["policies"],
        probes: [{
          name: "probe",
          inputs: () => ({
            args: [{
              count: 7,
              text: "visible",
              signed: "signed",
              written: "mark",
              admitted: "known",
              ceiling: "bounded",
              author: "author",
              profile: "profile",
              copied: "visible",
            }],
          }),
        }],
      },
    ),
  },
  {
    exports:
      "toVector Vector nearest NearestOptions NearestResult searchText TextSearchOptions TextSearchResult SearchSpan embed EmbeddingRequest EmbeddingResult",
    test: admitted(
      `
      import { toVector, nearest, searchText, embed,
        type EmbeddingRequest, type EmbeddingResult, type Vector, type NearestOptions, type NearestResult,
        type TextSearchOptions, type TextSearchResult, type SearchSpan } from "@commonfabric/pattern-language";
      type Row = { text: string; position: Vector<"numbers"> };
      function requestEmbedding(input: EmbeddingRequest<"search">): EmbeddingResult<"search"> {
        return embed(input);
      }
      export function probe() {
        const rows: Row[] = [{ text: "pear", position: toVector([1]) }, { text: "plum", position: toVector([4]) }];
        const fields: TextSearchOptions<Row> = { fields: (row) => [row.text] };
        const exact: TextSearchResult<Row>[] = searchText(rows, "plum", fields);
        const span: SearchSpan = exact[0].spans[0];
        const options: NearestOptions = { metric: "euclidean" };
        const rank: NearestResult<Row>[] = nearest(rows, (row) => row.position, toVector([3]), options);
        return { match: exact[0].row.text, end: span.end, ordered: rank.map(({ row }) => row.text),
          pending: requestEmbedding({ sink: "search", text: "plum" }).pending };
      }
    `,
      { match: "plum", end: 4, ordered: ["plum", "pear"], pending: true },
      {
        probes: [{
          name: "probe",
          inputs: () => ({
            args: [],
            embeddings: [{
              sink: "search",
              text: "plum",
              response: { status: "pending" },
            }],
          }),
        }],
        requiredSections: ["effects"],
      },
    ),
  },
];

/** Enumerates the package's authoring surface and the language's policy types. */
export function declaredAuthoringExports(): ReadonlySet<string> {
  const program = createHarnessProgram(
    'import {} from "@commonfabric/pattern-language";',
  );
  const checker = program.getTypeChecker();
  const module = checker.getSymbolAtLocation(program.getSourceFile("/mod.ts")!);
  if (!module) {
    throw new Error("Pattern language authoring module did not resolve");
  }
  const policyTypes = new Set([
    "Confidential",
    "Integrity",
    "AddIntegrity",
    "RequiresIntegrity",
    "MaxConfidentiality",
    "AuthoredByCurrentUser",
    "RepresentsCurrentUser",
    "AnyOf",
    "ExactCopy",
    "CurrentPrincipal",
    "WriteAuthorizedBy",
  ]);
  return new Set(
    checker.getExportsOfModule(module)
      .filter(({ name, declarations }) =>
        policyTypes.has(name) ||
        declarations?.some((node) =>
          node.getSourceFile().fileName !== "/cfc.ts"
        )
      )
      .map(({ name }) => name),
  );
}

/** Returns the actual named authoring imports used by a fixture. */
export function fixtureAuthoringImports(source: string): ReadonlySet<string> {
  const file = ts.createSourceFile(
    "fixture.tsx",
    source,
    ts.ScriptTarget.Latest,
  );
  return new Set(file.statements.flatMap((node) => {
    if (
      !ts.isImportDeclaration(node) ||
      !ts.isStringLiteral(node.moduleSpecifier) ||
      node.moduleSpecifier.text !== "@commonfabric/pattern-language"
    ) return [];
    const imports = node.importClause?.namedBindings;
    return imports && ts.isNamedImports(imports)
      ? imports.elements.map(({ name, propertyName }) =>
        (propertyName ?? name).text
      )
      : [];
  }));
}
