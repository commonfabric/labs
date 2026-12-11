/** Lowers the local JSX template subset into scalar bindings over authorized output. */

import ts from "typescript";
import { templateParts } from "./string-template.ts";
import { basename } from "@std/path";
import type { ChildPath } from "./child-sites.ts";

type Scalar = string | number | boolean | null;
type Value =
  | Scalar
  | { slot: string }
  | { childInput: string }
  | { parent: string }
  | { recordField: string }
  | { root: string }
  | { match: string }
  | { index: true }
  | { editorActive: true }
  | { op: "viewerIs"; value: Value }
  | { op: "viewerCanWrite" }
  | { op: "scopeLabel"; base: string; unnamedRoom: string }
  | { op: "attachmentDirectoryAvailable" }
  | { op: "relatedIsSelected"; key: Value }
  | { op: "relatedRootKey" }
  | { op: "relatedRootText"; collection: string; field: string }
  | { op: "relatedHasKey"; collection: string; field: string; key: Value }
  | { op: "textExcerpt"; value: Value; limit: number }
  | {
    op: "hasProjectedKey" | "projectedKeyCount";
    rows: Value;
    field: string;
    key: Value;
  }
  | { op: "firstProjectedBoolean"; rows: Value; field: string }
  | { op: "principalBadge"; value: Value }
  | {
    op:
      | "not"
      | "and"
      | "eq"
      | "if"
      | "add"
      | "get"
      | "coalesce"
      | "stringSlice";
    args: Value[];
  }
  | { op: "some"; array: Value; test: Value }
  | { op: "sumRows"; array: Value; fields: string[] }
  | { op: "itemState"; field: "active" | "loading" | "ready" | "error" | "key" }
  | {
    op: "itemValue";
    field: string;
    type: "text" | "integer" | "boolean" | "dateTime" | "present";
    projection?: string;
  }
  | { op: "referenceState"; mode: "linked" | "choices" }
  | { op: "windowState"; field: "hasRows" | "more" | "fewer" }
  | { op: "searchState"; field: "query" | "active" | "ready" | "hasMatches" }
  | { op: "calendarField"; field: "date" | "timezone" }
  | { op: "civilDate"; value: Value; style: "full" | "medium" };

type ActionArgument = Value | { recordArg: Record<string, ActionArgument> } | {
  arrayArg: ActionArgument[];
};

export type TemplateNode =
  | Value
  | {
    tag: string;
    attrs: Record<string, Value>;
    children: TemplateNode[];
    action?: {
      verb: string;
      args: Record<string, ActionArgument>;
      local?: true;
      activation?: "browser";
    };
    field?: string;
    input?: { verb: string; arg: string };
  }
  | {
    rows:
      | { slot: string }
      | { root: string }
      | { searchHits: true }
      | { windowRows: true }
      | { referenceRows: "linked" | "choices" }
      | ItemChildren
      | GroupedChoices
      | ScopedRows;
    searchFields?: Record<string, SearchField>;
    parentField?: string;
    placementField?: string;
    order?: { slot: string };
    textKey?: string;
    key: "$key";
    item: TemplateNode;
  }
  | { presentation: "fabrichat" | "topics"; children: TemplateNode[] }
  | {
    child: {
      site: string;
      path?: ChildPath;
      siteId?: string;
      collection: string;
      verb: string;
      additionalVerbs?: string[];
      referenceVerbs?: string[];
      owner: string;
      inputTypes?: Record<string, "string" | "integer" | "boolean">;
      state?: {
        relation: string;
        defaults: Record<string, Scalar>;
        perUser?: true;
      };
    };
    inputs?: Record<string, Value>;
    item: TemplateNode;
  }
  | { test: Value; yes: TemplateNode[]; no: TemplateNode[] }
  | { effectText: string }
  | { effectRecord: string; children: TemplateNode[] }
  | { effectDialog: string; prompt: string; clear?: string; stop?: true };

function localLink(value: Value): boolean {
  if (typeof value === "string") return value.startsWith("#");
  if (!value || typeof value !== "object" || !("args" in value)) return false;
  if (value.op === "add") return localLink(value.args[0]);
  return value.op === "if" && localLink(value.args[1]) &&
    localLink(value.args[2]);
}

type Input = { type: string; required: boolean };
type ItemChildKind =
  | "text"
  | "dateTime"
  | "self"
  | "manage"
  | "integer"
  | "httpUrl";
type ItemChildSource = {
  projection: string;
  collection: string;
  key: string;
  permission?: string;
  fields: Record<string, readonly [string, ItemChildKind]>;
};
type ItemChildren = {
  op: "itemChildren" | "itemPreview" | "itemLocal";
  sources: ItemChildSource[];
  pageSize: number;
  empty: string;
};
type ScopedRows = {
  op: "scopedRows";
  rows: Value;
  context: "view" | "related";
  test: Value;
};
type GroupedChoices = {
  op: "groupedChoices";
  collection: string;
  groupField: string;
  group: Value;
  valueField: string;
  choices: string[];
  mode: "present" | "available";
  context: "view" | "related";
};
const groupedFields = ["$key", "group", "value", "count", "mine"];
type SearchField = readonly [string, string, "text" | "count" | "dateTime"];
const baseSearchFields = [
  "$key",
  "title",
  "body",
  "excerpt",
  "position",
  "score",
  "itemKey",
];

const textInput = { type: "string", required: true };
type PresentationRows = Record<string, {
  optional?: true;
  fields: Record<string, "boolean" | "number" | "principal" | "string">;
}>;

const presentations = {
  fabrichat: {
    rows: {
      messages: {
        fields: {
          $key: "string",
          issuer: "principal",
          text: "string",
          replyTo: "string",
        },
      },
      mainReplies: { optional: true, fields: { $key: "string" } },
      messageEdits: { optional: true, fields: { messageId: "string" } },
      reactions: {
        optional: true,
        fields: { messageId: "string", emoji: "string", issuer: "principal" },
      },
      replyPlacement: { optional: true, fields: { alsoToMain: "boolean" } },
    } satisfies PresentationRows,
    fields: [
      "room",
      "hasMessages",
      "threads",
      "messageLabel",
      "threadPanel",
      "hasFileDirectory",
      "messageEdits",
      "selectedMessageEdits",
    ],
    actions: {
      toggleReply: { args: { row: textInput } },
      toggleReactionPicker: { args: { row: textInput } },
    },
  },
  topics: {
    rows: {
      topics: {
        fields: {
          $key: "string",
          title: "string",
          body: "string",
          number: "number",
        },
      },
      references: { fields: { sourceId: "string", targetId: "string" } },
    } satisfies PresentationRows,
    fields: [
      "detailScreen",
      "searchQuery",
      "searching",
      "searchNotice",
      "topicNotice",
      "emptyNotice",
      "hasTopics",
      "moreCards",
      "fewerCards",
      "rows",
      "detail",
    ],
    actions: {
      searchTopics: { args: { query: textInput } },
      clearTopicSearch: { args: {} },
      showMoreCards: { args: {} },
      showFewerCards: { args: {} },
      openTopic: { args: { row: textInput } },
    },
  },
};

const allowedTags = new Set([
  "a",
  "article",
  "button",
  "cf-button",
  "cf-checkbox",
  "cf-input",
  "details",
  "div",
  "form",
  "h2",
  "h3",
  "input",
  "label",
  "li",
  "ol",
  "option",
  "p",
  "section",
  "select",
  "span",
  "summary",
  "textarea",
]);
const allowedAttribute =
  /^(?:aria-[a-z-]+|data-[a-z-]+|class|id|type|href|name|value|disabled|required|maxlength|max|role|target|rel)$/;

type Refuse = (node: ts.Node, message: string) => never;

