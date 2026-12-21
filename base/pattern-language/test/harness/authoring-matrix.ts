/** Public authoring exports covered by executable fixtures. */

import ts from "typescript";

import { unavailable } from "@commonfabric/pattern-language";

import { admitted, type FixtureCase, rejected } from "./fixtures.ts";
import { fixtureView } from "./plain-module.ts";
import { createHarnessProgram } from "./program.ts";

interface AuthoringCase {
  readonly exports: string;
  readonly test: FixtureCase;
}

/** Each defined authoring export has a fixture at its public import site. */
export const authoringMatrix: readonly AuthoringCase[] = [
  {
    exports: "AdmitsSender",
    test: admitted(
      `
      import { type AdmitsSender, handler, pattern, type PatternState, type Verb } from "@commonfabric/pattern-language";
      type State = { count: number };
      type Event = { amount: number };
      const add = handler<AdmitsSender<Event>, State>(({ amount }, state) => {
        state.count += amount;
      });
      export const probe = pattern((state: PatternState<State>) => {
        const send: Verb<Event> = add(state);
        return { send };
      });
      `,
      { count: 5 },
      {
        probes: [{
          name: "probe",
          inputs: () => ({ args: [{ count: 2 }] }),
          observe: ({ probe }, ...args) => {
            if (typeof probe !== "function") throw new Error("Missing probe");
            probe(...args).send({ amount: 3 });
            return args[0];
          },
        }],
      },
    ),
  },
  {
    exports:
      "PerSpace PerUser PerSession Default Kept Statement Principal Collection PatternState PatternContext HandlerContext Verb PatternRef Pattern handler pattern UI JSX",
    test: admitted(
      `
      import {
        pattern, handler, UI, type Collection, type Default, type HandlerContext,
        type JSX, type Kept, type Pattern, type PatternContext, type PatternRef,
        type PatternState, type PerSession, type PerSpace, type PerUser, type Principal,
        type Statement, type Verb,
      } from "@commonfabric/pattern-language";
      interface Note extends Statement { title: string }
      interface State {
        notes: PerSpace<Note[]>;
        read: PerUser<Default<number, 0>>;
        expired: PerSession<Default<boolean, false>>;
      }
      const select = handler<number, State>((event, state, context: HandlerContext) => {
        state.read = event + context.utcDay;
        state.expired = true;
      });
      type Output = { update: Verb<number>; day: number; titles: string[] };
      const probe: Pattern<State, Output> = pattern<State, Output>((state: PatternState<State>, context: PatternContext) => {
        const issuer: Principal = context.viewer;
        const collection: Collection<Note> = state.notes;
        const titles: Kept<{ title: string }[]> = state.notes.map(({ title }) => ({ title }));
        const notes = collection.filter((note) => note.issuer === issuer);
        const view: JSX.Element = <p>{state.expired ? state.read : "active"}</p>;
        return { update: select(state), day: context.utcDay, titles: notes.map(({ title }) => title).filter((title) => titles.some((row) => row.title === title)), [UI]: view };
      });
      export const view: PatternRef<State, Output> = probe;
    `,
      {
        day: 3,
        titles: ["visible"],
        before: { tag: "p", props: { children: "active" } },
        after: { tag: "p", props: { children: 7 } },
      },
      {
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
            const initial = view(...args);
            initial.update(4, args[1]);
            return {
              day: initial.day,
              titles: initial.titles,
              before: fixtureView(initial),
              after: fixtureView(view(...args)),
            };
          },
        }],
      },
    ),
  },
  {
    exports: "Wish",
    test: admitted(
      `
      import { pattern, type Wish, type PatternState } from "@commonfabric/pattern-language";
      interface Input { fruit: Wish<string, "home", "fruit"> }
      export const view = pattern((state: PatternState<Input>) => ({ picked: state.fruit }));
      `,
      "Pear",
      {
        probes: [{
          name: "supplied binding",
          inputs: () => ({ args: [{ fruit: "Pear" }] }),
          observe: ({ view }, ...args) => {
            if (typeof view !== "function") {
              throw new Error("Missing authoring fixture export");
            }
            return view(...args).picked;
          },
        }],
      },
    ),
  },
  {
    exports: "Writable",
    test: admitted(
      `
      import { handler, pattern, type Writable } from "@commonfabric/pattern-language";
      type State = { count: Writable<number> };
      const set = handler<number, State>((value, { count }) => { count.set(value); });
      export const probe = pattern<State>((state) => ({ count: state.count.get(), set: set(state) }));
    `,
      [3, 7],
      {
        probes: [{
          name: "probe",
          inputs: () => {
            let value = 3;
            return {
              args: [{
                count: {
                  get: () => value,
                  set: (next: number) => {
                    value = next;
                  },
                },
              }],
            };
          },
          observe: ({ probe }, state) => {
            if (typeof probe !== "function") {
              throw new Error("Missing writable reference pattern");
            }
            const initial = probe(state);
            initial.set(7);
            return [initial.count, probe(state).count];
          },
        }],
      },
    ),
  },
  {
    exports: "Members InstanceRef InterfaceRow",
    test: admitted(
      `
      import { isUnavailable, pattern, type Members, type InstanceRef, type InterfaceRow } from "@commonfabric/pattern-language";
      type Card = { title: string };
      export const probe = pattern<{ cards: Members<Card> }>((state) => ({
        titles: state.cards.map((card: InstanceRef<Card>) => {
          const row: InterfaceRow<Card> = card;
          return isUnavailable(row.title) ? "hidden" : row.title;
        }),
      }));
    `,
      { titles: ["visible", "hidden"] },
      {
        probes: [{
          name: "probe",
          inputs: () => ({
            args: [{
              cards: [{ title: "visible" }, {
                title: unavailable({ reason: "refused" }),
              }],
            }],
          }),
        }],
      },
    ),
  },
  {
    exports: "PerRowRef",
    test: admitted(
      `
      import { pattern, UI, type PerRowRef, type PerSpace } from "@commonfabric/pattern-language";
      type CardInput = { title: string };
      type Note = { title: string; card: PerRowRef<CardInput, {}> };
      export const Short = pattern<CardInput>((input) => ({ [UI]: <p>{input.title}</p> }));
      export const Long = pattern<CardInput>((input) => ({ [UI]: <div>{input.title}</div> }));
      export const probe = pattern<{ notes: PerSpace<Note[]> }>((state) => ({
        [UI]: <section>{state.notes.map((row) => <row.card title={row.title} />)}</section>,
      }));
    `,
      {
        tag: "section",
        props: {
          children: [
            { tag: "p", props: { children: "first" } },
            { tag: "div", props: { children: "second" } },
          ],
        },
      },
      {
        probes: [{
          name: "probe",
          observe: ({ probe, Short, Long }) => {
            if (typeof probe !== "function") {
              throw new Error("Missing per-row reference pattern");
            }
            return fixtureView(probe({
              notes: [{ title: "first", card: Short }, {
                title: "second",
                card: Long,
              }],
            }));
          },
        }],
      },
    ),
  },
  {
    exports:
      "Available Unavailable UnavailableReason unavailable isUnavailable isReady isPending isSyncing isRefused hasError isObsolete",
    test: admitted(
      `
      import { unavailable, isUnavailable, isReady, isPending, isSyncing, isRefused, hasError, isObsolete,
        type Available, type Unavailable, type UnavailableReason } from "@commonfabric/pattern-language";
      export function probe() {
        const reason: UnavailableReason = { reason: "pending" };
        const pending: Unavailable<"pending"> = unavailable(reason);
        const visible: Available<number> = 3;
        return [
          isUnavailable(visible), isReady(visible), isPending(pending),
          isSyncing(unavailable({ reason: "syncing" })), isRefused(unavailable({ reason: "refused" })),
          hasError(unavailable({ reason: "error", kind: "unreadable", message: "unreadable" })),
          isObsolete(unavailable({ reason: "obsolete" })),
        ];
      }
    `,
      [false, true, true, true, true, true, true],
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
      "Confidential Integrity AddIntegrity RequiresIntegrity MaxConfidentiality AuthoredByCurrentUser RepresentsCurrentUser ExactCopy CurrentPrincipal WriteAuthorizedBy",
    test: admitted(
      `
      import {
        type Confidential, type Integrity, type AddIntegrity, type RequiresIntegrity,
        type MaxConfidentiality, type AuthoredByCurrentUser, type RepresentsCurrentUser,
        type ExactCopy, type CurrentPrincipal, type WriteAuthorizedBy,
        cfcAtom, handler, pattern,
      } from "@commonfabric/pattern-language";
      const evidence = [cfcAtom.user("did:example:reader")] as const;
      type Actor = { type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal };
      type Other = { type: "https://commonfabric.org/cfc/atom/User"; subject: "did:example:other" };
      const setCount = handler<number, { count: number }>((event, state) => { state.count = event; });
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
      export const probe = pattern<Input, { count: number; text: string }>(
        (state) => ({ count: state.count, text: state.text }),
      );
    `,
      { count: 7, text: "visible" },
      {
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
    exports: "AnyOf",
    test: rejected(`
      import { cfcAtom, pattern, type AnyOf, type Confidential } from "@commonfabric/pattern-language";
      const tasters = [cfcAtom.user("did:example:taster-a"), cfcAtom.user("did:example:taster-b")] as const;
      type Recipe = { text: Confidential<string, readonly [AnyOf<typeof tasters>]> };
      export const probe = pattern<Recipe>((state) => ({ text: state.text }));
    `),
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
      },
    ),
  },
];

