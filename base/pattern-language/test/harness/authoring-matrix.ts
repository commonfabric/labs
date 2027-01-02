/** Public authoring exports covered by executable fixtures. */

import ts from "typescript";

import {
  admitted,
  type FixtureCase,
  rejected,
  stepped,
  typed,
} from "./fixtures.ts";
import { createHarnessProgram } from "./program.ts";

interface AuthoringCase {
  readonly exports: string;
  readonly test: FixtureCase;
}

/** Each defined authoring export has a fixture at its public import site. */
export const authoringMatrix: readonly AuthoringCase[] = [
  {
    exports: "AdmitsSender",
    test: stepped(
      `
      import { type AdmitsSender, handler, pattern, type PatternState, type Verb } from "@commonfabric/pattern-language";
      type State = { count: number };
      type Event = { amount: number };
      const add = handler<AdmitsSender<Event>, State>(({ amount }, state) => {
        state.count += amount;
      });
      const set = handler<Event, State>(({ amount }, state) => {
        state.count = amount;
      });
      export default pattern((state: PatternState<State>) => {
        const send: Verb<Event> = add(state);
        return { send, set: set(state), count: state.count };
      });
      `,
      `cyd.sends(app.send, { amount: 3 }), ada.sees(app.count, 5),
      cyd.sends(app.set, { amount: 3 }).refused("not-found"), ada.sees(app.count, 5)`,
      { inputs: "{ count: 2 }" },
    ),
  },
  {
    exports:
      "PerSpace PerUser PerSession Default Kept Statement Principal Collection PatternState PatternContext HandlerContext Verb PatternRef Pattern handler pattern UI JSX",
    test: stepped(
      `
      import {
        pattern, handler, UI, type Collection, type Default, type HandlerContext,
        type JSX, type Kept, type Pattern, type PatternContext, type PatternRef,
        type PatternState, type PerSession, type PerSpace, type PerUser, type Principal,
        type Statement, type Verb,
      } from "@commonfabric/pattern-language";
      interface Topic { name: string }
      interface Note extends Statement { topic: Topic; title: string }
      interface State {
        topics: PerSpace<Default<Topic[], []>>;
        notes: PerSpace<Default<Note[], []>>;
        read: PerUser<Default<number, 0>>;
        expired: PerSession<Default<boolean, false>>;
      }
      const file = handler<string, State>((title, state) => {
        const topic = state.topics.at(0);
        if (topic) state.notes.push({ topic, title });
      });
      const open = handler<string, State>((name, state) => { state.topics.push({ name }); });
      const select = handler<number, State>((event, state, context: HandlerContext) => {
        state.read = context.utcDay > 0 ? event : -1;
        state.expired = true;
      });
      type Output = { open: Verb<string>; file: Verb<string>; update: Verb<number>; titles: string[]; read: number; expired: boolean };
      const Fixture: Pattern<State, Output> = pattern<State, Output>((state: PatternState<State>, context: PatternContext) => {
        const issuer: Principal = context.viewer;
        const collection: Collection<Note> = state.notes;
        const titles: Kept<{ title: string }[]> = state.notes.map(({ title }) => ({ title }));
        const notes = collection.filter((note) => note.issuer === issuer);
        const view: JSX.Element = <button type="button" aria-label="state">{state.expired ? String(state.read) : "active"}</button>;
        return { open: open(state), file: file(state), update: select(state), read: state.read, expired: state.expired,
          titles: notes.map(({ title }) => title).filter((title) => titles.some((row) => row.title === title)), [UI]: view };
      });
      export const view: PatternRef<State, Output> = Fixture;
      export default Fixture;
    `,
      `ada.sends(app.open, "topic"), ada.sends(app.file, "visible"), ben.sends(app.file, "other"),
      ada.sees(app.titles, ["visible"]), ben.sees(app.titles, ["other"]),
      ada.sees(control("button", "state").all.textContent, ["active"]),
      ada.sends(app.update, 7),
      ada.sees(control("button", "state").all.textContent, ["7"]),
      tab.sees(app.read, 7), tab.sees(app.expired, false), ben.sees(app.read, 0)`,
    ),
  },
  {
    exports: "Wish",
    test: typed(`
      import { pattern, type Wish, type PatternState } from "@commonfabric/pattern-language";
      interface Input { fruit: Wish<string, "home", "fruit"> }
      export const view = pattern((state: PatternState<Input>) => ({ picked: state.fruit }));
    `),
  },
  {
    exports: "Writable",
    test: stepped(
      `
      import { handler, pattern, type PatternState, type Writable } from "@commonfabric/pattern-language";
      type State = { count: Writable<number> };
      const set = handler<number, State>((value, { count }) => { count.set(value); });
      export default pattern((state: PatternState<State>) => ({ count: state.count.get(), set: set(state) }));
    `,
      `ada.sees(app.count, 3), ada.sends(app.set, 7), ada.sees(app.count, 7)`,
      { inputs: "{ count: 3 }" },
    ),
  },
  {
    exports: "Members InstanceRef InterfaceRow",
    test: typed(`
      import { isUnavailable, pattern, type Members, type InstanceRef, type InterfaceRow } from "@commonfabric/pattern-language";
      type Card = { title: string };
      export const probe = pattern<{ cards: Members<Card> }>((state) => ({
        titles: state.cards.map((card: InstanceRef<Card>) => {
          const row: InterfaceRow<Card> = card;
          return isUnavailable(row.title) ? "hidden" : row.title;
        }),
      }));
    `),
  },
  {
    exports: "PerRowRef",
    test: typed(`
      import { pattern, UI, type PerRowRef, type PerSpace } from "@commonfabric/pattern-language";
      type CardInput = { title: string };
      type Note = { title: string; card: PerRowRef<CardInput, {}> };
      export const Short = pattern<CardInput>((input) => ({ [UI]: <p>{input.title}</p> }));
      export const Long = pattern<CardInput>((input) => ({ [UI]: <div>{input.title}</div> }));
      export const probe = pattern<{ notes: PerSpace<Note[]> }>((state) => ({
        [UI]: <section>{state.notes.map((row) => <row.card title={row.title} />)}</section>,
      }));
    `),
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
    test: typed(`
      import { cfcAtom, hasIntegrity as check, pattern, type Integrity } from "@commonfabric/pattern-language";
      const evidence = [cfcAtom.user("did:example:reader")] as const;
      export const probe = pattern<{ entry: { text: Integrity<string, typeof evidence> } }>(
        ({ entry }) => ({ result: check<typeof evidence>(entry.text) ? entry.text : "hidden" }),
      );
    `),
  },
  {
    exports:
      "Confidential Integrity AddIntegrity RequiresIntegrity MaxConfidentiality AuthoredByCurrentUser AuthoredForCurrentUser RepresentsCurrentUser ExactCopy CurrentPrincipal WriteAuthorizedBy",
    test: typed(`
      import {
        type Confidential, type Integrity, type AddIntegrity, type RequiresIntegrity,
        type MaxConfidentiality, type AuthoredByCurrentUser, type AuthoredForCurrentUser,
        type RepresentsCurrentUser,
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
        delegated: AuthoredForCurrentUser<string>;
        profile: RepresentsCurrentUser<string>;
        copied: ExactCopy<string, readonly ["text"]>;
      }
      export const probe = pattern<Input, { count: number; text: string }>(
        (state) => ({ count: state.count, text: state.text }),
      );
    `),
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
      "toVector Vector nearest NearestOptions NearestResult searchText TextSearchOptions TextSearchResult SearchSpan",
    test: admitted(
      `
      import { toVector, nearest, searchText, type Vector, type NearestOptions, type NearestResult,
        type TextSearchOptions, type TextSearchResult, type SearchSpan } from "@commonfabric/pattern-language";
      type Row = { text: string; position: Vector<"numbers"> };
      export function probe() {
        const rows: Row[] = [{ text: "pear", position: toVector([1]) }, { text: "plum", position: toVector([4]) }];
        const fields: TextSearchOptions<Row> = { fields: (row) => [row.text] };
        const exact: TextSearchResult<Row>[] = searchText(rows, "plum", fields);
        const span: SearchSpan | undefined = exact[0]?.spans[0];
        const options: NearestOptions = { metric: "euclidean" };
        const rank: NearestResult<Row>[] = nearest(rows, (row) => row.position, toVector([3]), options);
        return { match: exact[0]?.row.text ?? "", end: span?.end ?? 0, ordered: rank.map(({ row }) => row.text) };
      }
    `,
      { match: "plum", end: 4, ordered: ["plum", "pear"] },
    ),
  },
  {
    exports: "PatternOptions",
    test: typed(`
      import { pattern, type PatternOptions, type PatternState } from "@commonfabric/pattern-language";
      export const view = pattern(
        (state: PatternState<{ text: string }>) => ({ text: state.text }),
        { runtimeUpdates: "never-relax" } satisfies PatternOptions,
      );
    `),
  },
];