export function lowerTemplate(
  input: ts.Expression,
  outputs: ReadonlyMap<string, ts.Type>,
  checker: ts.TypeChecker,
  libraryMethod: (call: ts.CallExpression, name: string) => boolean,
  verbs: Record<string, { args: Record<string, Input> }>,
  typedInputs: Readonly<Record<string, Record<string, unknown>>>,
  intrinsic: (node: ts.Identifier, name: string) => boolean,
  symbol: (node: ts.Node) => ts.Symbol,
  refuse: Refuse,
  eventSymbols: ReadonlyMap<ts.Symbol, string>,
  useChild: (child: ts.Symbol) => void,
  emptyVerbs: ReadonlySet<string>,
  loopbackVerbs: ReadonlyMap<string, string | undefined>,
  recordVerbs: ReadonlyMap<
    string,
    Readonly<Record<string, "string" | "number" | "boolean">>
  >,
  publicSearch: boolean,
  activityPaging: boolean,
  itemRoute: boolean,
  itemFields: readonly string[] | undefined,
  detailActivity: string | undefined,
  itemArchive: { output: string; fields: string[] } | undefined,
  searchArchive: { output: string; fields: string[] } | undefined,
  discussionActivity: string | undefined,
  publicReferences: boolean,
  fieldReference: (
    verb: string,
    owner: string,
    collection: string,
    hasState: boolean,
  ) => boolean,
  itemWindow:
    | { output: string; collection: string; fields: string[] }
    | undefined,
  editedWindow: { output: string; collection: string } | undefined,
  proseReferences: boolean,
): TemplateNode[] {
  if (
    !ts.isCallExpression(input) || !ts.isIdentifier(input.expression) ||
    !intrinsic(input.expression, "template") ||
    (input.arguments.length !== 1 && input.arguments.length !== 2)
  ) {
    return refuse(input, "Use template with one authored JSX callback");
  }
  const kind = input.arguments.length === 2 ? input.arguments[0] : undefined;
  if (
    kind && (!ts.isStringLiteral(kind) ||
      (kind.text !== "fabrichat" && kind.text !== "topics"))
  ) {
    return refuse(kind, "Use a supported built-in presentation adapter");
  }
  const presentation = kind
    ? (kind as ts.StringLiteral).text as keyof typeof presentations
    : undefined;
  const adapter = presentation ? presentations[presentation] : undefined;
  const local: Record<string, { args: Record<string, Input> }> =
    adapter?.actions ?? {};
  const actions = { ...verbs, ...local };
  const streamBindings = new Set<string>();
  let itemChildrenBound = false;
  const itemSourceModes = new Map<string, ItemChildren["op"]>();
  const callback = input.arguments.at(-1)!;
  if (
    !ts.isArrowFunction(callback) || ts.isBlock(callback.body) ||
    callback.parameters.length !== 2 ||
    !ts.isIdentifier(callback.parameters[0].name) ||
    !ts.isIdentifier(callback.parameters[1].name)
  ) {
    return refuse(
      callback,
      "Use a JSX template callback with projected values and bound verbs",
    );
  }
  const parameters = checker.getTypeAtLocation(callback.parameters[0]);
  if (parameters.flags & (ts.TypeFlags.Any | ts.TypeFlags.Unknown)) {
    return refuse(
      callback.parameters[0],
      "Declare the template projection type",
    );
  }
  if (adapter) {
    const expectedTypes = {
      boolean: checker.getBooleanType(),
      number: checker.getNumberType(),
      string: checker.getStringType(),
    };
    const requirements: PresentationRows = adapter.rows;
    for (const [name, { optional, fields }] of Object.entries(requirements)) {
      const actual = outputs.get(name);
      if (!actual && optional) continue;
      const row = actual && checker.isArrayType(actual)
        ? checker.getTypeArguments(actual as ts.TypeReference)[0]
        : undefined;
      for (const [field, kind] of Object.entries(fields)) {
        const property = row && checker.getPropertyOfType(row, field);
        const type = property &&
          checker.getTypeOfSymbolAtLocation(property, callback.parameters[0]);
        const branded = type?.aliasSymbol?.declarations?.[0];
        if (
          !type || (type.flags & ts.TypeFlags.Any) ||
          !(kind === "principal"
            ? branded && ts.isTypeAliasDeclaration(branded) &&
              intrinsic(branded.name, "Principal")
            : checker.isTypeAssignableTo(type, expectedTypes[kind]))
        ) {
          return refuse(
            input,
            `The presentation requires projected ${name} rows with ${field}: ${kind}`,
          );
        }
      }
    }
  }
  // Adapter fields belong to the generated client model. The backing
  // projection is checked above and the callback uses the adapter overload.
  for (const property of checker.getPropertiesOfType(parameters)) {
    const actual = outputs.get(property.getName());
    const declared = checker.getTypeOfSymbolAtLocation(
      property,
      callback.parameters[0],
    );
    if (
      adapter
        ? !adapter.fields.includes(property.getName())
        : !actual || !checker.isTypeAssignableTo(actual, declared)
    ) {
      return refuse(
        callback.parameters[0],
        "Template values must match the exported projection types",
      );
    }
  }
  const model = symbol(callback.parameters[0].name);
  const boundVerbs = symbol(callback.parameters[1].name);

  type Scope = {
    current: ts.Symbol;
    index?: ts.Symbol;
    model?: ts.Symbol;
    parent?: ts.Symbol;
    record?: Readonly<Record<string, "string" | "number" | "boolean">>;
    candidate?: ts.Symbol;
    textForm?: string;
    collection?: string;
    searchHit?: Readonly<Record<string, SearchField>>;
    itemChildren?: ReadonlySet<string>;
    itemChildUrls?: ReadonlySet<string>;
    child?: {
      verbs: ts.Symbol;
      methods: Map<string, string>;
      owner: string;
      forwarded?: true;
      inputs?: { parameter: ts.Symbol; fields: ReadonlySet<string> };
    };
  };

  function scalar(expression: ts.Expression, scope: Scope): Value {
    if (ts.isParenthesizedExpression(expression)) {
      return scalar(expression.expression, scope);
    }
    if (ts.isTemplateExpression(expression)) {
      const [head, ...parts] = templateParts(
        expression,
        checker,
        (part) => scalar(part, scope),
        refuse,
      );
      return parts.reduce<Value>(
        (left, right) => ({ op: "add", args: [left, right] }),
        head,
      );
    }
    if (ts.isNoSubstitutionTemplateLiteral(expression)) return expression.text;
    if (
      ts.isPrefixUnaryExpression(expression) &&
      expression.operator === ts.SyntaxKind.MinusToken &&
      ts.isNumericLiteral(expression.operand) &&
      Number.isSafeInteger(Number(expression.operand.text))
    ) {
      return -Number(expression.operand.text);
    }
    if (
      ts.isCallExpression(expression) &&
      ts.isPropertyAccessExpression(expression.expression) &&
      libraryMethod(expression, "slice") &&
      checker.isTypeAssignableTo(
        checker.getTypeAtLocation(expression.expression.expression),
        checker.getStringType(),
      )
    ) {
      if (
        expression.arguments.length > 2 ||
        !expression.arguments.every((offset) =>
          checker.isTypeAssignableTo(
            checker.getTypeAtLocation(offset),
            checker.getNumberType(),
          )
        )
      ) {
        return refuse(
          expression,
          "Slice text with an optional start and end position",
        );
      }
      return {
        op: "stringSlice",
        args: [
          scalar(expression.expression.expression, scope),
          ...expression.arguments.map((offset) => scalar(offset, scope)),
        ],
      };
    }
    if (ts.isStringLiteral(expression)) return expression.text;
    if (ts.isNumericLiteral(expression)) return Number(expression.text);
    switch (expression.kind) {
      case ts.SyntaxKind.TrueKeyword:
        return true;
      case ts.SyntaxKind.FalseKeyword:
        return false;
      case ts.SyntaxKind.NullKeyword:
        return null;
    }
    if (
      ts.isIdentifier(expression) && scope.index &&
      symbol(expression) === scope.index
    ) {
      return { index: true };
    }
    if (
      ts.isCallExpression(expression) && ts.isIdentifier(expression.expression)
    ) {
      const args = expression.arguments;
      const [first, second] = args;
      if (
        intrinsic(expression.expression, "viewerIs") && args.length === 1 &&
        !scope.record
      ) {
        return { op: "viewerIs", value: scalar(first, scope) };
      }
      if (
        intrinsic(expression.expression, "viewerCanWrite") && !args.length &&
        !scope.record
      ) {
        return { op: "viewerCanWrite" };
      }
      if (intrinsic(expression.expression, "scopeLabel")) {
        if (
          args.length !== 2 || !ts.isStringLiteral(first) ||
          !ts.isStringLiteral(second) ||
          !first.text || !second.text || first.text.length > 80 ||
          second.text.length > 80
        ) {
          return refuse(expression, "Use two nonempty literal scope labels");
        }
        return { op: "scopeLabel", base: first.text, unnamedRoom: second.text };
      }
      if (
        intrinsic(expression.expression, "attachmentDirectoryAvailable") &&
        !args.length
      ) {
        return { op: "attachmentDirectoryAvailable" };
      }
      if (
        intrinsic(expression.expression, "relatedIsSelected") &&
        args.length === 1
      ) {
        return { op: "relatedIsSelected", key: scalar(first, scope) };
      }
      if (
        intrinsic(expression.expression, "selectedRelatedRootKey") &&
        !args.length
      ) {
        return { op: "relatedRootKey" };
      }
      const relatedField =
        intrinsic(expression.expression, "selectedRelatedRootText") ||
        intrinsic(expression.expression, "selectedRelatedHasKey");
      if (relatedField) {
        const membership = intrinsic(
          expression.expression,
          "selectedRelatedHasKey",
        );
        if (
          args.length !== (membership ? 3 : 2) || !ts.isStringLiteral(first) ||
          !outputs.has(first.text) || !ts.isStringLiteral(second)
        ) {
          return refuse(
            expression,
            "Read a declared projected text field of the related view",
          );
        }
        const projection = outputs.get(first.text)!;
        const entry = checker.getIndexTypeOfType(
          projection,
          ts.IndexKind.Number,
        );
        const field = entry && checker.getPropertyOfType(entry, second.text);
        if (
          !field || !field.valueDeclaration ||
          !(checker.getTypeOfSymbolAtLocation(field, field.valueDeclaration)
            .flags & ts.TypeFlags.String)
        ) {
          return refuse(
            expression,
            "Choose a projected text field of this collection",
          );
        }
        return membership
          ? {
            op: "relatedHasKey",
            collection: first.text,
            field: second.text,
            key: scalar(args[2], scope),
          }
          : {
            op: "relatedRootText",
            collection: first.text,
            field: second.text,
          };
      }
      if (intrinsic(expression.expression, "textExcerpt")) {
        const limit = second && ts.isNumericLiteral(second)
          ? Number(second.text)
          : 0;
        if (
          args.length !== 2 || !Number.isInteger(limit) || limit < 1 ||
          limit > 256
        ) {
          return refuse(
            expression,
            "Use a literal text excerpt limit of 1 to 256",
          );
        }
        return { op: "textExcerpt", value: scalar(first, scope), limit };
      }
      if (
        intrinsic(expression.expression, "principalBadge") &&
        args.length === 1 && !scope.record
      ) {
        const principal = scalar(first, scope);
        if (
          !principal || typeof principal !== "object" ||
          !("slot" in principal) || principal.slot !== "issuer"
        ) {
          return refuse(
            first,
            "Display the suffix of the current row's projected principal",
          );
        }
        return { op: "principalBadge", value: principal };
      }
      if (intrinsic(expression.expression, "firstProjectedBoolean")) {
        const rows = args.length === 2 && scalar(first, scope);
        if (
          !rows || typeof rows !== "object" ||
          !("slot" in rows || "root" in rows) ||
          !ts.isStringLiteral(second)
        ) return refuse(expression, "Read a projected boolean");
        return { op: "firstProjectedBoolean", rows, field: second.text };
      }
      if (
        intrinsic(expression.expression, "hasProjectedKey") ||
        intrinsic(expression.expression, "projectedKeyCount")
      ) {
        const rows = args.length === 3 && scalar(first, scope);
        if (
          !rows || typeof rows !== "object" ||
          !("slot" in rows || "root" in rows) ||
          !ts.isStringLiteral(second) ||
          !/^[a-zA-Z_$][a-zA-Z0-9_$-]{0,63}$/.test(second.text)
        ) {
          return refuse(
            expression,
            "Test a projected collection's literal string field",
          );
        }
        return {
          op: intrinsic(expression.expression, "projectedKeyCount")
            ? "projectedKeyCount"
            : "hasProjectedKey",
          rows,
          field: second.text,
          key: scalar(args[2], scope),
        };
      }
      if (intrinsic(expression.expression, "rowEditing")) {
        const key = args.length === 1 && scalar(first, scope);
        if (
          scope.current === model || scope.candidate || scope.child ||
          !key || typeof key !== "object" || !("slot" in key) ||
          key.slot !== "$key"
        ) {
          return refuse(
            expression,
            "Bind local editing to the current projected row key",
          );
        }
        return { editorActive: true };
      }
      if (intrinsic(expression.expression, "sumRows")) {
        if (
          scope.current !== model || scope.candidate || args.length !== 2 ||
          !ts.isArrayLiteralExpression(second) || second.elements.length < 1 ||
          second.elements.length > 8 ||
          !second.elements.every(ts.isStringLiteral)
        ) {
          return refuse(
            expression,
            "Sum projected rows by one to eight literal fields",
          );
        }
        const rows = scalar(first, scope);
        if (!rows || typeof rows !== "object" || !("slot" in rows)) {
          return refuse(first, "Bind a projected row collection");
        }
        const fields = second.elements.map((field) =>
          (field as ts.StringLiteral).text
        );
        if (new Set(fields).size !== fields.length) {
          return refuse(second, "Use each sum field once");
        }
        return { op: "sumRows", array: rows, fields };
      }
      if (intrinsic(expression.expression, "selectedItemState")) {
        if (
          !itemFields || args.length !== 1 || !ts.isStringLiteral(first) ||
          (first.text !== "active" && first.text !== "loading" &&
            first.text !== "ready" && first.text !== "error" &&
            first.text !== "key")
        ) {
          return refuse(
            expression,
            "Read selection state from a declared public item route",
          );
        }
        return { op: "itemState", field: first.text };
      }
      if (intrinsic(expression.expression, "selectedItemValue")) {
        const projection = args[2];
        if (
          !itemFields || args.length < 2 || args.length > 3 ||
          !ts.isStringLiteral(first) || !ts.isStringLiteral(second) ||
          (projection && !ts.isStringLiteral(projection)) ||
          !["text", "integer", "boolean", "dateTime", "present"].includes(
            second.text,
          )
        ) {
          return refuse(
            expression,
            "Read a declared scalar of the selected public item",
          );
        }
        const field = first.text;
        const type = second.text as
          | "text"
          | "integer"
          | "boolean"
          | "dateTime"
          | "present";
        const source = projection?.text;
        const retained = (presentation === "topics" || !presentation) && (
          source === "$item" &&
            (field === "authorship" && type === "text" ||
              (field === "canEdit" || field === "moreMentions" ||
                  field === "moreBacklinks") && type === "boolean" ||
              (field === "bodyParts" || field === "backlinks") &&
                type === "present") ||
          source === "discussion" &&
            (field === "createdAt" && type === "dateTime" ||
              field === "$projection" && type === "present") ||
          source === "webLinks" &&
            (field === "canAdd" || field === "more") && type === "boolean"
        );
        const archived = source !== undefined && (
          type === "present"
            ? itemArchive?.output === source &&
              itemArchive.fields.includes(field)
            : searchArchive?.output === source &&
              searchArchive.fields.includes(field)
        );
        const activity = detailActivity !== undefined &&
          source === detailActivity &&
          (field === "createdAt" && type === "dateTime" ||
            field === "$projection" && type === "present");
        if (
          !retained && !archived && !activity &&
          (source !== undefined || type === "dateTime" || type === "present" ||
            !itemFields.includes(field))
        ) {
          return refuse(
            expression,
            "Read a declared scalar of the selected public item",
          );
        }
        return {
          op: "itemValue",
          field,
          type,
          ...(source && { projection: source }),
        };
      }
      if (intrinsic(expression.expression, "selectedItemReferenceState")) {
        if (
          !publicReferences || !publicSearch || !itemFields ||
          args.length !== 1 ||
          !ts.isStringLiteral(first) ||
          (first.text !== "linked" && first.text !== "choices")
        ) {
          return refuse(
            expression,
            "Read a declared selected-item reference window",
          );
        }
        return { op: "referenceState", mode: first.text };
      }
      if (intrinsic(expression.expression, "publicWindowState")) {
        if (
          !publicSearch || args.length !== 1 || !ts.isStringLiteral(first) ||
          (first.text !== "hasRows" && first.text !== "more" &&
            first.text !== "fewer")
        ) {
          return refuse(
            expression,
            "Read a boolean from the checked public record window",
          );
        }
        return { op: "windowState", field: first.text };
      }
      if (intrinsic(expression.expression, "publicSearchState")) {
        if (
          !publicSearch || args.length !== 1 || !ts.isStringLiteral(first) ||
          (first.text !== "query" && first.text !== "active" &&
            first.text !== "ready" && first.text !== "hasMatches")
        ) {
          return refuse(
            expression,
            "Read a local public search state field from a declared lookup",
          );
        }
        return { op: "searchState", field: first.text };
      }
      if (intrinsic(expression.expression, "calendarField")) {
        if (
          args.length !== 1 || !ts.isStringLiteral(first) ||
          (first.text !== "date" && first.text !== "timezone")
        ) {
          return refuse(
            expression,
            "Bind the authorized calendar date or timezone",
          );
        }
        return { op: "calendarField", field: first.text };
      }
      if (intrinsic(expression.expression, "civilDate")) {
        if (
          args.length !== 2 || !ts.isStringLiteral(second) ||
          (second.text !== "full" && second.text !== "medium")
        ) {
          return refuse(
            expression,
            "Format a civil date using full or medium style",
          );
        }
        return {
          op: "civilDate",
          value: scalar(first, scope),
          style: second.text,
        };
      }
    }
    if (
      ts.isPrefixUnaryExpression(expression) &&
      expression.operator === ts.SyntaxKind.ExclamationToken
    ) {
      return { op: "not", args: [scalar(expression.operand, scope)] };
    }
    if (ts.isBinaryExpression(expression)) {
      const op =
        expression.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken
          ? "and"
          : expression.operatorToken.kind ===
              ts.SyntaxKind.EqualsEqualsEqualsToken
          ? "eq"
          : expression.operatorToken.kind === ts.SyntaxKind.PlusToken
          ? "add"
          : expression.operatorToken.kind ===
              ts.SyntaxKind.QuestionQuestionToken
          ? "coalesce"
          : undefined;
      if (!op) {
        return refuse(
          expression.operatorToken,
          "Unsupported template scalar operation",
        );
      }
      return {
        op,
        args: [scalar(expression.left, scope), scalar(expression.right, scope)],
      };
    }
    if (ts.isConditionalExpression(expression)) {
      return {
        op: "if",
        args: [
          scalar(expression.condition, scope),
          scalar(expression.whenTrue, scope),
          scalar(expression.whenFalse, scope),
        ],
      };
    }
    if (
      ts.isCallExpression(expression) &&
      ts.isPropertyAccessExpression(expression.expression) &&
      expression.expression.name.text === "some" &&
      expression.arguments.length === 1
    ) {
      const array = scalar(expression.expression.expression, scope);
      const predicate = expression.arguments[0];
      if (
        scope.candidate || !array || typeof array !== "object" ||
        !("root" in array || "slot" in array) ||
        !ts.isArrowFunction(predicate) || predicate.parameters.length !== 1 ||
        !ts.isIdentifier(predicate.parameters[0].name) ||
        ts.isBlock(predicate.body)
      ) {
        return refuse(
          expression,
          "Test one projected collection with a scalar some callback",
        );
      }
      return {
        op: "some",
        array,
        test: scalar(predicate.body, {
          ...scope,
          candidate: symbol(predicate.parameters[0].name),
        }),
      };
    }
    if (
      ts.isElementAccessExpression(expression) &&
      ts.isNumericLiteral(expression.argumentExpression) &&
      /^(?:0|[1-9][0-9]{0,3})$/.test(expression.argumentExpression.text)
    ) {
      return {
        op: "get",
        args: [
          scalar(expression.expression, scope),
          expression.argumentExpression.text,
        ],
      };
    }
    if (
      ts.isPropertyAccessExpression(expression) &&
      ["__proto__", "constructor", "prototype"].includes(expression.name.text)
    ) {
      return refuse(expression.name, "Bind a projected data field");
    }
    if (scope.record && ts.isPropertyAccessExpression(expression)) {
      const { expression: receiver, name } = expression;
      if (
        ts.isPropertyAccessExpression(receiver) &&
        ts.isIdentifier(receiver.expression) &&
        symbol(receiver.expression) === scope.current &&
        receiver.name.text === "value" && Object.hasOwn(scope.record, name.text)
      ) {
        return { recordField: name.text };
      }
      if (
        ts.isIdentifier(receiver) && symbol(receiver) === scope.current &&
        ["pending", "ready", "error"].includes(name.text)
      ) {
        return { slot: name.text };
      }
      return refuse(expression, "Bind a checked response field or status");
    }
    if (
      ts.isPropertyAccessExpression(expression) &&
      !ts.isIdentifier(expression.expression)
    ) {
      return {
        op: "get",
        args: [scalar(expression.expression, scope), expression.name.text],
      };
    }
    if (
      !ts.isPropertyAccessExpression(expression) ||
      !ts.isIdentifier(expression.expression)
    ) {
      return refuse(
        expression,
        "Bind a supported scalar expression over projected fields",
      );
    }
    const parent = symbol(expression.expression);
    const name = expression.name.text;
    if (scope.child?.inputs?.parameter === parent) {
      if (!scope.child.inputs.fields.has(name)) {
        return refuse(expression, "Bind a declared child input");
      }
      return { childInput: name };
    }

    if (parent === model || parent === scope.model) {
      if (adapter ? !adapter.fields.includes(name) : !outputs.has(name)) {
        return refuse(expression, "Bind an exported output field");
      }
      return scope.current === model ? { slot: name } : { root: name };
    }
    if (parent === scope.current) {
      if (
        scope.searchHit &&
        !baseSearchFields.includes(name) &&
        !Object.hasOwn(scope.searchHit, name)
      ) {
        return refuse(expression, "Bind a declared public search hit field");
      }
      if (
        scope.itemChildren && name !== "$key" && !scope.itemChildren.has(name)
      ) {
        return refuse(expression, "Bind a declared item child field");
      }
      return { slot: name };
    }
    if (parent === scope.candidate) return { match: name };
    return refuse(
      expression,
      "Bind a field from an active template lexical scope",
    );
  }

  function verb(expression: ts.Expression, scope: Scope): string {
    if (
      !ts.isPropertyAccessExpression(expression) ||
      !ts.isIdentifier(expression.expression) ||
      symbol(expression.expression) !== (scope.child?.verbs ?? boundVerbs)
    ) {
      return refuse(expression, "Bind a declared exported verb");
    }
    const method = expression.name.text;
    const name = scope.child ? scope.child.methods.get(method) : method;
    if (!name || !Object.hasOwn(actions, name)) {
      return refuse(expression, "Bind a declared exported verb");
    }
    return name;
  }

  function childProps(opening: ts.JsxSelfClosingElement, scope: Scope) {
    const inputs = new Map<string, ts.Expression>();
    for (const attribute of opening.attributes.properties) {
      if (
        !ts.isJsxAttribute(attribute) || !ts.isIdentifier(attribute.name) ||
        !attribute.initializer || !ts.isJsxExpression(attribute.initializer) ||
        !attribute.initializer.expression || inputs.has(attribute.name.text)
      ) {
        return refuse(attribute, "Bind each child input explicitly");
      }
      inputs.set(attribute.name.text, attribute.initializer.expression);
    }
    const key = inputs.get("key");
    const item = inputs.get("item");
    if (
      !key || !ts.isPropertyAccessExpression(key) || key.name.text !== "$key" ||
      !ts.isIdentifier(key.expression) ||
      symbol(key.expression) !== scope.current ||
      !item || !ts.isIdentifier(item) || symbol(item) !== scope.current
    ) {
      return refuse(
        opening,
        "The child key and binding must come from the current row",
      );
    }
    return inputs;
  }

  function forwardChild(
    opening: ts.JsxSelfClosingElement,
    scope: Scope,
    call: ts.CallExpression,
  ): TemplateNode {
    const [names, owner, render] = call.arguments;
    if (
      !ts.isArrayLiteralExpression(names) ||
      names.elements.length < 1 || names.elements.length > 8 ||
      !ts.isStringLiteral(owner) ||
      !ts.isArrowFunction(render) || ts.isBlock(render.body) ||
      render.parameters.length !== 4 ||
      render.parameters.some(({ name }) => !ts.isIdentifier(name))
    ) {
      return refuse(
        call,
        "Declare child action names and render the item, verbs, model and index",
      );
    }
    const declared = new Set<string>();
    for (const name of names.elements) {
      if (!ts.isStringLiteral(name) || declared.has(name.text)) {
        return refuse(
          name,
          "Declare distinct child action names as string literals",
        );
      }
      declared.add(name.text);
    }
    const inputs = childProps(opening, scope);
    const values = inputs.get("model");
    const index = inputs.get("index");
    const bindings = inputs.get("verbs");
    if (
      inputs.size !== 5 ||
      !values || !ts.isIdentifier(values) || symbol(values) !== model ||
      !index || !ts.isIdentifier(index) || symbol(index) !== scope.index ||
      !bindings || !ts.isObjectLiteralExpression(bindings)
    ) {
      return refuse(
        opening,
        "Supply the parent template model, current row index and verb bindings",
      );
    }
    const methods = new Map<string, string>();
    for (const entry of bindings.properties) {
      if (
        !ts.isPropertyAssignment(entry) || !ts.isIdentifier(entry.name) ||
        !declared.has(entry.name.text) || methods.has(entry.name.text)
      ) {
        return refuse(entry, "Bind each declared child action once");
      }
      const name = verb(entry.initializer, scope);
      const argument = verbs[name]?.args[owner.text];
      if (argument?.type !== "string" || argument.required !== true) {
        return refuse(
          entry,
          "The parent verb must accept the declared string owner argument",
        );
      }
      methods.set(entry.name.text, name);
    }
    if (methods.size !== declared.size) {
      return refuse(bindings, "Bind every declared child action");
    }
    const [item, actions, context, rank] = render.parameters;
    return node(render.body, {
      current: symbol(item.name),
      model: symbol(context.name),
      index: symbol(rank.name),
      child: {
        verbs: symbol(actions.name),
        methods,
        owner: owner.text,
        forwarded: true,
      },
    });
  }

  function childNode(
    opening: ts.JsxSelfClosingElement,
    scope: Scope,
    collection: string,
  ): TemplateNode {
    const name = opening.tagName;
    if (!ts.isIdentifier(name) || adapter || scope.child) {
      return refuse(opening, "Apply a child pattern directly to one kept row");
    }
    const child = symbol(name);
    const declaration = child.valueDeclaration;
    const call = declaration && ts.isVariableDeclaration(declaration)
      ? declaration.initializer
      : undefined;
    if (
      !call || !ts.isCallExpression(call) || !ts.isIdentifier(call.expression)
    ) {
      return refuse(opening, "Use a declared childPattern component");
    }
    if (
      intrinsic(call.expression, "forwardChildPattern") &&
      call.arguments.length === 3
    ) {
      useChild(child);
      return forwardChild(opening, scope, call);
    }
    if (
      !intrinsic(call.expression, "childPattern") ||
      (call.arguments.length !== 3 && call.arguments.length !== 4)
    ) {
      return refuse(opening, "Use a declared childPattern component");
    }
    const [action, owner, render, state] = call.arguments;
    if (!ts.isStringLiteral(owner)) {
      return refuse(owner, "Name one string owner argument");
    }
    const grouped = ts.isArrayLiteralExpression(action);
    const handlers = grouped ? action.elements : [action];
    if (grouped && (handlers.length < 2 || handlers.length > 8)) {
      return refuse(
        action,
        "Bind between two and eight declared child handlers",
      );
    }
    const methods = new Map<string, string>();
    const wireNames = new Set<string>();
    for (const part of handlers) {
      const local = !grouped &&
          ts.isStringLiteral(part) &&
          name.getSourceFile() === call.getSourceFile()
        ? part.text
        : undefined;
      const handler = ts.isIdentifier(part) ? symbol(part) : undefined;
      const wire = local ??
        (handler?.valueDeclaration?.getSourceFile() === call.getSourceFile()
          ? eventSymbols.get(handler)
          : undefined);
      if (
        !wire || wireNames.has(wire) ||
        !Object.hasOwn(verbs, wire) ||
        verbs[wire].args[owner.text]?.type !== "string" ||
        verbs[wire].args[owner.text]?.required !== true
      ) {
        return refuse(
          part,
          "Bind distinct exported child handlers with the same string owner argument",
        );
      }
      methods.set(handler?.getName() ?? wire, wire);
      wireNames.add(wire);
    }
    const [actionName, ...additionalVerbs] = wireNames;
    if (
      !ts.isArrowFunction(render) || ts.isBlock(render.body) ||
      (render.parameters.length !== 2 && render.parameters.length !== 3) ||
      !ts.isIdentifier(render.parameters[0].name) ||
      !ts.isIdentifier(render.parameters[1].name) ||
      (render.parameters[2] && !ts.isIdentifier(render.parameters[2].name))
    ) {
      return refuse(
        call,
        "Render the current child item and its bound verbs",
      );
    }
    const property = checker.getPropertyOfType(parameters, collection);
    if (
      !property?.declarations?.some((part) =>
        ts.isPropertySignature(part) && part.type &&
        ts.isTypeReferenceNode(part.type) &&
        ts.isIdentifier(part.type.typeName) &&
        intrinsic(part.type.typeName, "Kept")
      )
    ) {
      return refuse(
        opening,
        "The child's projected collection must be declared Kept",
      );
    }
    const props = childProps(opening, scope);
    const inputParameter = render.parameters[2];
    const inputObject = props.get("inputs");
    let values: Record<string, Value> | undefined;
    let inputTypes:
      | Record<string, "string" | "integer" | "boolean">
      | undefined;
    if (inputParameter && ts.isIdentifier(inputParameter.name)) {
      if (
        props.size !== 3 || !inputObject ||
        !ts.isObjectLiteralExpression(inputObject)
      ) {
        return refuse(opening, "Supply an explicit record of child inputs");
      }
      const shape = checker.getTypeAtLocation(inputParameter);
      const properties = checker.getPropertiesOfType(shape);
      if (
        properties.length < 1 || properties.length > 8 ||
        checker.getIndexInfosOfType(shape).length
      ) {
        return refuse(
          inputParameter,
          "Declare 1 to 8 named scalar child inputs",
        );
      }
      const types: NonNullable<typeof inputTypes> = Object.create(null);
      const bindings: Record<string, Value> = Object.create(null);
      for (const property of properties) {
        const type = checker.getTypeOfSymbolAtLocation(
          property,
          inputParameter,
        );
        const exact = (primitive: ts.Type) =>
          checker.isTypeAssignableTo(type, primitive) &&
          checker.isTypeAssignableTo(primitive, type);
        const kind = exact(checker.getStringType())
          ? "string"
          : exact(checker.getBooleanType())
          ? "boolean"
          : exact(checker.getNumberType())
          ? "integer"
          : undefined;
        if (
          !kind || property.flags & ts.SymbolFlags.Optional ||
          type.flags & (ts.TypeFlags.Any | ts.TypeFlags.Never)
        ) {
          return refuse(
            inputParameter,
            "Child inputs require a string, Integer, or Boolean type",
          );
        }
        types[property.getName()] = kind;
      }
      for (const member of inputObject.properties) {
        if (
          !ts.isPropertyAssignment(member) || !ts.isIdentifier(member.name) ||
          !Object.hasOwn(types, member.name.text) ||
          Object.hasOwn(bindings, member.name.text)
        ) return refuse(member, "Bind each declared child input once");
        const source = member.initializer;
        const projected =
          scope.parent && ts.isPropertyAccessExpression(source) &&
            ts.isIdentifier(source.expression) &&
            symbol(source.expression) === scope.parent &&
            !["__proto__", "constructor", "prototype"].includes(
              source.name.text,
            )
            ? { parent: source.name.text }
            : scalar(source, scope);
        if (
          projected === null ||
          (typeof projected === "object" && !("slot" in projected) &&
            !("root" in projected) && !("parent" in projected))
        ) {
          return refuse(
            member,
            "Bind a literal or an authorized scalar projection",
          );
        }
        bindings[member.name.text] = projected;
      }
      if (Object.keys(bindings).length !== properties.length) {
        return refuse(inputObject, "Bind every declared child input");
      }
      inputTypes = types;
      values = bindings;
    } else if (props.size !== 2) {
      return refuse(opening, "Supply the kept item and its key");
    }
    let owned:
      | { relation: string; defaults: Record<string, Scalar>; perUser?: true }
      | undefined;
    if (state) {
      const definitions = ts.isObjectLiteralExpression(state)
        ? state.properties
        : [];
      if (
        (definitions.length !== 2 && definitions.length !== 3) ||
        definitions.some((entry) =>
          !ts.isPropertyAssignment(entry) || !ts.isIdentifier(entry.name)
        )
      ) {
        return refuse(
          state,
          "Declare one child state relation and literal defaults",
        );
      }
      const properties = new Map(
        definitions.map((entry) => {
          const property = entry as ts.PropertyAssignment;
          return [(property.name as ts.Identifier).text, property.initializer];
        }),
      );
      const relation = properties.get("relation");
      const defaults = properties.get("defaults");
      const perUser = properties.get("perUser");
      if (
        properties.size === 3 && perUser?.kind !== ts.SyntaxKind.TrueKeyword
      ) {
        return refuse(state, "Use perUser: true to declare viewer-owned state");
      }
      if (properties.size !== definitions.length) {
        return refuse(state, "Declare each child state option once");
      }
      if (
        !relation || !ts.isStringLiteral(relation) || !defaults ||
        !ts.isObjectLiteralExpression(defaults)
      ) {
        return refuse(
          state,
          "Declare one child state relation and literal defaults",
        );
      }
      const values = Object.create(null) as Record<string, Scalar>;
      if (defaults.properties.length < 1 || defaults.properties.length > 32) {
        return refuse(
          defaults,
          "Declare between 1 and 32 child state defaults",
        );
      }
      for (const entry of defaults.properties) {
        if (
          !ts.isPropertyAssignment(entry) || !ts.isIdentifier(entry.name) ||
          Object.hasOwn(values, entry.name.text)
        ) {
          return refuse(entry, "Name each child state field once");
        }
        const value = scalar(entry.initializer, scope);
        if (
          typeof value === "string" &&
          new TextEncoder().encode(value).length > 4096
        ) {
          return refuse(
            entry.initializer,
            "Child text defaults may contain at most 4096 UTF-8 bytes",
          );
        }
        if (
          typeof value !== "boolean" && typeof value !== "string" &&
          !(typeof value === "number" && Number.isSafeInteger(value))
        ) {
          return refuse(entry, "Child defaults use primitive literals");
        }
        values[entry.name.text] = value;
      }
      owned = {
        relation: relation.text,
        defaults: values,
        ...(perUser ? { perUser: true } : {}),
      };
    }
    const referenceVerbs = [...wireNames].filter((verb) =>
      fieldReference(verb, owner.text, collection, owned !== undefined)
    );
    useChild(child);
    return {
      child: {
        site: name.text,
        path: [
          collection,
          opening.getSourceFile() === call.getSourceFile()
            ? "."
            : basename(call.getSourceFile().fileName),
          child.getName(),
        ],
        collection,
        verb: actionName,
        ...(additionalVerbs.length ? { additionalVerbs } : {}),
        ...(referenceVerbs.length ? { referenceVerbs } : {}),
        owner: owner.text,
        ...(inputTypes ? { inputTypes } : {}),
        ...(owned ? { state: owned } : {}),
      },
      ...(values ? { inputs: values } : {}),
      item: node(render.body, {
        current: symbol(render.parameters[0].name),
        child: {
          verbs: symbol(render.parameters[1].name),
          methods,
          owner: owner.text,
          ...(inputParameter && inputTypes
            ? {
              inputs: {
                parameter: symbol(inputParameter.name),
                fields: new Set(Object.keys(inputTypes)),
              },
            }
            : {}),
        },
      }),
    };
  }

  function actionArgument(
    expression: ts.Expression,
    scope: Scope,
    depth = 0,
  ): ActionArgument {
    if (depth > 6) {
      return refuse(expression, "Use at most six levels in an event argument");
    }
    if (ts.isArrayLiteralExpression(expression)) {
      if (expression.elements.length > 128) {
        return refuse(expression, "Bind at most 128 event array entries");
      }
      return {
        arrayArg: expression.elements.map((element) =>
          actionArgument(element, scope, depth + 1)
        ),
      };
    }
    if (ts.isObjectLiteralExpression(expression)) {
      if (expression.properties.length > 32) {
        return refuse(expression, "Bind at most 32 event record fields");
      }
      const recordArg: Record<string, ActionArgument> = Object.create(null);
      for (const field of expression.properties) {
        if (
          !ts.isPropertyAssignment(field) ||
          !(ts.isIdentifier(field.name) || ts.isStringLiteral(field.name)) ||
          ["__proto__", "constructor", "prototype"].includes(field.name.text) ||
          Object.hasOwn(recordArg, field.name.text)
        ) {
          return refuse(field, "Bind distinct named event record fields");
        }
        recordArg[field.name.text] = actionArgument(
          field.initializer,
          scope,
          depth + 1,
        );
      }
      return { recordArg };
    }
    const value = scalar(expression, scope);
    if (typeof value === "number" && !Number.isSafeInteger(value)) {
      return refuse(
        expression,
        "Use a safe integer in a structured event argument",
      );
    }
    if (
      value !== null && typeof value === "object" &&
      (!("slot" in value) || value.slot !== "$key")
    ) {
      return refuse(
        expression,
        "Use literal event members or the current row key",
      );
    }
    return value;
  }

  function bind(
    expression: ts.Expression,
    name: string,
    scope: Scope,
    structured = false,
  ): Record<string, ActionArgument> {
    if (!ts.isObjectLiteralExpression(expression)) {
      return refuse(expression, "Bind declared action arguments by name");
    }
    const args: Record<string, ActionArgument> = Object.create(null);
    for (const property of expression.properties) {
      if (
        !ts.isPropertyAssignment(property) || !ts.isIdentifier(property.name) ||
        !Object.hasOwn(actions[name].args, property.name.text) ||
        Object.hasOwn(args, property.name.text)
      ) {
        return refuse(property, "Use a distinct declared action argument name");
      }
      const value = property.initializer;
      if (
        ts.isArrayLiteralExpression(value) ||
        ts.isObjectLiteralExpression(value)
      ) {
        if (
          !structured || !Object.hasOwn(verbs, name) ||
          !Object.hasOwn(typedInputs[name] ?? {}, property.name.text)
        ) {
          return refuse(
            value,
            "Bind an aggregate only to a verified structured event input",
          );
        }
        args[property.name.text] = actionArgument(value, scope);
      } else {
        args[property.name.text] = scalar(value, scope);
      }
    }
    return args;
  }

  function displayTextItem(item: TemplateNode, field: string): boolean {
    if (
      !item || typeof item !== "object" || !("tag" in item) ||
      item.tag !== "li" || item.action || item.field ||
      Object.keys(item.attrs).length !== 0 || item.children.length !== 1
    ) {
      return false;
    }
    const [child] = item.children;
    return child !== null && typeof child === "object" && "slot" in child &&
      child.slot === field;
  }

  function searchAddons(
    value: ts.Expression | undefined,
  ): Record<string, SearchField> {
    if (!value) return {};
    if (!ts.isObjectLiteralExpression(value) || value.properties.length > 8) {
      return refuse(
        value,
        "Bind at most eight named public search metadata fields",
      );
    }
    const fields: Record<string, SearchField> = Object.create(null);
    for (const property of value.properties) {
      if (
        !ts.isPropertyAssignment(property) ||
        (!ts.isIdentifier(property.name) &&
          !ts.isStringLiteral(property.name)) ||
        !ts.isArrayLiteralExpression(property.initializer) ||
        property.initializer.elements.length !== 3
      ) {
        return refuse(
          property,
          "Bind a search field to a literal projection, field, and scalar kind",
        );
      }
      const name = property.name.text;
      const [projection, field, kind] = property.initializer.elements;
      if (
        !/^[A-Za-z][A-Za-z0-9_]{0,63}$/.test(name) ||
        [...baseSearchFields, "constructor", "prototype"].includes(name) ||
        Object.hasOwn(fields, name) ||
        !ts.isStringLiteral(projection) || !ts.isStringLiteral(field) ||
        !ts.isStringLiteral(kind) ||
        (kind.text !== "text" && kind.text !== "count" &&
          kind.text !== "dateTime") ||
        !(
          searchArchive?.output === projection.text &&
            searchArchive.fields.includes(field.text) ||
          discussionActivity === projection.text &&
            (field.text === "commentCount" && kind.text === "count" ||
              field.text === "lastActivityAt" && kind.text === "dateTime")
        )
      ) {
        return refuse(
          property,
          "Choose a checked public search summary scalar",
        );
      }
      fields[name] = [projection.text, field.text, kind.text];
    }
    return fields;
  }

  function groupedChoices(
    call: ts.CallExpression,
    scope: Scope,
  ): GroupedChoices {
    const [collection, groupField, group, valueField, choices, mode, context] =
      call.arguments;
    const invalid = () =>
      refuse(
        call,
        "Bind visible issuer rows to a group and one to sixteen distinct literal choices",
      );
    if (
      call.arguments.length !== 7 || !ts.isStringLiteral(collection) ||
      !outputs.has(collection.text) || !ts.isStringLiteral(groupField) ||
      !ts.isStringLiteral(valueField) || groupField.text === valueField.text ||
      !ts.isArrayLiteralExpression(choices) || !choices.elements.length ||
      choices.elements.length > 16 ||
      !ts.isStringLiteral(mode) ||
      (mode.text !== "present" && mode.text !== "available") ||
      !ts.isStringLiteral(context) ||
      (context.text !== "view" && context.text !== "related")
    ) {
      return invalid();
    }
    const projection = outputs.get(collection.text)!;
    const entry = checker.getIndexTypeOfType(projection, ts.IndexKind.Number);
    if (
      !entry ||
      !["issuer", groupField.text, valueField.text].every((field) =>
        checker.getPropertyOfType(entry, field)
      )
    ) {
      return invalid();
    }
    const options = choices.elements.map((value) =>
      ts.isStringLiteral(value) && value.text.length > 0 &&
        value.text.length <= 24
        ? value.text
        : invalid()
    );
    if (new Set(options).size !== options.length) return invalid();
    return {
      op: "groupedChoices",
      collection: collection.text,
      groupField: groupField.text,
      group: scalar(group, scope),
      valueField: valueField.text,
      choices: options,
      mode: mode.text,
      context: context.text,
    };
  }

  function itemChildren(
    call: ts.CallExpression,
    op: ItemChildren["op"],
  ): ItemChildren {
    const preview = op === "itemPreview";
    const [sources, size, empty] = call.arguments;
    const invalid = () =>
      refuse(
        call,
        "Bind one or two admitted item child collections and a page size from 1 to 100",
      );
    if (
      !itemFields || call.arguments.length !== (preview ? 2 : 3) ||
      !ts.isArrayLiteralExpression(sources) || sources.elements.length < 1 ||
      sources.elements.length > 2 ||
      !ts.isNumericLiteral(size) || !Number.isInteger(Number(size.text)) ||
      Number(size.text) < 1 || Number(size.text) > (preview ? 256 : 100) ||
      !preview && (!ts.isStringLiteral(empty) || empty.text.length > 120)
    ) return invalid();
    const name = (node: ts.PropertyName) =>
      ts.isIdentifier(node) || ts.isStringLiteral(node) ? node.text : "";
    const safe = (identifier: string) =>
      /^[A-Za-z][A-Za-z0-9_]{0,63}$/.test(identifier) &&
      identifier !== "constructor" && identifier !== "prototype";
    const used = new Set<string>();
    const aliasTypes = new Map<string, string>();
    const selected = sources.elements.map((source): ItemChildSource => {
      if (
        !ts.isObjectLiteralExpression(source) || source.properties.length !== 4
      ) {
        return invalid();
      }
      const config = Object.fromEntries(
        source.properties.map((property) =>
          ts.isPropertyAssignment(property)
            ? [name(property.name), property.initializer]
            : invalid()
        ),
      );
      const { projection, collection, key, fields } = config;
      if (
        !projection || !ts.isStringLiteral(projection) ||
        !(safe(projection.text) || preview && projection.text === "$item") ||
        !collection || !ts.isStringLiteral(collection) ||
        !safe(collection.text) ||
        !key || !ts.isStringLiteral(key) || !safe(key.text) ||
        !fields || !ts.isObjectLiteralExpression(fields) ||
        fields.properties.length < 1 || fields.properties.length > 8
      ) return invalid();
      const identity = projection.text + "." + collection.text;
      if (used.has(identity)) return invalid();
      used.add(identity);
      const previousMode = itemSourceModes.get(identity);
      if (
        previousMode && previousMode !== op &&
        (previousMode === "itemChildren" || op === "itemChildren")
      ) {
        return refuse(
          call,
          "A server-paged child source cannot also supply a local pane",
        );
      }
      itemSourceModes.set(identity, op);
      const editedDiscussion = op === "itemChildren" && key.text === "id" &&
        editedWindow?.output === projection.text &&
        editedWindow.collection === collection.text;
      const retainedDiscussion = op === "itemChildren" &&
        (presentation === "topics" || !presentation) &&
        identity === "discussion.comments" && key.text === "id";
      const retainedDetail = preview &&
        (proseReferences || presentation === "topics" ||
          itemArchive?.fields.includes("mentions")) &&
        projection.text === "$item" && key.text === "key" &&
        ["bodyParts", "backlinks"].includes(collection.text);
      const retainedLinks = preview &&
        (presentation === "topics" || !presentation) &&
        identity === "webLinks.links" && key.text === "id";
      const declaredWindow = preview &&
        itemWindow?.output === projection.text &&
        itemWindow.collection === collection.text && key.text === "id";
      if (
        !retainedDiscussion && !editedDiscussion && !retainedDetail &&
        !retainedLinks &&
        !declaredWindow &&
        !(itemArchive?.output === projection.text &&
          itemArchive.fields.includes(collection.text))
      ) {
        return invalid();
      }
      const aliases: ItemChildSource["fields"] = Object.create(null);
      for (const property of fields.properties) {
        if (
          !ts.isPropertyAssignment(property) || !safe(name(property.name)) ||
          Object.hasOwn(aliases, name(property.name)) ||
          !ts.isArrayLiteralExpression(property.initializer) ||
          property.initializer.elements.length !== 2
        ) return invalid();
        const [field, kind] = property.initializer.elements;
        if (
          !ts.isStringLiteral(field) || !safe(field.text) ||
          !ts.isStringLiteral(kind)
        ) {
          return invalid();
        }
        if (
          retainedDiscussion || editedDiscussion
            ? !(
              (field.text === "id" || field.text === "body") &&
                kind.text === "text" ||
              (field.text === "createdAt" || field.text === "editedAt") &&
                kind.text === "dateTime" ||
              field.text === "issuer" &&
                (kind.text === "self" || kind.text === "manage")
            )
            : retainedDetail
            ? !(
              kind.text === "text" &&
                field.text ===
                  (collection.text === "bodyParts" ? "text" : "title") ||
              kind.text === "integer" && field.text === "number"
            )
            : declaredWindow
            ? !(
              field.text === "id" && kind.text === "text" ||
              itemWindow.fields.includes(field.text) && (
                  ["text", "httpUrl", "dateTime", "integer"].includes(
                    kind.text,
                  ) ||
                  field.text === "issuer" &&
                    ["self", "manage"].includes(kind.text)
                )
            )
            : retainedLinks
            ? !(
              kind.text === "text" &&
                ["id", "kind", "label", "url"].includes(field.text) ||
              kind.text === "httpUrl" && field.text === "url" ||
              kind.text === "dateTime" && field.text === "addedAt" ||
              ["self", "manage"].includes(kind.text) && field.text === "issuer"
            )
            : !["text", "dateTime", "integer", "httpUrl"].includes(kind.text)
        ) return invalid();
        const alias = name(property.name);
        const category = kind.text === "self" || kind.text === "manage"
          ? "boolean"
          : kind.text === "integer" || kind.text === "httpUrl"
          ? kind.text
          : "text";
        if (aliasTypes.has(alias) && aliasTypes.get(alias) !== category) {
          return invalid();
        }
        aliasTypes.set(alias, category);
        aliases[alias] = [field.text, kind.text as ItemChildKind];
      }
      return {
        projection: projection.text,
        collection: collection.text,
        key: key.text,
        ...((retainedLinks || declaredWindow) && { permission: "canAdd" }),
        fields: aliases,
      };
    });
    return {
      op,
      sources: selected,
      pageSize: Number(size.text),
      empty: preview ? "" : (empty as ts.StringLiteral).text,
    };
  }

  function node(
    expression: ts.Expression,
    scope: Scope,
    item = false,
    collection?: string,
  ): TemplateNode {
    if (ts.isParenthesizedExpression(expression)) {
      return node(expression.expression, scope, item, collection);
    }
    if (
      !ts.isJsxElement(expression) && !ts.isJsxSelfClosingElement(expression)
    ) {
      return refuse(expression, "Use a supported JSX element");
    }
    const opening = ts.isJsxElement(expression)
      ? expression.openingElement
      : expression;
    if (
      item && collection && ts.isJsxSelfClosingElement(opening) &&
      ts.isIdentifier(opening.tagName) && !allowedTags.has(opening.tagName.text)
    ) {
      return childNode(opening, scope, collection);
    }
    if (
      !ts.isIdentifier(opening.tagName) ||
      !allowedTags.has(opening.tagName.text)
    ) {
      return refuse(opening.tagName, "Unsupported template element");
    }
    const tag = opening.tagName.text;
    const attrs = Object.create(null) as Record<string, Value>;
    let action:
      | {
        verb: string;
        args: Record<string, ActionArgument>;
        local?: true;
        activation?: "browser";
      }
      | undefined;
    let input: { verb: string; arg: string } | undefined;
    let key = false;
    let browserActivation = false;
    for (const attribute of opening.attributes.properties) {
      if (!ts.isJsxAttribute(attribute) || !ts.isIdentifier(attribute.name)) {
        return refuse(
          attribute,
          "Use a named template attribute without spreading",
        );
      }
      const sourceName = attribute.name.text;
      const name = sourceName === "className"
        ? "class"
        : sourceName === "maxLength"
        ? "maxlength"
        : sourceName;
      const initializer = attribute.initializer;
      const value = initializer && ts.isJsxExpression(initializer)
        ? initializer.expression
        : undefined;
      if (name === "key") {
        const member = value && scalar(value, scope);
        if (
          !item || key || !member || typeof member !== "object" ||
          !("slot" in member) || member.slot !== "$key"
        ) {
          return refuse(
            attribute,
            "Use the projected row's $key on the list item",
          );
        }
        key = true;
      } else if (name === "data-browser-activation") {
        if (
          browserActivation || !initializer ||
          !ts.isStringLiteral(initializer) || initializer.text !== ""
        ) {
          return refuse(attribute, 'Use data-browser-activation="" once');
        }
        browserActivation = true;
      } else if (name === "onClick" || name === "oncf-change") {
        if (
          action || (sourceName === "oncf-change"
            ? tag !== "cf-checkbox"
            : !["button", "cf-button"].includes(tag)) ||
          !value ||
          !ts.isArrowFunction(value) ||
          value.parameters.length || !ts.isCallExpression(value.body) ||
          value.body.arguments.length !== 1 ||
          !ts.isObjectLiteralExpression(value.body.arguments[0])
        ) {
          return refuse(
            attribute,
            "A button click calls one exported verb with named arguments",
          );
        }
        const name = verb(value.body.expression, scope);
        const args = bind(
          value.body.arguments[0],
          name,
          scope,
          sourceName === "onClick",
        );
        if (scope.child && Object.hasOwn(args, scope.child.owner)) {
          return refuse(
            attribute,
            scope.child.forwarded
              ? "The current row supplies the child owner"
              : "The child owner is provided by the runtime",
          );
        }
        if (scope.child?.forwarded) {
          args[scope.child.owner] = { slot: "$key" };
        }
        if (
          Object.entries(actions[name].args).some(([field, input]) =>
            input.required && field !== scope.child?.owner &&
            !Object.hasOwn(args, field)
          )
        ) {
          return refuse(attribute, "Supply all required verb arguments");
        }
        action = {
          verb: name,
          args,
          ...(Object.hasOwn(local, name) ? { local: true } : {}),
        };
      } else if (name === "onInput") {
        if (
          input || tag !== "textarea" || scope.current !== model ||
          scope.child ||
          !value || !ts.isCallExpression(value) ||
          !ts.isIdentifier(value.expression) ||
          !intrinsic(value.expression, "writeText") ||
          value.arguments.length !== 2 ||
          !ts.isStringLiteral(value.arguments[1])
        ) {
          return refuse(attribute, "Bind a native textarea with writeText");
        }
        const name = verb(value.arguments[0], scope);
        const arg = value.arguments[1].text;
        const fields = actions[name].args;
        if (
          Object.hasOwn(local, name) || Object.keys(fields).length !== 1 ||
          fields[arg]?.type !== "string" || fields[arg]?.required !== true
        ) {
          return refuse(
            attribute,
            "Use one required text argument on an ordinary exported verb",
          );
        }
        input = { verb: name, arg };
      } else if (name === "onSubmit") {
        if (
          action || tag !== "form" || !value || !ts.isCallExpression(value) ||
          !ts.isIdentifier(value.expression) ||
          !intrinsic(value.expression, "submit") ||
          (value.arguments.length !== 1 && value.arguments.length !== 2)
        ) {
          return refuse(
            attribute,
            "Bind a form using submit with one exported verb",
          );
        }
        if (scope.child) {
          return refuse(attribute, "This child binding supports keyed buttons");
        }
        const name = verb(value.arguments[0], scope);
        action = {
          verb: name,
          args: value.arguments[1] ? bind(value.arguments[1], name, scope) : {},
          ...(Object.hasOwn(local, name) ? { local: true } : {}),
        };
      } else {
        if (
          (!allowedAttribute.test(name) &&
            !(tag === "cf-checkbox" && name === "checked")) ||
          Object.hasOwn(attrs, name)
        ) {
          return refuse(
            attribute,
            "Unsupported or duplicate template attribute",
          );
        }
        attrs[name] = !initializer
          ? true
          : ts.isStringLiteral(initializer)
          ? initializer.text
          : value
          ? scalar(value, scope)
          : refuse(initializer, "Use a static or scalar-bound attribute");
      }
    }
    if (scope.searchHit) {
      const itemKey = attrs["data-item-key"];
      if (
        action || Object.hasOwn(attrs, "data-editor-toggle") ||
        Object.hasOwn(attrs, "data-editor-save") ||
        Object.hasOwn(attrs, "data-activity-page") ||
        Object.hasOwn(attrs, "data-public-search") ||
        itemKey !== undefined &&
          (!itemRoute || tag !== "a" || attrs.href !== "#" ||
            !itemKey || typeof itemKey !== "object" || !("slot" in itemKey) ||
            itemKey.slot !== "itemKey")
      ) {
        return refuse(
          opening,
          "Use search hits for read-only content and declared item links",
        );
      }
    }
    const page = attrs["data-activity-page"];
    if (page !== undefined) {
      if (
        !activityPaging || action || tag !== "button" ||
        attrs.type !== "button" || (page !== "more" && page !== "fewer")
      ) {
        return refuse(
          opening,
          "Bind an activity page button to a declared activity window",
        );
      }
      action = {
        verb: page === "more" ? "activityPageMore" : "activityPageFewer",
        args: {},
        local: true,
      };
    }
    const searchControl = attrs["data-public-search"];
    if (searchControl !== undefined) {
      if (
        !publicSearch || action || !(
          searchControl === "form" && tag === "form" ||
          searchControl === "clear" && tag === "button" &&
            attrs.type === "button" ||
          searchControl === "results" && tag === "div" ||
          searchControl === "status" && (tag === "p" || tag === "div")
        )
      ) {
        return refuse(
          opening,
          "Bind a public search control to a declared public search lookup",
        );
      }
      if (searchControl === "form" || searchControl === "clear") {
        action = {
          verb: searchControl === "form"
            ? "searchPublicRows"
            : "clearPublicSearch",
          args: {},
          local: true,
        };
      }
    }
    if (
      Object.hasOwn(attrs, "data-clear-public-search") &&
      (!publicSearch || tag !== "form" || !action || action.local ||
        attrs["data-retain-input"] === "" ||
        attrs["data-clear-public-search"] !== "")
    ) {
      return refuse(
        opening,
        "Clear public search on a committed form action from a declared lookup",
      );
    }
    if (
      Object.hasOwn(attrs, "data-item-board") &&
      (!itemFields || tag !== "a" || attrs.href !== "#" ||
        attrs["data-item-board"] !== "" ||
        Object.hasOwn(attrs, "data-item-key"))
    ) {
      return refuse(opening, "Link to the board of a declared item route");
    }
    if (
      Object.hasOwn(attrs, "max") && (tag !== "input" || attrs.type !== "date")
    ) {
      return refuse(opening, "Bind max only on a date input");
    }
    const editorToggle = attrs["data-editor-toggle"];
    const editorSave = attrs["data-editor-save"];
    if (editorToggle !== undefined || editorSave !== undefined) {
      const key = editorToggle ?? editorSave;
      if (
        scope.current === model || scope.child || !key ||
        typeof key !== "object" ||
        !("slot" in key) || key.slot !== "$key" ||
        (editorToggle !== undefined
          ? editorSave !== undefined || tag !== "button" ||
            attrs.type !== "button" || action
          : tag !== "form" || !action || action.local ||
            !Object.values(action.args).some((arg) =>
              arg && typeof arg === "object" && "slot" in arg &&
              arg.slot === "$key"
            ))
      ) {
        return refuse(
          opening,
          "Bind a local editor button or save form to the current row key",
        );
      }
    }
    if (browserActivation) {
      if (
        tag !== "button" || attrs.type !== "button" || !action || action.local
      ) {
        return refuse(
          opening,
          "Browser activation requires a native button bound to an exported verb",
        );
      }
      action.activation = "browser";
    }
    for (
      const [marker, element] of [
        ["data-shell-tab", "a"],
        ["data-shell-panel", "section"],
      ]
    ) {
      if (!Object.hasOwn(attrs, marker)) continue;
      const tab = attrs[marker];
      if (
        tag !== element || typeof tab !== "string" ||
        !/^[a-z][a-z0-9-]{0,31}$/.test(tab) ||
        attrs.href !== undefined || attrs.target !== undefined || action
      ) {
        return refuse(
          opening,
          "Shell tabs and panels require a static tab name and no destination or action",
        );
      }
    }
    const external = attrs.href && typeof attrs.href === "object" &&
      "slot" in attrs.href && (
        scope.itemChildUrls?.has(attrs.href.slot) ||
        !scope.itemChildren && attrs.href.slot === "safeUrl" &&
          presentation === "topics"
      ) && tag === "a" &&
      attrs["data-external-link"] === "" && attrs.target === "_blank" &&
      attrs.rel === "noopener noreferrer";
    if (
      attrs.href !== undefined && !localLink(attrs.href) && !external ||
      !external && (attrs.target !== undefined || attrs.rel !== undefined ||
          attrs["data-external-link"] !== undefined)
    ) {
      return refuse(
        opening,
        "Use a workspace link or a checked archival Web link",
      );
    }
    if (item && !key) {
      return refuse(opening, "A mapped template item requires key={row.$key}");
    }
    // A text input already displays an absent value as the empty string.
    // Keep the checked field binding when authors spell that fallback in JSX.
    const fieldValue = attrs.value;
    if (
      tag === "cf-input" && fieldValue && typeof fieldValue === "object" &&
      "op" in fieldValue && fieldValue.op === "coalesce" &&
      fieldValue.args[1] === ""
    ) {
      attrs.value = fieldValue.args[0];
    }
    if (
      tag === "cf-input" &&
      (!scope.textForm || typeof attrs.name !== "string" ||
        actions[scope.textForm].args[attrs.name]?.type !== "string" ||
        Object.entries(attrs).some(([name, value]) =>
          !/^(?:name|type|required|disabled|class|id|value|data-draft-key|aria-[a-z-]+)$/
            .test(
              name,
            ) ||
          (name === "type"
            ? value !== "text"
            : name === "value"
            ? typeof value !== "string" &&
              (typeof value !== "object" || !value ||
                !("slot" in value ||
                  "op" in value && value.op === "itemValue" &&
                    value.type === "text"))
            : name !== "data-draft-key" && typeof value === "object")
        ) || ts.isJsxElement(expression))
    ) {
      return refuse(
        opening,
        "Bind a self-closing cf-input to a text argument of an exported form verb",
      );
    }
    if (
      tag === "cf-checkbox" &&
      (!action || action.local || attrs.checked === undefined)
    ) {
      return refuse(
        opening,
        "Bind cf-checkbox to checked state and an exported change verb",
      );
    }
    if (tag === "form") {
      scope = { ...scope, textForm: action?.local ? undefined : action?.verb };
    }
    const children: TemplateNode[] = [];
    for (
      const child of ts.isJsxElement(expression) ? expression.children : []
    ) {
      if (ts.isJsxText(child)) {
        const text = child.text.replace(/\s+/g, " ");
        if (text.trim()) children.push(text);
      } else if (ts.isJsxExpression(child)) {
        const hole = child.expression;
        if (!hole) continue;
        if (
          ts.isCallExpression(hole) && ts.isIdentifier(hole.expression) &&
          intrinsic(hole.expression, "effectDialog")
        ) {
          const [target, field, clear, options] = hole.arguments;
          if (
            presentation || scope.current !== model ||
            (hole.arguments.length < 2 || hole.arguments.length > 4) ||
            !ts.isStringLiteral(field)
          ) {
            return refuse(
              hole,
              "Bind a root dialog to one explicit text argument",
            );
          }
          const name = verb(target, scope);
          if (
            loopbackVerbs.get(name) !== field.text ||
            verbs[name]?.args[field.text]?.type !== "string" ||
            streamBindings.has(name)
          ) {
            return refuse(
              hole,
              "Bind a dialog once to its scheduled text argument",
            );
          }
          const clearing = clear ? verb(clear, scope) : undefined;
          if (
            clearing && (!emptyVerbs.has(clearing) ||
              Object.keys(verbs[clearing]?.args ?? {}).length !== 0 ||
              streamBindings.has(clearing))
          ) {
            return refuse(clear, "Bind durable Clear to one empty caller verb");
          }
          if (options) {
            const member = ts.isObjectLiteralExpression(options) &&
                options.properties.length === 1
              ? options.properties[0]
              : undefined;
            if (
              !clearing || !member || !ts.isPropertyAssignment(member) ||
              (!ts.isIdentifier(member.name) &&
                !ts.isStringLiteral(member.name)) ||
              member.name.text !== "stop" ||
              member.initializer.kind !== ts.SyntaxKind.TrueKeyword
            ) {
              return refuse(
                options,
                "Enable Stop only on a durable caller dialog",
              );
            }
          }
          streamBindings.add(name);
          if (clearing) streamBindings.add(clearing);
          children.push({
            effectDialog: name,
            prompt: field.text,
            ...(clearing ? { clear: clearing } : {}),
            ...(options ? { stop: true as const } : {}),
          });
          continue;
        }
        if (
          ts.isCallExpression(hole) && ts.isIdentifier(hole.expression) &&
          intrinsic(hole.expression, "effectRecord")
        ) {
          const [target, render] = hole.arguments;
          if (
            presentation || scope.current !== model ||
            hole.arguments.length !== 2 ||
            !ts.isArrowFunction(render) || render.parameters.length !== 1 ||
            !ts.isIdentifier(render.parameters[0].name)
          ) {
            return refuse(
              hole,
              "Bind a record response with one root JSX callback",
            );
          }
          const name = verb(target, scope);
          const record = recordVerbs.get(name);
          if (!record || streamBindings.has(name)) {
            return refuse(
              hole,
              "Bind each scheduled record response to one slot",
            );
          }
          const parameter = render.parameters[0];
          const state = checker.getTypeAtLocation(parameter);
          const value = checker.getPropertyOfType(state, "value");
          const projected = value
            ? checker.getNonNullableType(
              checker.getTypeOfSymbolAtLocation(value, parameter),
            )
            : undefined;
          const kinds = {
            string: ts.TypeFlags.String,
            number: ts.TypeFlags.Number,
            boolean: ts.TypeFlags.Boolean,
          };
          if (
            !projected ||
            checker.getPropertiesOfType(projected).length !==
              Object.keys(record).length ||
            Object.entries(record).some(([field, kind]) => {
              const property = checker.getPropertyOfType(projected, field);
              return !property ||
                !(checker.getTypeOfSymbolAtLocation(property, parameter).flags &
                  kinds[kind]);
            })
          ) {
            return refuse(
              parameter,
              "Match the scheduled record type in the response callback",
            );
          }
          const body = ts.isParenthesizedExpression(render.body)
            ? render.body.expression
            : render.body;
          if (!ts.isJsxElement(body) && !ts.isJsxSelfClosingElement(body)) {
            return refuse(
              render,
              "Return one JSX element for the record response",
            );
          }
          streamBindings.add(name);
          children.push({
            effectRecord: name,
            children: [node(body, {
              current: symbol(render.parameters[0].name),
              record,
            })],
          });
          continue;
        }
        if (
          ts.isCallExpression(hole) && ts.isIdentifier(hole.expression) &&
          intrinsic(hole.expression, "effectText")
        ) {
          if (
            presentation || scope.current !== model ||
            hole.arguments.length !== 1
          ) {
            return refuse(
              hole,
              "Bind loopback response text in the root template scope",
            );
          }
          const name = verb(hole.arguments[0], scope);
          if (!loopbackVerbs.has(name) || streamBindings.has(name)) {
            return refuse(
              hole,
              "Bind each scheduled loopback verb to at most one response slot",
            );
          }
          streamBindings.add(name);
          children.push({ effectText: name });
          continue;
        }
        const arm = (expression: ts.Expression): TemplateNode[] => {
          if (ts.isParenthesizedExpression(expression)) {
            return arm(expression.expression);
          }
          if (expression.kind === ts.SyntaxKind.NullKeyword) return [];
          if (
            ts.isJsxElement(expression) ||
            ts.isJsxSelfClosingElement(expression)
          ) {
            return [node(expression, scope)];
          }
          return [scalar(expression, scope)];
        };
        if (ts.isConditionalExpression(hole)) {
          children.push({
            test: scalar(hole.condition, scope),
            yes: arm(hole.whenTrue),
            no: arm(hole.whenFalse),
          });
          continue;
        }
        if (
          ts.isBinaryExpression(hole) &&
          hole.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken
        ) {
          children.push({
            test: scalar(hole.left, scope),
            yes: arm(hole.right),
            no: [],
          });
          continue;
        }
        if (
          ts.isCallExpression(hole) &&
          ts.isPropertyAccessExpression(hole.expression) &&
          hole.expression.name.text === "map" && hole.arguments.length === 1
        ) {
          const list = hole.expression.expression;
          const scoped =
            ts.isCallExpression(list) && ts.isIdentifier(list.expression) &&
              intrinsic(list.expression, "scopedRows")
              ? list
              : undefined;
          let scopedRows: ScopedRows | undefined;
          if (scoped) {
            const [rows, context, callback] = scoped.arguments;
            if (
              scope.current !== model || scope.child ||
              scoped.arguments.length !== 3 ||
              !ts.isStringLiteral(context) ||
              (context.text !== "view" && context.text !== "related") ||
              !ts.isArrowFunction(callback) ||
              callback.parameters.length !== 1 ||
              !ts.isIdentifier(callback.parameters[0].name) ||
              ts.isBlock(callback.body)
            ) {
              return refuse(
                list,
                "Filter a checked root row projection with one scalar predicate",
              );
            }
            const projected = scalar(rows, scope);
            if (
              !projected || typeof projected !== "object" ||
              !("slot" in projected)
            ) {
              return refuse(rows, "Choose a checked keyed root row projection");
            }
            scopedRows = {
              op: "scopedRows",
              rows: projected,
              context: context.text,
              test: scalar(callback.body, {
                ...scope,
                candidate: symbol(callback.parameters[0].name),
              }),
            };
          }
          const grouped =
            ts.isCallExpression(list) && ts.isIdentifier(list.expression) &&
              intrinsic(list.expression, "groupedChoices")
              ? groupedChoices(list, scope)
              : undefined;
          if (
            grouped && (scope.child || scope.searchHit || scope.itemChildren)
          ) {
            return refuse(
              list,
              "Map grouped choices over a public projected row",
            );
          }
          const childrenWindow =
            ts.isCallExpression(list) && ts.isIdentifier(list.expression) &&
              (intrinsic(list.expression, "selectedItemRows") ||
                intrinsic(list.expression, "selectedItemPreviewRows") ||
                intrinsic(list.expression, "selectedItemLocalRows"))
              ? itemChildren(
                list,
                intrinsic(list.expression, "selectedItemLocalRows")
                  ? "itemLocal"
                  : intrinsic(list.expression, "selectedItemPreviewRows")
                  ? "itemPreview"
                  : "itemChildren",
              )
              : undefined;
          if (
            childrenWindow &&
            (scope.child || scope.searchHit || scope.itemChildren ||
              (scope.current !== model && presentation !== "topics"))
          ) {
            return refuse(
              list,
              "Place selected children in the authored item screen",
            );
          }
          if (childrenWindow?.op === "itemChildren") {
            if (itemChildrenBound) {
              return refuse(list, "Declare one selected item child window");
            }
            itemChildrenBound = true;
          }
          const references = ts.isCallExpression(list) &&
              ts.isIdentifier(list.expression) &&
              intrinsic(list.expression, "selectedItemReferences")
            ? list.arguments[0]
            : undefined;
          if (
            references && (!publicReferences || !itemFields || !publicSearch ||
              !ts.isStringLiteral(references) ||
              (references.text !== "linked" && references.text !== "choices"))
          ) {
            return refuse(
              list,
              "Map a declared selected-item reference window",
            );
          }
          const windowRows = ts.isCallExpression(list) &&
            ts.isIdentifier(list.expression) &&
            intrinsic(list.expression, "publicWindowRows");
          const searchHits = ts.isCallExpression(list) &&
            (references !== undefined || windowRows ||
              ts.isIdentifier(list.expression) &&
                intrinsic(list.expression, "publicSearchHits"));
          if (
            searchHits && (!publicSearch || list.arguments.length > 1 ||
              scope.current !== model || scope.record || scope.child)
          ) {
            return refuse(
              list,
              "Map public search hits at the root of a declared public search template",
            );
          }
          const searchFields = searchHits && !references
            ? searchAddons(list.arguments[0])
            : references
            ? {}
            : undefined;
          if (scope.searchHit) {
            return refuse(list, "A public search hit has scalar fields");
          }
          const nested = !adapter && !scope.child && scope.collection &&
            ts.isCallExpression(list) && ts.isIdentifier(list.expression) &&
            intrinsic(list.expression, "keptChildren");
          let membership:
            | { parentField: string; placementField: string }
            | undefined;
          if (nested) {
            const [children, parent, parentField, placementField] =
              list.arguments;
            const kept = (name: string) =>
              checker.getPropertyOfType(parameters, name)?.declarations?.some((
                part,
              ) =>
                ts.isPropertySignature(part) && part.type &&
                ts.isTypeReferenceNode(part.type) &&
                ts.isIdentifier(part.type.typeName) &&
                intrinsic(part.type.typeName, "Kept")
              );
            if (
              list.arguments.length !== 4 ||
              !ts.isPropertyAccessExpression(children) ||
              !ts.isIdentifier(children.expression) ||
              symbol(children.expression) !== model ||
              !ts.isPropertyAccessExpression(parent) ||
              parent.name.text !== "$key" ||
              !ts.isIdentifier(parent.expression) ||
              symbol(parent.expression) !== scope.current ||
              !ts.isStringLiteral(parentField) ||
              !ts.isStringLiteral(placementField) ||
              parentField.text === placementField.text ||
              !kept(scope.collection!) ||
              !kept(children.name.text)
            ) {
              return refuse(
                list,
                "Bind a kept child list to its current kept parent and two placement fields",
              );
            }
            membership = {
              parentField: parentField.text,
              placementField: placementField.text,
            };
          }
          const ranked = !scope.child && scope.current === model &&
            ts.isCallExpression(list) && ts.isIdentifier(list.expression) &&
            intrinsic(list.expression, "rankedRows");
          if (ranked && list.arguments.length !== 2) {
            return refuse(list, "Supply ranked and display-order collections");
          }
          const text = !scope.child && scope.current === model &&
            !adapter && ts.isCallExpression(list) &&
            ts.isIdentifier(list.expression) &&
            intrinsic(list.expression, "textRows");
          const textField = text ? list.arguments[1] : undefined;
          if (
            text && (list.arguments.length !== 2 ||
              !textField || !ts.isStringLiteral(textField) ||
              textField.text === "$key")
          ) {
            return refuse(list, "Bind rows and a literal public text field");
          }
          const rows = scopedRows?.rows ??
            (searchHits || childrenWindow || grouped ? undefined : scalar(
              ranked || text || nested ? list.arguments[0] : list,
              scope,
            ));
          const collection = grouped
            ? "$groupedChoices"
            : childrenWindow
            ? "$itemChildren"
            : searchHits
            ? "$searchHits"
            : rows && typeof rows === "object"
            ? ("slot" in rows
              ? rows.slot
              : nested && "root" in rows
              ? rows.root
              : undefined)
            : undefined;
          const order = ranked ? scalar(list.arguments[1], scope) : undefined;
          if (
            ranked &&
            (!order || typeof order !== "object" || !("slot" in order))
          ) {
            return refuse(list, "Bind a projected keyed order");
          }
          const mapper = hole.arguments[0];
          if (
            (scope.child ||
              !adapter && !nested && !grouped && scope.current !== model) ||
            !collection ||
            !ts.isArrowFunction(mapper) ||
            (mapper.parameters.length !== 1 &&
              mapper.parameters.length !== 2) ||
            !ts.isIdentifier(mapper.parameters[0].name) ||
            (mapper.parameters[1] &&
              !ts.isIdentifier(mapper.parameters[1].name)) ||
            ts.isBlock(mapper.body)
          ) {
            return refuse(
              hole,
              "Map a projected collection with one keyed JSX row callback",
            );
          }
          const item = node(
            mapper.body,
            {
              current: symbol(mapper.parameters[0].name),
              ...(nested ? { parent: scope.current } : {}),
              ...(grouped ? { itemChildren: new Set(groupedFields) } : {}),
              ...(childrenWindow
                ? {
                  itemChildUrls: new Set(
                    childrenWindow.sources.flatMap(({ fields }) =>
                      Object.entries(fields).filter(([, [, kind]]) =>
                        kind === "httpUrl"
                      ).map(([alias]) => alias)
                    ),
                  ),
                  itemChildren: new Set(
                    childrenWindow.sources.flatMap(({ fields }) =>
                      Object.keys(fields)
                    ),
                  ),
                }
                : {}),
              ...(!childrenWindow && !searchHits && !nested &&
                  scope.current === model
                ? { collection }
                : {}),
              ...(searchFields ? { searchHit: searchFields } : {}),
              ...(mapper.parameters[1]
                ? { index: symbol(mapper.parameters[1].name) }
                : {}),
            },
            true,
            searchHits || childrenWindow || grouped ? undefined : collection,
          );
          if (
            text && textField && ts.isStringLiteral(textField) &&
            !displayTextItem(item, textField.text)
          ) {
            return refuse(
              mapper.body,
              "Render only the keyed public text in a list item",
            );
          }
          if (
            nested && (!item || typeof item !== "object" || !("child" in item))
          ) {
            return refuse(
              mapper.body,
              "Use a bound child component in a nested kept list",
            );
          }
          children.push({
            rows: scopedRows ?? grouped ?? childrenWindow ??
              (searchHits
                ? references
                  ? {
                    referenceRows: (references as ts.StringLiteral).text as
                      | "linked"
                      | "choices",
                  }
                  : windowRows
                  ? { windowRows: true }
                  : { searchHits: true }
                : nested
                ? { root: collection }
                : { slot: collection }),
            ...(searchFields && Object.keys(searchFields).length
              ? { searchFields }
              : {}),
            ...membership,
            ...(textField && ts.isStringLiteral(textField)
              ? { textKey: textField.text }
              : {}),
            ...(order && typeof order === "object" && "slot" in order
              ? { order }
              : {}),
            key: "$key",
            item,
          });
        } else {
          children.push(scalar(hole, scope));
        }
      } else if (ts.isJsxElement(child) || ts.isJsxSelfClosingElement(child)) {
        children.push(node(child, scope));
      } else {
        return refuse(child, "Unsupported JSX view child");
      }
    }
    if (
      tag === "cf-button" &&
      (!action || action.local ||
        attrs.type !== undefined && attrs.type !== "button")
    ) {
      return refuse(
        opening,
        "Bind cf-button to an exported click verb with type button",
      );
    }
    if ((tag === "button" || tag === "cf-button") && !attrs.type) {
      attrs.type = action ? "button" : "submit";
    }
    if (action && tag === "button" && attrs.type !== "button") {
      return refuse(
        opening,
        "A button with a click action must have type button",
      );
    }
    if (
      Object.hasOwn(attrs, "data-mount-on-open") &&
      (tag !== "details" || attrs["data-mount-on-open"] !== "" ||
        !children[0] || typeof children[0] !== "object" ||
        !("tag" in children[0]) ||
        children[0].tag !== "summary")
    ) {
      return refuse(
        opening,
        "Lazy disclosure requires details with a leading summary",
      );
    }
    if (
      (searchControl === "results" || searchControl === "status") &&
      children.length
    ) {
      return refuse(opening, "Use an empty public search result outlet");
    }
    if (
      input &&
      (attrs.value === undefined || Object.hasOwn(attrs, "data-draft-key"))
    ) {
      return refuse(
        opening,
        "Bind the authoritative value of the textarea once",
      );
    }
    const result: Extract<TemplateNode, { tag: string }> = {
      tag,
      attrs,
      children,
      ...(tag === "cf-input" ? { field: attrs.name as string } : {}),
      ...(action ? { action } : {}),
      ...(input ? { input } : {}),
    };
    if (tag === "form" && action) {
      const inputs = searchControl === "form"
        ? { query: textInput } as Record<string, Input>
        : actions[action.verb].args;
      const found = new Set(Object.keys(action.args));
      const formFields = (children: TemplateNode[]): void => {
        for (const child of children) {
          if (!child || typeof child !== "object" || !("tag" in child)) {
            continue;
          }
          if (child.input && child.attrs.name === undefined) continue;
          if (
            child.tag === "input" || child.tag === "textarea" ||
            child.tag === "select" || child.tag === "cf-input"
          ) {
            const field = child.attrs.name;
            const integer = child.tag === "input" &&
              (child.attrs.type === "date" || child.attrs.type === "number");

            if (
              typeof field !== "string" || found.has(field) ||
              !Object.hasOwn(inputs, field) ||
              inputs[field].type !== (integer ? "integer" : "string") ||
              (!integer && child.attrs.type && child.attrs.type !== "text" &&
                !(child.tag === "input" && child.attrs.type === "url"))
            ) {
              return refuse(
                opening,
                "Bind each form field to one compatible verb argument",
              );
            }
            found.add(field);
            if (child.tag !== "select") child.field = field;
          }
          formFields(child.children);
        }
      };
      formFields(children);
      if (
        Object.entries(inputs).some(([field, input]) =>
          input.required && !found.has(field)
        )
      ) {
        return refuse(opening, "The form is missing a required verb argument");
      }
    }
    return result;
  }
  const children = [node(callback.body, { current: model })];
  return presentation ? [{ presentation, children }] : children;
}