/** Includes plain-only probes alongside the native agreement corpus. */
export const plainAuthoringMatrix: readonly AuthoringCase[] = [
  ...authoringMatrix,
  {
    exports: "guest",
    test: admitted(
      `
      import type { guest } from "@commonfabric/pattern-language";
      interface Contract { inputs: { count: number }; verbs: { add: { by: number } }; self: {} }
      type Board = ReturnType<typeof guest<Contract>>;
      export function probe() {
        const props: Parameters<Board>[0] = {
          count: 3, onAdd: (event: { by: number }) => event.by, self: true, title: "Board",
        };
        return props.count;
      }
      `,
      3,
    ),
  },
  {
    exports:
      "AllowListingSkip RequiresMemberIntegrity RequiresOwner UserRole listWithSkip requireIntegrity",
    test: admitted(
      `
      import { type AllowListingSkip, type RequiresMemberIntegrity, type RequiresOwner,
        type UserRole, listWithSkip, requireIntegrity } from "@commonfabric/pattern-language";
      type Evidence = readonly [UserRole<"owner">];
      type Row = RequiresMemberIntegrity<{ title: string }, "title", "name", Evidence>;
      export function probe(rows: AllowListingSkip<RequiresOwner<Row[]>>) {
        return listWithSkip(rows).map(row => requireIntegrity<Evidence>(row.title));
      }
      `,
      ["visible"],
      {
        probes: [{
          name: "probe",
          inputs: () => ({
            args: [[{ title: "visible" }]],
            integrityGuard: (value) => value === "visible",
          }),
        }],
      },
    ),
  },
  {
    exports: "Anchor BlobRef FieldAnchors Text TextChange TextRange",
    test: admitted(
      `
      import type { Anchor, BlobRef, FieldAnchors, Text, TextChange, TextRange } from "@commonfabric/pattern-language";
      export function probe(document: Text, file: BlobRef, positions: FieldAnchors) {
        const anchor: Anchor = document.anchor(2);
        const range: TextRange = { from: anchor.offset, to: positions.get("end") ?? anchor.offset };
        const change: TextChange = { ...range, insert: file.type };
        return change;
      }
      `,
      { from: 2, to: 5, insert: "text/plain" },
      {
        probes: [{
          name: "probe",
          inputs: () => ({
            args: [{ anchor: (offset: number) => ({ offset }) }, {
              type: "text/plain",
            }, new Map([["end", 5]])],
          }),
        }],
      },
    ),
  },
  {
    exports: "Profile",
    test: admitted(
      `
      import type { Profile } from "@commonfabric/pattern-language";
      export function probe(profile: Profile) {
        return profile.displayName;
      }
      `,
      "Ada",
      {
        probes: [{
          name: "probe",
          inputs: () => ({
            args: [{ principal: {}, displayName: "Ada" }],
          }),
        }],
      },
    ),
  },
  {
    exports: "UIterminal UIswift UIandroid UIwidget UIgpu",
    test: admitted(
      `
      import { UI, UIterminal, UIswift, UIandroid, UIwidget, UIgpu } from "@commonfabric/pattern-language";
      export function probe() {
        const page = {
          [UI]: "web",
          [UIterminal]: "terminal",
          [UIswift]: "swift",
          [UIandroid]: "android",
          [UIwidget]: "widget",
          [UIgpu]: "gpu",
        };
        return [page[UI], page[UIterminal], page[UIswift], page[UIandroid], page[UIwidget], page[UIgpu]];
      }
      `,
      ["web", "terminal", "swift", "android", "widget", "gpu"],
      { probes: [{ name: "probe", inputs: () => ({ args: [] }) }] },
    ),
  },
  {
    exports: "Opened RowRef TITLE open",
    test: admitted(
      `
      import { open, TITLE, type Opened, type RowRef } from "@commonfabric/pattern-language";
      export function probe(room: RowRef & { title: string }) {
        const opened: Opened<RowRef & { title: string }> = open(room);
        const page = { [TITLE]: opened.title };
        return page[TITLE];
      }
      `,
      "Rooms",
      {
        probes: [{
          name: "probe",
          inputs: () => ({
            args: [{ title: "Rooms" }],
          }),
        }],
      },
    ),
  },
];