/** Adds the exports whose fixtures the native agreement check leaves out. */
export const allAuthoringMatrix: readonly AuthoringCase[] = [
  ...authoringMatrix,
  {
    exports: "Access",
    test: typed(`
      import { type Access } from "@commonfabric/pattern-language";
      export function probe(act: Access) { return <cf-access value={act}/>; }
    `),
  },
  {
    exports: "sha256",
    test: typed(`
      import { sha256 } from "@commonfabric/pattern-language";
      export function probe(file: { content: Uint8Array }): Uint8Array {
        return sha256(file.content);
      }
    `),
  },
  {
    exports: "parseMail Mail MailAddress MailAttachment",
    test: typed(`
      import { type Mail, type MailAddress, type MailAttachment, parseMail } from "@commonfabric/pattern-language";
      export function probe(raw: Uint8Array): number {
        const mail: Mail = parseMail(raw);
        const senders: MailAddress[] = mail.from;
        const files: MailAttachment[] = mail.attachments;
        return senders.length + files.length;
      }
    `),
  },
  {
    exports: "htmlToMarkdown",
    test: typed(`
      import { htmlToMarkdown } from "@commonfabric/pattern-language";
      export function probe(page: { html: string }): string {
        return htmlToMarkdown(page.html);
      }
    `),
  },
  {
    exports: "embed EmbeddingRequest EmbeddingResult",
    test: typed(`
      import { embed, type EmbeddingRequest, type EmbeddingResult } from "@commonfabric/pattern-language";
      export function probe(input: EmbeddingRequest<"search">): EmbeddingResult<"search"> {
        return embed(input);
      }
    `),
  },
  {
    exports: "guest",
    test: typed(`
      import type { guest } from "@commonfabric/pattern-language";
      interface Contract { inputs: { count: number }; verbs: { add: { by: number } }; self: {} }
      type Board = ReturnType<typeof guest<Contract>>;
      export function probe() {
        const props: Parameters<Board>[0] = {
          count: 3, onAdd: (event: { by: number }) => event.by, self: true, title: "Board",
        };
        return props.count;
      }
    `),
  },
  {
    exports:
      "AllowListingSkip RequiresMemberIntegrity RequiresOwner UserRole listWithSkip requireIntegrity",
    test: typed(`
      import { type AllowListingSkip, type RequiresMemberIntegrity, type RequiresOwner,
        type UserRole, listWithSkip, requireIntegrity } from "@commonfabric/pattern-language";
      type Evidence = readonly [UserRole<"owner">];
      type Row = RequiresMemberIntegrity<{ title: string }, "title", "name", Evidence>;
      export function probe(rows: AllowListingSkip<RequiresOwner<Row[]>>) {
        return listWithSkip(rows).map(row => requireIntegrity<Evidence>(row.title));
      }
    `),
  },
  {
    exports: "Anchor BlobRef FieldAnchors Text TextChange TextRange",
    test: typed(`
      import type { Anchor, BlobRef, FieldAnchors, Text, TextChange, TextRange } from "@commonfabric/pattern-language";
      export function probe(document: Text, file: BlobRef, positions: FieldAnchors) {
        const anchor: Anchor = document.anchor(2);
        const range: TextRange = { from: anchor.offset, to: positions.get("end") ?? anchor.offset };
        const change: TextChange = { ...range, insert: file.type };
        return change;
      }
    `),
  },
  {
    exports: "Profile",
    test: typed(`
      import type { Profile } from "@commonfabric/pattern-language";
      export function probe(profile: Profile) {
        return profile.displayName;
      }
    `),
  },
  {
    exports: "Opened RowRef TITLE open",
    test: typed(`
      import { open, TITLE, type Opened, type RowRef } from "@commonfabric/pattern-language";
      export function probe(room: RowRef & { title: string }) {
        const opened: Opened<RowRef & { title: string }> = open(room);
        const page = { [TITLE]: opened.title };
        return page[TITLE];
      }
    `),
  },
  {
    exports: "createSpace",
    test: typed(`
      import { createSpace, type Default, type InstanceRef, pattern, type PatternState } from "@commonfabric/pattern-language";
      const Room = pattern((state: PatternState<{ seats: Default<number, 0> }>) => ({ seats: state.seats }));
      const Listing = pattern(({ title }: { title: string }) => ({ title }));
      export function probe(): InstanceRef<{ seats: number }> {
        // @ts-expect-error A new space has no title to give.
        createSpace(Listing);
        return createSpace(Room);
      }
    `),
  },
  {
    exports: "Principal space",
    test: typed(`
      import { type Principal, space } from "@commonfabric/pattern-language";
      export function probe(person: Principal) {
        space().give(person, "owner");
        space().give("everyone", "reader");
        // @ts-expect-error Everyone cannot be an owner.
        space().give("everyone", "owner");
        space().take(person);
        space().take("everyone");
        space().leave();
        space().delete();
      }
    `),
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
    "Presence, viewer, member list and row label reads checked by the native compiler and executor tests",
  ),
  ...excluded(
    "decode",
    "Its check of the written type is in the plan, and the executor tests cover it",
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
    "CommandByAction TrustedActionUiContract TrustedActionWrite TrustedActionWriteWithIntegrity WritePolicyAnyOf",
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