/** Declarations that need host support or a separate fixture context. */
export const excludedAuthoringExports = new Map<string, string>([
  ...excluded(
    "agent anchorsOf fetch fetchJson fetchText generateObject generateText llmDialog once",
    "Host operations declared without a JavaScript implementation",
  ),
  ...excluded(
    "Presence members myRole onInsert present principalOf",
    "Presence, viewer, member list and row label fixtures in plain-eval and members tests",
  ),
  ...excluded(
    "CFC_ATOM_TYPE CFC_CANONICAL_ALIAS_NAMES CFC_CONCEPT_KIND CFC_FUSE_ATOM_CLASS CFC_RUNTIME_SUBJECT CfcCanonicalAliasName",
    "CFC registry metadata is type-only in the authoring module",
  ),
  ...excluded(
    "Cfc CfcStamp CfcJsonValue CfcJsonArray CfcAtom CfcAtomObject",
    "CFC representation types for constructing authoring helpers",
  ),
  ...excluded(
    "CfcBoundaryContextAtom CfcBuiltinAtom CfcCaveatAssessmentAtom CfcCaveatAtom CfcCaveatScreenedAtom CfcConceptAtom CfcDisclaimerAttachedAtom CfcDisclosureAcknowledgedAtom CfcDisclosureRenderedAtom CfcExpiresAtom CfcExternalFetchSource CfcExternalIngestAtom CfcFetchExternalIngestAtom CfcHasRoleAtom CfcInjectionSafeAtom CfcModulePolicyRefAtom CfcNamedPolicyRefAtom CfcNetworkProvenanceAtom CfcPersonalSpaceAtom CfcPolicyRefAtom CfcPolicySubjectCommitment CfcPromptSlotBoundAtom CfcPromptSlotInfluenceAtom CfcPromptSlotRunManifest CfcResourceAtom CfcSpaceAtom CfcUrlFetchExternalIngestAtom CfcUserAtom CfcUserSurfaceInputAtom CfcVouchedChannelExternalIngestAtom",
    "CFC atom representation types behind cfcAtom constructors",
  ),
  ...excluded(
    "CfcExchangeRuleAuthoringInput CfcExchangeRuleDeclaration CfcExchangeRulesDeclaration CfcHasRolePattern CfcPatternString CfcPatternVariable CfcThisPolicyModuleIdentityPattern CfcThisPolicyPattern CfcThisPolicySubjectPattern CfcUserPattern THIS_POLICY cfcPattern exchangeRule exchangeRules v PolicyOf Reclassified",
    "CFC policy-module exchange authoring and reclassification",
  ),
  ...excluded(
    "Ref RefValue PathValue Projection ProjectionOf ProjectionPath",
    "CFC schema projection helpers for the cell-based authoring API",
  ),
  ...excluded(
    "TrustedActionUiContract TrustedActionWrite TrustedActionWriteWithIntegrity WritePolicyAnyOf",
    "CFC writer contracts checked by authoring-types.tsx and the native compiler",
  ),
]);

/** Lists the explicitly named exports sharing one exclusion reason. */
function excluded(names: string, reason: string): [string, string][] {
  return names.split(" ").map((name) => [name, reason]);
}

/** Enumerates every export that TypeScript sees at the authoring entry point. */
export function declaredAuthoringExports(): ReadonlySet<string> {
  const program = createHarnessProgram(
    'import {} from "@commonfabric/pattern-language";',
  );
  const checker = program.getTypeChecker();
  const module = checker.getSymbolAtLocation(program.getSourceFile("/mod.ts")!);
  if (!module) {
    throw new Error("Pattern language authoring module did not resolve");
  }
  return new Set(checker.getExportsOfModule(module).map(({ name }) => name));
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
