// Template descriptions have static elements and typed bindings to the render model.
export const activationRequired =
  "Activate this control directly with your keyboard or pointer.";

export function hasBrowserActivation(event) {
  return event instanceof MouseEvent && event.type === "click" &&
    event.isTrusted && navigator.userActivation?.isActive === true;
}

export const slot = (key) => ({ slot: key });
export const node = (tag, attrs, children = [], options = {}) => ({
  tag,
  attrs,
  children,
  ...options,
});
export const when = (test, yes, no = []) => ({ test, yes, no });
export const each = (rows, item) => ({ rows, item });
export const within = (model, item) => ({ model, item });

const factories = new WeakMap();
const actionForms = new WeakSet();
const textBindings = new WeakMap();
let textAdapter;
let textAdapterAttempts = 0;
const inputUnavailable =
  "The text input could not load. Reopen this view to retry.";

function loadTextAdapter() {
  const attempt = textAdapterAttempts++;
  const path = attempt
    ? `../bindings/text-field.js?retry=${attempt}`
    : "../bindings/text-field.js";
  // Default screens leave the text adapter unloaded.
  return import(path).catch((error) => {
    textAdapter = undefined;
    throw error;
  });
}
const nodes = new Set([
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

const rowContext = Symbol("template row context");
const childInputContext = Symbol("template child inputs");
export const editingRow = Symbol("template active editor");
export const templateViewer = Symbol("template viewer");
export const templateSearch = Symbol("template search");
export const templatePresentation = Symbol("presentation scope");
export const templateReferences = Symbol("selected-item references");
export const templateWindow = Symbol("public record window");
export const templateItem = Symbol("template item");
const isBinding = (value) =>
  value && typeof value === "object" &&
  (Object.hasOwn(value, "slot") || Object.hasOwn(value, "root") ||
    Object.hasOwn(value, "index") || Object.hasOwn(value, "match") ||
    Object.hasOwn(value, "recordField") || Object.hasOwn(value, "childInput") ||
    Object.hasOwn(value, "editorActive") ||
    Object.hasOwn(value, "op"));
const own = (scope, key) =>
  scope && Object.hasOwn(scope, key) ? scope[key] : undefined;

const civilFormats = new Map();
const projectedKeys = new WeakMap();

function projectedKeyCount(rows, field, key) {
  if (!Array.isArray(rows) || typeof key !== "string") return 0;
  let byField = projectedKeys.get(rows);
  if (!byField) {
    byField = new Map();
    projectedKeys.set(rows, byField);
  }
  let keys = byField.get(field);
  if (!keys) {
    keys = new Map();
    for (const row of rows) {
      const value = own(row, field);
      if (typeof value === "string") {
        keys.set(value, (keys.get(value) ?? 0) + 1);
      }
    }
    byField.set(field, keys);
  }
  return keys.get(key) ?? 0;
}

function hasProjectedKey(rows, field, key) {
  return projectedKeyCount(rows, field, key) !== 0;
}

let timestampFormat;

export function formatTimestamp(value) {
  if (typeof value !== "number" && typeof value !== "string") return "";
  const date = new Date(value);
  if (!Number.isFinite(date.getTime())) return "";
  timestampFormat ??= new Intl.DateTimeFormat(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  });
  return timestampFormat.format(date);
}

export function textExcerpt(body, limit) {
  const text = typeof body === "string" ? body.replace(/\s+/g, " ").trim() : "";
  const characters = [];
  for (const codePoint of text) {
    if (characters.length === limit) {
      characters[limit - 1] = "…";
      return characters.join("");
    }
    characters.push(codePoint);
  }
  return text;
}

function formatCivilDate(value, style) {
  if (typeof value === "string" && !/^\d{4}-\d{2}-\d{2}$/.test(value)) {
    return "";
  }
  if (typeof value !== "string" && !Number.isSafeInteger(value)) return "";
  const date = typeof value === "string"
    ? new Date(value + "T00:00:00Z")
    : new Date(value * 86_400_000);
  if (
    !Number.isFinite(date.valueOf()) ||
    typeof value === "string" && date.toISOString().slice(0, 10) !== value
  ) {
    return "";
  }
  if (!civilFormats.has(style)) {
    civilFormats.set(
      style,
      new Intl.DateTimeFormat("en-US", {
        dateStyle: style,
        timeZone: "UTC",
      }),
    );
  }
  return civilFormats.get(style).format(date);
}

function readActionArgument(value, scope) {
  if (value && typeof value === "object" && Object.hasOwn(value, "recordArg")) {
    return Object.fromEntries(
      Object.entries(value.recordArg).map((
        [key, child],
      ) => [key, readActionArgument(child, scope)]),
    );
  }
  if (value && typeof value === "object" && Object.hasOwn(value, "arrayArg")) {
    return value.arrayArg.map((child) => readActionArgument(child, scope));
  }
  return read(value, scope);
}

function read(value, scope, candidate) {
  if (!isBinding(value)) return value;
  if (value.editorActive === true) {
    const row = scope?.[rowContext];
    const active = row?.root?.[editingRow];
    return Boolean(
      active && active.group === row.editorGroup &&
        active.key === own(scope, "$key"),
    );
  }
  if (Object.hasOwn(value, "childInput")) {
    return own(scope?.[childInputContext], value.childInput);
  }
  if (Object.hasOwn(value, "recordField")) {
    return own(scope?.value, value.recordField);
  }
  if (Object.hasOwn(value, "slot")) return own(scope, value.slot);
  if (Object.hasOwn(value, "root")) {
    return own(scope?.[rowContext]?.root ?? scope, value.root);
  }
  if (Object.hasOwn(value, "index")) return scope?.[rowContext]?.index;
  if (Object.hasOwn(value, "match")) return own(candidate, value.match);
  const readArg = (index) => read(value.args[index], scope, candidate);
  switch (value.op) {
    case "viewerIs": {
      const principal = read(value.value, scope, candidate);
      const viewer = (scope?.[rowContext]?.root ?? scope)?.[templateViewer];
      return typeof principal === "string" && principal === viewer?.id;
    }
    case "scopeLabel": {
      const state = (scope?.[rowContext]?.root ?? scope)
        ?.[templatePresentation];
      return state?.roomScoped
        ? state.roomTitle ?? value.unnamedRoom
        : value.base;
    }
    case "relatedRootKey": {
      const state = (scope?.[rowContext]?.root ?? scope)
        ?.[templatePresentation];
      return state?.relatedView ? state.relatedKey ?? "" : "";
    }
    case "relatedRootText":
    case "relatedHasKey": {
      const state = (scope?.[rowContext]?.root ?? scope)
        ?.[templatePresentation];
      const rows = own(state?.relatedView, value.collection);
      if (value.op === "relatedHasKey") {
        return hasProjectedKey(rows, value.field, read(value.key, scope));
      }
      const matched = Array.isArray(rows) &&
        rows.find((row) => row.$key === state.relatedKey);
      const field = own(matched, value.field);
      return typeof field === "string" ? field : "";
    }
    case "attachmentDirectoryAvailable": {
      const state = (scope?.[rowContext]?.root ?? scope)
        ?.[templatePresentation];
      return state?.attachmentDirectoryAvailable === true;
    }
    case "relatedIsSelected": {
      const state = (scope?.[rowContext]?.root ?? scope)
        ?.[templatePresentation];
      const key = read(value.key, scope);
      return typeof key === "string" && key === state?.relatedKey;
    }
    case "viewerCanWrite":
      return (scope?.[rowContext]?.root ?? scope)?.[templateViewer]
        ?.canWrite === true;
    case "textExcerpt":
      return textExcerpt(read(value.value, scope, candidate), value.limit);
    case "stringSlice": {
      const text = readArg(0);
      return typeof text === "string"
        ? text.slice(
          value.args.length > 1 ? readArg(1) : undefined,
          value.args.length > 2 ? readArg(2) : undefined,
        )
        : "";
    }
    case "principalBadge": {
      const principal = read(value.value, scope, candidate);
      return typeof principal === "string"
        ? principal.slice(-2).toUpperCase()
        : "";
    }
    case "firstProjectedBoolean":
      return own(read(value.rows, scope)?.[0], value.field) === true;
    case "projectedKeyCount":
      return projectedKeyCount(
        read(value.rows, scope, candidate),
        value.field,
        read(value.key, scope, candidate),
      );
    case "hasProjectedKey":
      return hasProjectedKey(
        read(value.rows, scope, candidate),
        value.field,
        read(value.key, scope, candidate),
      );
    case "not":
      return !readArg(0);
    case "and":
      return readArg(0) && readArg(1);
    case "eq":
      return readArg(0) === readArg(1);
    case "if":
      return readArg(0) ? readArg(1) : readArg(2);
    case "add":
      return readArg(0) + readArg(1);
    case "get":
      return own(readArg(0), readArg(1)) ?? null;
    case "coalesce":
      return readArg(0) ?? readArg(1);
    case "sumRows": {
      const rows = read(value.array, scope, candidate);
      if (!Array.isArray(rows)) return null;
      let sum = 0;
      for (const row of rows) {
        for (const field of value.fields) {
          const item = own(row, field);
          if (
            !Number.isSafeInteger(item) || !Number.isSafeInteger(sum + item)
          ) return null;
          sum += item;
        }
      }
      return sum;
    }
    case "itemState": {
      const item = (scope?.[rowContext]?.root ?? scope)?.[templateItem];
      if (value.field === "active") return item?.active === true;
      if (value.field === "loading") return item?.detail?.loading === true;
      if (value.field === "ready") return Boolean(item?.detail?.item);
      if (value.field === "error") return item?.detail?.error ?? "";
      if (value.field === "key") return item?.detail?.item?.key ?? "";
      return false;
    }
    case "itemValue": {
      const item = (scope?.[rowContext]?.root ?? scope)?.[templateItem]?.detail;
      const detail = item?.item;
      const source = !value.projection
        ? detail ?? item?.link
        : value.projection === "$item"
        ? detail
        : own(detail, value.projection);
      const field = own(source, value.field);
      if (value.type === "present") {
        return value.field === "$projection" ? source != null : field != null;
      }
      if (value.type === "dateTime") return formatTimestamp(field) || null;
      if (value.type === "integer") {
        return Number.isSafeInteger(field) ? field : null;
      }
      if (value.type === "text") {
        return typeof field === "string" ? field : null;
      }
      if (value.type === "boolean") {
        return typeof field === "boolean" ? field : null;
      }
      return null;
    }
    case "referenceState": {
      const references = (scope?.[rowContext]?.root ?? scope)
        ?.[templateReferences];
      return Boolean(references?.[value.mode]?.length);
    }
    case "windowState": {
      const window = (scope?.[rowContext]?.root ?? scope)?.[templateWindow];
      return window?.[value.field] === true;
    }
    case "searchState": {
      const search = (scope?.[rowContext]?.root ?? scope)?.[templateSearch];
      if (value.field === "query") return search?.query ?? "";
      if (value.field === "active") return Boolean(search);
      if (value.field === "ready") return Array.isArray(search?.hits);
      if (value.field === "hasMatches") return Boolean(search?.hits?.length);
      return false;
    }
    case "calendarField": {
      const period = own(scope?.[rowContext]?.root ?? scope, "period");
      const field = own(period, value.field);
      return typeof field === "string" ? field : "";
    }
    case "civilDate":
      return formatCivilDate(read(value.value, scope, candidate), value.style);
    case "some": {
      const rows = read(value.array, scope, candidate);
      return Array.isArray(rows) &&
        rows.some((row) => Boolean(read(value.test, scope, row)));
    }
  }
}

function permittedLink(value, attributes) {
  if (typeof value !== "string") return false;
  if (value.startsWith("#")) return true;
  if (
    attributes["data-external-link"] !== "" ||
    attributes.target !== "_blank" ||
    attributes.rel !== "noopener noreferrer"
  ) return false;
  try {
    const url = new URL(value);
    return (url.protocol === "http:" || url.protocol === "https:") &&
      !url.username && !url.password;
  } catch {
    return false;
  }
}

function bindProperties(
  attributes,
  element,
  scope,
  old,
  keepInput = false,
  all = attributes,
) {
  for (const [name, value] of Object.entries(attributes)) {
    if (name === "value" && keepInput) continue;
    const next = read(value, scope);
    if (next === old.get(name) && old.has(name)) continue;
    if (name === "disabled") element.disabled = Boolean(next);
    else if (name === "value" && element.tagName === "TEXTAREA") {
      element.defaultValue = next ?? "";
    } else if (
      name === "href" && !permittedLink(next, all)
    ) {
      throw new Error(
        "The template link does not have a permitted destination",
      );
    } else if (next == null) element.removeAttribute(name);
    else element.setAttribute(name, String(next));
    old.set(name, next);
  }
}

// Hold unsent edits while the authored verb and its resulting view catch up.
function bindAuthoredText(element, input, host, readValue) {
  const token = {};
  let pending;
  let generation = 0;
  let submitAfterWrite;
  let readySubmit;
  let timer;
  let writing = false;
  let composing = false;
  let failed = false;
  let disposed = false;

  function update() {
    if (disposed) return;
    const writable = host.canWriteInput();
    element.disabled = !writable;
    if (!writable) {
      clearTimeout(timer);
      timer = undefined;
      pending = undefined;
      submitAfterWrite = undefined;
      readySubmit = undefined;
    }
    if (!composing) {
      const value = pending ?? readValue();
      if (value !== element.value) element.value = value;
    }
    host.pendingInput(token, writable && (composing || pending !== undefined));
    if (
      pending !== undefined && timer === undefined && !writing && !failed &&
      !composing && host.canCommitInput()
    ) schedule();
    if (
      readySubmit && host.canCommitInput() &&
      readValue() === readySubmit.value
    ) {
      const task = readySubmit;
      queueMicrotask(() => {
        if (
          disposed || task !== readySubmit || !host.canCommitInput() ||
          readValue() !== task.value
        ) return;
        readySubmit = undefined;
        task.submit();
      });
    }
  }

  function commit() {
    timer = undefined;
    if (
      disposed || writing || composing || failed || pending === undefined ||
      !host.canCommitInput()
    ) return;
    const value = pending;
    const submitted = generation;
    writing = true;
    if (
      !host.commitInput(input.verb, input.arg, value, (accepted) => {
        writing = false;
        if (pending !== undefined && submitted === generation) {
          if (accepted) {
            pending = undefined;
            if (submitAfterWrite) {
              readySubmit = { value, submit: submitAfterWrite };
            }
          } else failed = true;
          submitAfterWrite = undefined;
        }
        update();
      })
    ) writing = false;
  }

  function schedule() {
    clearTimeout(timer);
    timer = setTimeout(commit, 150);
  }

  function edit() {
    if (disposed || composing || !host.canWriteInput()) return;
    pending = element.value;
    generation++;
    submitAfterWrite = undefined;
    readySubmit = undefined;
    failed = false;
    schedule();
    host.pendingInput(token, true);
  }

  element.addEventListener("compositionstart", () => {
    composing = true;
    update();
  });
  element.addEventListener("compositionend", () => {
    composing = false;
    edit();
  });
  element.addEventListener("input", edit);
  return {
    composing: () => composing,
    requestSubmit(form) {
      if (pending === undefined || composing) return false;
      submitAfterWrite = () => form.requestSubmit();
      if (timer !== undefined) clearTimeout(timer);
      commit();
      return true;
    },
    update,
    dispose() {
      disposed = true;
      clearTimeout(timer);
      host.pendingInput(token, false);
    },
  };
}

function compileElement(template) {
  if (!nodes.has(template.tag)) {
    throw new Error(`Unsupported template tag ${template.tag}`);
  }
  const { children, tag, attrs = {}, action, field, input } = template;
  for (const name of Object.keys(attrs)) {
    if (
      !/^(?:aria-[a-z-]+|data-[a-z-]+|class|id|type|href|name|value|disabled|required|maxlength|max|role|target|rel)$/
        .test(name) && !(tag === "cf-checkbox" && name === "checked")
    ) {
      throw new Error(`Unsupported template attribute ${name}`);
    }
  }
  const mountChildren = children.map(compile);
  const prototypes = new WeakMap();
  const entries = Object.entries(attrs).filter(([name]) =>
    (tag !== "cf-input" || name !== "value") &&
    (tag !== "cf-checkbox" || name !== "checked")
  );
  const bound = Object.fromEntries(
    entries.filter(([, value]) => isBinding(value)),
  );
  const fixed = Object.fromEntries(
    entries.filter(([name]) => !Object.hasOwn(bound, name)),
  );
  return (parent, before, initial, host) => {
    const document = parent.ownerDocument;
    let prototype = prototypes.get(document);
    if (!prototype) {
      prototype = document.createElement("template");
      const element = document.createElement(tag);
      bindProperties(fixed, element, {}, new Map(), false, attrs);
      prototype.content.append(element);
      prototypes.set(document, prototype);
    }
    const element = prototype.content.firstChild.cloneNode(false);
    const properties = new Map();
    let scope = initial;
    const draftKey = () =>
      host.permitsAction ? read(attrs["data-draft-key"], scope) : scope.formKey;
    const defaultValue = () => {
      const value = scope.defaults?.[field] ?? read(attrs.value, scope) ?? "";
      return tag === "cf-input" && typeof value !== "string" ? "" : value;
    };
    const authoredText = input &&
      bindAuthoredText(element, input, host, defaultValue);
    if (authoredText) {
      element.dataset.authoredText = "";
      textBindings.set(element, authoredText);
    }
    let composing = false;
    let previousDefault;
    let previousDraft;
    const releaseForm = tag === "form" && action?.local
      ? host.bindLocalForm?.(action.verb, () => element.reset())
      : undefined;
    let checkboxPort;
    let textPort;
    let pendingValue = "";
    let disposed = false;
    let closedDisclosure;
    const activateText = () => {
      closedDisclosure?.removeEventListener("toggle", activateText);
      if (disposed) return;
      closedDisclosure = element.closest("details:not([open])");
      if (closedDisclosure) {
        closedDisclosure.addEventListener("toggle", activateText);
        return;
      }
      textAdapter ??= loadTextAdapter();
      textAdapter.then(async ({ bindTextField }) => {
        if (disposed) return;
        textPort = bindTextField(element, {
          write: (next) => host.setDraft(draftKey(), field, next),
          reset() {
            host.setDraft(draftKey(), field, undefined);
            previousDraft = undefined;
            return defaultValue();
          },
        });
        textPort.publish(pendingValue);
        await textPort.ready;
        if (!disposed) delete element.dataset.textInput;
      }).catch((error) => {
        if (disposed) return;
        element.dataset.textInput = "unavailable";
        element.setAttribute("aria-disabled", "true");
        console.error(inputUnavailable, error);
        host.reportUnavailable?.(inputUnavailable);
      });
    };
    if (tag === "cf-input") {
      element.dataset.textInput = "loading";
      // A disclosure is mounted around its field after the field is created.
      queueMicrotask(activateText);
    } else if (field && !authoredText) {
      element.addEventListener("compositionstart", () => {
        composing = true;
        const form = element.form;
        if (form) form.dataset.composing = "true";
      });
      element.addEventListener("compositionend", () => {
        composing = false;
        const form = element.form;
        if (form) delete form.dataset.composing;
        host.setDraft(draftKey(), field, element.value);
        if (host.permitsAction) update(scope);
      });
      element.addEventListener("input", () => {
        host.setDraft(draftKey(), field, element.value);
      });
    }
    if (tag === "textarea" && attrs["data-enter-submit"] === "") {
      element.addEventListener("keydown", (event) => {
        if (
          event.key !== "Enter" || event.shiftKey || event.altKey ||
          event.ctrlKey || event.metaKey || event.isComposing || composing ||
          authoredText?.composing()
        ) return;
        const form = element.form;
        if (!form || !actionForms.has(form)) return;
        event.preventDefault();
        if (!authoredText?.requestSubmit(form)) form.requestSubmit();
      });
    }
    const clearFormDraft = () => {
      for (const field of element.querySelectorAll("[data-draft-key][name]")) {
        host.setDraft(field.dataset.draftKey, field.name, undefined);
      }
    };
    const closesDisclosure = tag === "form" &&
      attrs["data-close-details-on-reset"] === "";
    function closeDisclosure(disclosure, restoreFocus) {
      if (!disclosure?.isConnected) return;
      disclosure.open = false;
      if (restoreFocus) disclosure.querySelector(":scope > summary")?.focus();
    }
    if (closesDisclosure) {
      element.addEventListener("reset", () => {
        clearFormDraft();
        closeDisclosure(
          element.closest("details"),
          element.contains(element.ownerDocument.activeElement),
        );
      });
    }
    const editorToggle = Object.hasOwn(attrs, "data-editor-toggle");
    const editorSave = Object.hasOwn(attrs, "data-editor-save");
    if (editorToggle) {
      element.addEventListener("click", () => {
        host.toggleEditor?.(read(attrs["data-editor-toggle"], scope), element);
      });
    }
    const formText = () =>
      textBindings.get(element.querySelector("[data-authored-text]"));
    if (action) {
      if (tag === "form") actionForms.add(element);
      if (tag === "form" && host.permitsAction) {
        element.addEventListener("compositionstart", () => composing = true);
        element.addEventListener("compositionend", () => composing = false);
      }
      const activate = (event) => {
        if (
          attrs["data-activity-page"] !== undefined &&
          !host.canPage?.(attrs["data-activity-page"])
        ) return;
        if (tag === "form") {
          event.preventDefault();
          if (
            composing || element.dataset.composing ||
            formText()?.composing() || formText()?.requestSubmit(element)
          ) return;
          const pendingInput = element.querySelector(
            "cf-input[data-text-input]",
          );
          if (pendingInput) {
            if (pendingInput.dataset.textInput === "unavailable") {
              host.reportUnavailable?.(inputUnavailable);
            }
            return;
          }
        }
        if (
          ((tag === "form" || host.permitsAction) && host.saving()) ||
          host.permitsAction?.(action.local === true, action.verb) === false
        ) return;
        if (
          action.activation === "browser" &&
          !hasBrowserActivation(event)
        ) {
          host.reportUnavailable?.(activationRequired);
          return;
        }
        const args = Object.fromEntries(
          Object.entries(action.args ?? {}).map((
            [name, value],
          ) => [name, readActionArgument(value, scope)]),
        );
        if (tag === "form") {
          Object.assign(args, Object.fromEntries(new FormData(element)));
          for (
            const input of element.querySelectorAll(
              'input[type="date"][name], input[type="number"][name]',
            )
          ) {
            if (!Object.hasOwn(args, input.name)) continue;
            if (
              input.type === "number" && !input.required && input.value === ""
            ) {
              delete args[input.name];
              continue;
            }
            const value = input.type === "date"
              ? input.valueAsNumber / 86_400_000
              : input.valueAsNumber;
            if (!Number.isSafeInteger(value)) {
              host.reportUnavailable?.(
                input.type === "date"
                  ? "Choose a valid calendar date."
                  : "Enter a safe integer.",
              );
              return;
            }
            args[input.name] = value;
          }
        }
        const afterEdit = editorSave
          ? host.editorReceipt?.(
            read(attrs["data-editor-save"], scope),
            element,
          )
          : undefined;
        const disclosure = closesDisclosure ? element.closest("details") : null;
        const beganFocused = element.contains(
          element.ownerDocument.activeElement,
        );
        host.action(
          action.verb,
          args,
          tag === "form" ? scope.formKey : undefined,
          tag === "form" && host.permitsAction &&
            attrs["data-retain-input"] !== ""
            ? () => {
              clearFormDraft();
              element.reset();
              if (attrs["data-clear-public-search"] === "") {
                host.clearSearch?.();
              }
              afterEdit?.();
              if (disclosure) {
                const active = element.ownerDocument.activeElement;
                closeDisclosure(
                  disclosure,
                  beganFocused && active === element.ownerDocument.body,
                );
              }
            }
            : undefined,
          action.local === true,
          undefined,
          composer?.read(),
        );
      };
      if (tag === "cf-checkbox") {
        loadCheckbox().then(({ bindCheckbox }) => {
          if (disposed) return;
          checkboxPort = bindCheckbox(
            element,
            Boolean(read(attrs.checked, scope)),
            activate,
          );
        }).catch(() => {
          if (!disposed) {
            host.reportUnavailable?.(
              "The checkbox could not load. Reopen this view to retry.",
            );
          }
        });
      } else {element.addEventListener(
          tag === "form" ? "submit" : "click",
          activate,
        );}
    }
    const lazyDisclosure = tag === "details" &&
      attrs["data-mount-on-open"] === "";
    const childMounts =
      (lazyDisclosure ? mountChildren.slice(0, 1) : mountChildren)
        .map((mount) => mount(element, null, initial, host));
    const composer = tag === "form" && action && !action.local
      ? host.bindComposer?.(action.verb, element)
      : undefined;
    const hasSearchOutlet = attrs["data-public-search"] === "results" ||
      attrs["data-public-search"] === "status";
    let renderedSearch = null;
    function showSearch() {
      const search = host.search?.();
      if (renderedSearch === search) return;
      renderedSearch = search;
      element.replaceChildren();
      if (tag === "p") element.hidden = !search;
      if (!search) return;
      const add = (parent, tag, label) => {
        const child = document.createElement(tag);
        child.textContent = label;
        parent.append(child);
        return child;
      };
      const count = search.hits?.length ?? 0;
      const label = search.error ??
        (search.loading
          ? "Searching…"
          : `${count} ${count === 1 ? "match" : "matches"}`);
      if (tag === "p") {
        element.textContent = label;
        return;
      }
      add(element, "p", label).setAttribute("role", "status");
      if (!count || attrs["data-public-search"] === "status") return;
      const list = add(element, "ul", "");
      for (const hit of search.hits) {
        const item = add(list, "li", "");
        add(item, "strong", hit.title);
        if (hit.snippet) add(item, "p", hit.snippet);
      }
    }
    let disclosureMounts = [];
    function toggleDisclosure() {
      if (element.open) {
        if (!disclosureMounts.length) {
          disclosureMounts = mountChildren.slice(1)
            .map((mount) => mount(element, null, scope, host));
        }
      } else {
        for (const child of disclosureMounts) child.dispose();
        disclosureMounts = [];
      }
    }
    if (lazyDisclosure) element.addEventListener("toggle", toggleDisclosure);
    function update(next) {
      scope = next;
      if (editorToggle || editorSave) {
        element[editingRow] = scope[rowContext]?.editorGroup;
      }
      if (editorToggle && host.permitsAction) {
        const writable = host.permitsAction(false);
        element.hidden = !writable && attrs["data-readonly"] !== "disabled";
        element.disabled = !writable || host.saving() ||
          Boolean(read(attrs.disabled, scope));
      }
      if (hasSearchOutlet) showSearch();
      composer?.permit(host.allowAttachments());
      checkboxPort?.publish(Boolean(read(attrs.checked, scope)));
      bindProperties(
        bound,
        element,
        scope,
        properties,
        Boolean(authoredText || host.permitsAction && composing),
        attrs,
      );
      if (action && host.permitsAction) {
        const writable = host.permitsAction(action.local === true, action.verb);
        element.hidden = !writable && attrs["data-readonly"] !== "disabled" ||
          attrs["data-activity-page"] !== undefined &&
            !host.canPage?.(attrs["data-activity-page"]);
        if (tag === "form") {
          element.inert = !writable || (host.saving() && !formText());
        } else {
          const busy = host.busy?.() &&
            (tag === "button" || tag === "cf-button");
          element.disabled = !writable ||
            Boolean(read(attrs.disabled, scope)) ||
            (host.saving() && !busy);
          // Native disabling would move focus during an outstanding receipt.
          if (busy) element.setAttribute("aria-disabled", "true");
          else if (tag === "button" || tag === "cf-button") {
            const authored = read(attrs["aria-disabled"], scope);
            if (authored == null) element.removeAttribute("aria-disabled");
            else element.setAttribute("aria-disabled", String(authored));
          }
        }
      }
      authoredText?.update();
      if (
        field && !authoredText && !composing &&
        (draftKey() !== undefined || tag === "cf-input")
      ) {
        const fallback = defaultValue();
        const draft = host.getDraft(draftKey(), field);
        if (draft !== previousDraft || fallback !== previousDefault) {
          const value = draft ?? fallback;
          if (tag === "cf-input") {
            pendingValue = value;
            textPort?.publish(value);
          } else if (element.value !== value) element.value = value;
          previousDraft = draft;
          previousDefault = fallback;
        }
      }
      for (const child of childMounts) child.update(scope);
      for (const child of disclosureMounts) child.update(scope);
    }
    update(initial);
    parent.insertBefore(element, before);
    return {
      first: element,
      last: element,
      update,
      dispose() {
        authoredText?.dispose();
        disposed = true;
        closedDisclosure?.removeEventListener("toggle", activateText);
        checkboxPort?.dispose();
        textPort?.dispose();
        releaseForm?.();
        if (lazyDisclosure) {
          element.removeEventListener("toggle", toggleDisclosure);
        }
        for (const child of disclosureMounts) child.dispose();
        for (const child of childMounts) child.dispose();
        element.remove();
      },
    };
  };
}

let checkboxModule;
let checkboxAttempts = 0;

function loadCheckbox() {
  if (!checkboxModule) {
    const attempt = checkboxAttempts++;
    const url = "../bindings/cf-checkbox.js" +
      (attempt ? `?retry=${attempt}` : "");
    checkboxModule = import(url).catch((error) => {
      checkboxModule = undefined;
      throw error;
    });
  }
  return checkboxModule;
}

let buttonModule;
let buttonAttempts = 0;

function compileRegisteredButton(template) {
  const registered = compileElement(template);
  const native = compileElement({ ...template, tag: "button" });
  return (parent, before, initial, host) => {
    if (customElements.get("cf-button")) {
      return registered(parent, before, initial, host);
    }
    let scope = initial;
    let active = native(parent, before, scope, host);
    const anchor = parent.ownerDocument.createComment("");
    parent.insertBefore(anchor, active.first);
    const end = parent.ownerDocument.createComment("");
    parent.insertBefore(end, before);
    if (!buttonModule) {
      const attempt = buttonAttempts++;
      const url = "../bindings/cf-button.js" +
        (attempt ? `?retry=${attempt}` : "");
      buttonModule = import(url).catch(() => {
        buttonModule = undefined;
      });
    }
    buttonModule.then(() => {
      if (!active || !customElements.get("cf-button")) return;
      const focused = parent.ownerDocument.activeElement === active.first;
      active.dispose();
      active = registered(parent, end, scope, host);
      if (focused) active.first.focus({ preventScroll: true });
    });
    return {
      first: anchor,
      last: end,
      update(next) {
        scope = next;
        active.update(next);
      },
      dispose() {
        active.dispose();
        active = undefined;
        anchor.remove();
        end.remove();
      },
    };
  };
}

function compileEffectText(verb) {
  return (parent, before, _initial, host) => {
    const text = parent.ownerDocument.createTextNode("");
    parent.insertBefore(text, before);
    const unregister = host.bindEffectText?.(verb, text);
    return {
      first: text,
      last: text,
      update() {},
      dispose() {
        unregister?.();
        text.remove();
      },
    };
  };
}

function compileEffectDialog({ effectDialog, prompt, clear, stop }) {
  return (parent, before, _initial, host) => {
    const region = parent.ownerDocument.createElement("section");
    region.setAttribute("aria-label", "Dialog");
    parent.insertBefore(region, before);
    const unregister = host.bindEffectDialog?.(
      effectDialog,
      prompt,
      region,
      clear,
      stop,
    );
    return {
      first: region,
      last: region,
      update() {},
      dispose() {
        unregister?.();
        region.remove();
      },
    };
  };
}

function compileEffectRecord({ effectRecord, children }) {
  return (parent, before, _initial, host) => {
    const region = parent.ownerDocument.createElement("div");
    parent.insertBefore(region, before);
    const mounted = mountTemplate(region, children, {}, host);
    const unregister = host.bindEffectRecord?.(effectRecord, (state) => {
      mounted.update(state);
    });
    return {
      first: region,
      last: region,
      update() {},
      dispose() {
        unregister?.();
        mounted.dispose();
        region.remove();
      },
    };
  };
}

function compileText(template) {
  return (parent, before, initial) => {
    const text = parent.ownerDocument.createTextNode("");
    const update = (scope) => {
      const value = String(read(template, scope) ?? "");
      if (text.data !== value) text.data = value;
    };
    update(initial);
    parent.insertBefore(text, before);
    return { first: text, last: text, update, dispose: () => text.remove() };
  };
}

function itemChildrenControls(parent, before, spec, move) {
  const document = parent.ownerDocument;
  const empty = document.createElement("p");
  empty.className = "empty";
  empty.textContent = spec.empty;
  const pager = document.createElement("div");
  pager.className = "actions";
  const buttons = [-1, 1].map((step) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = step < 0 ? "Previous records" : "Next records";
    button.addEventListener("click", () => {
      if (button.getAttribute("aria-disabled") !== "true") move(step);
    });
    pager.append(button);
    return button;
  });
  parent.insertBefore(empty, before);
  parent.insertBefore(pager, before);
  return {
    first: empty,
    update(page, last, total, waiting) {
      empty.hidden = total > 0 || !spec.empty;
      pager.hidden = last === 0;
      buttons[0].setAttribute("aria-disabled", String(waiting || page === 0));
      buttons[1].setAttribute(
        "aria-disabled",
        String(waiting || page === last),
      );
    },
    dispose() {
      empty.remove();
      pager.remove();
    },
  };
}

function compileList(template) {
  const mountItem = compile(template.item);
  const byParent = new WeakMap();
  return (parent, before, initial, host) => {
    const start = parent.ownerDocument.createComment("");
    const end = parent.ownerDocument.createComment("");
    parent.insertBefore(start, before);
    parent.insertBefore(end, before);
    const items = new Map();
    const editorGroup = {};
    const identity = (row) => row[template.key ?? "key"];
    const spec =
      ["itemChildren", "itemPreview", "itemLocal"].includes(template.rows.op)
        ? template.rows
        : undefined;
    let page = 0;
    let latest = initial;
    let selected;
    const controls = spec && spec.op !== "itemPreview"
      ? itemChildrenControls(parent, end, spec, (step) => {
        if (spec.op === "itemChildren" && host.changeItemChildPage) {
          host.changeItemChildPage(page + step);
        } else {
          page += step;
          update(latest);
        }
      })
      : undefined;
    function update(scope) {
      latest = scope;
      let rows;
      if (spec) {
        const item = (scope[rowContext]?.root ?? scope)[templateItem]?.detail
          ?.item?.key;
        if (item !== selected) page = 0;
        selected = item;
        const view = host.itemChildren(spec, page);
        page = view.page;
        if (controls) {
          controls.update(page, view.last, view.total, view.waiting);
        }
        rows = view.rows;
      } else if (template.rows.op === "scopedRows") {
        const spec = template.rows;
        const source = spec.context === "view"
          ? read(spec.rows, scope)
          : own(scope[templatePresentation]?.relatedView, spec.rows.slot);
        rows = Array.isArray(source)
          ? source.filter((row) => read(spec.test, scope, row))
          : [];
      } else if (template.rows.op === "groupedChoices") {
        rows = host.groupedChoices(
          template.rows,
          read(template.rows.group, scope),
        );
      } else if (template.rows.referenceRows) {
        const references =
          (scope[rowContext]?.root ?? scope)[templateReferences];
        rows = references?.[template.rows.referenceRows] ?? [];
      } else {rows = (template.rows.searchHits || template.rows.windowRows)
          ? host.searchHits?.(
            template.searchFields,
            template.rows.windowRows,
          ) ?? []
          : read(template.rows, scope) ?? [];}
      if (template.parentField) {
        if (!Array.isArray(rows)) rows = [];
        let groups = byParent.get(rows);
        if (!groups) {
          groups = new Map();
          for (const row of rows) {
            const key = own(row, template.parentField);
            if (typeof key !== "string") continue;
            if (!groups.has(key)) groups.set(key, []);
            groups.get(key).push(row);
          }
          byParent.set(rows, groups);
        }
        rows = groups.get(own(scope, "$key")) ?? [];
      }
      if (template.textKey) {
        const occurrences = new Map();
        rows = (Array.isArray(rows) ? rows : []).flatMap((row) => {
          const text = own(row, template.textKey);
          if (typeof text !== "string") return [];
          const occurrence = occurrences.get(text) ?? 0;
          occurrences.set(text, occurrence + 1);
          return [{
            [template.textKey]: text,
            $key: JSON.stringify([text, occurrence]),
          }];
        });
      }
      if (template.order) {
        if (!Array.isArray(rows)) rows = [];
        const ranks = new Map(rows.map((row, index) => [
          identity(row),
          { ...row, rank: index + 1 },
        ]));
        const ordering = read(template.order, scope);
        const order = Array.isArray(ordering) ? ordering : [];
        const seen = new Set();
        const arranged = [];
        for (const row of order) {
          const key = identity(row);
          if (ranks.has(key) && !seen.has(key)) {
            seen.add(key);
            arranged.push(ranks.get(key));
          }
        }
        if (
          order.length === rows.length && arranged.length === rows.length &&
          ranks.size === rows.length
        ) {
          rows = arranged;
        } else {
          rows = rows.map((row, index) => ({ ...row, rank: index + 1 }));
        }
      }
      const keys = new Set();
      for (const row of rows) {
        const key = identity(row);
        if (
          (typeof key !== "string" && typeof key !== "number") ||
          keys.has(key)
        ) {
          throw new Error("Malformed template list identity");
        }
        keys.add(key);
      }
      for (const [key, item] of items) {
        if (!keys.has(key)) {
          item.dispose();
          items.delete(key);
        }
      }
      let anchor = controls?.first ?? end;
      for (let index = rows.length - 1; index >= 0; index--) {
        const row = rows[index];
        const key = identity(row);
        const context = template.key
          ? {
            ...row,
            [rowContext]: {
              root: scope[rowContext]?.root ?? scope,
              ...(template.parentField ? { parent: scope } : {}),
              index,
              editorGroup,
            },
          }
          : row;
        let item = items.get(key);
        if (item) {
          item.update(context);
          moveRange(parent, item, anchor);
        } else {
          item = mountItem(parent, anchor, context, host);
          items.set(key, item);
        }
        anchor = item.first;
      }
    }
    update(initial);
    return {
      first: start,
      last: end,
      update,
      dispose() {
        for (const item of items.values()) item.dispose();
        controls?.dispose();
        start.remove();
        end.remove();
      },
    };
  };
}

function moveRange(parent, { first, last }, before) {
  if (last.nextSibling === before) return;
  let current = first;
  while (current) {
    const next = current.nextSibling;
    if (parent.moveBefore && current.isConnected) {
      parent.moveBefore(current, before);
    } else parent.insertBefore(current, before);
    if (current === last) break;
    current = next;
  }
}

function compileRegion(template) {
  const arms = [template.no.map(compile), template.yes.map(compile)];
  return (parent, before, initial, host) => {
    const start = parent.ownerDocument.createComment("");
    const end = parent.ownerDocument.createComment("");
    parent.insertBefore(start, before);
    parent.insertBefore(end, before);
    let mounts = [];
    let previous;
    function update(scope) {
      const arm = read(template.test, scope) ? 1 : 0;
      if (arm !== previous) {
        for (const item of mounts) item.dispose();
        mounts = arms[arm].map((mount) => mount(parent, end, scope, host));
        previous = arm;
      } else for (const item of mounts) item.update(scope);
    }
    update(initial);
    return {
      first: start,
      last: end,
      update,
      dispose() {
        for (const item of mounts) item.dispose();
        start.remove();
        end.remove();
      },
    };
  };
}

function compileScope({ model, item }) {
  const mount = compile(item);
  return (parent, before, initial, host) => {
    const nested = (scope) => {
      const value = read(model, scope);
      const viewer = (scope?.[rowContext]?.root ?? scope)?.[templateViewer];
      return viewer && value && typeof value === "object"
        ? { ...value, [templateViewer]: viewer }
        : value;
    };
    const element = mount(parent, before, nested(initial), host);
    return {
      ...element,
      update: (scope) => element.update(nested(scope)),
    };
  };
}

function compileChild({ child, inputs, item }) {
  const mount = compile(item);
  const bindings = Object.entries(inputs ?? {});
  const childScope = (scope) => {
    if (bindings.length === 0) return scope;
    const values = Object.create(null);
    for (const [name, binding] of bindings) {
      const value = binding && typeof binding === "object" &&
          Object.hasOwn(binding, "parent")
        ? own(scope?.[rowContext]?.parent, binding.parent)
        : read(binding, scope);
      const kind = child.inputTypes[name];
      if (
        kind === "integer" && Number.isSafeInteger(value) ||
        kind === "boolean" && typeof value === "boolean" ||
        kind === "string" && typeof value === "string"
      ) {
        values[name] = value;
      }
    }
    return { ...scope, [childInputContext]: values };
  };
  const verbs = new Set([child.verb, ...(child.additionalVerbs ?? [])]);
  return (parent, before, initial, host) => {
    let scope = initial;
    const token = () => own(scope.$childBindings, child.site);
    const element = mount(parent, before, childScope(initial), {
      ...host,
      bindComposer: undefined,
      permitsAction: (local, verb) =>
        (local || typeof token() === "string") &&
        host.permitsAction?.(local, verb),
      action(verb, args, key, reset, local) {
        if (local) {
          host.action(verb, args, key, reset, true);
        } else if (verbs.has(verb) && typeof token() === "string") {
          host.action(verb, args, key, reset, false, {
            site: child.site,
            key: scope.$key,
            token: token(),
            owner: child.owner,
          });
        }
      },
    });
    return {
      ...element,
      update(next) {
        scope = next;
        element.update(childScope(next));
      },
    };
  };
}

function compile(template) {
  if (
    !template || typeof template !== "object" || isBinding(template)
  ) {
    return compileText(template);
  }
  let mount = factories.get(template);
  if (!mount) {
    mount = Object.hasOwn(template, "rows")
      ? compileList(template)
      : Object.hasOwn(template, "effectText")
      ? compileEffectText(template.effectText)
      : Object.hasOwn(template, "effectDialog")
      ? compileEffectDialog(template)
      : Object.hasOwn(template, "effectRecord")
      ? compileEffectRecord(template)
      : Object.hasOwn(template, "test")
      ? compileRegion(template)
      : Object.hasOwn(template, "model")
      ? compileScope(template)
      : Object.hasOwn(template, "child")
      ? compileChild(template)
      : template.tag === "cf-button"
      ? compileRegisteredButton(template)
      : compileElement(template);
    factories.set(template, mount);
  }
  return mount;
}

export function mountTemplate(parent, template, scope, host) {
  const mounts = template.map((description) =>
    compile(description)(parent, null, scope, host)
  );
  return {
    update(next) {
      for (const mounted of mounts) mounted.update(next);
    },
    dispose() {
      for (const mounted of mounts) mounted.dispose();
    },
  };
}

// Same-view tabs select rendered sections. They do not change admission or
// the subscription address.

function shellAddress(url, canonical) {
  if (canonical || !url.hash) return url.searchParams;
  return new URLSearchParams(url.hash.split("?", 2)[1]);
}

function withTab(url, canonical, tab) {
  const next = new URL(url);
  const query = shellAddress(next, canonical);
  if (tab === undefined) query.delete("tab");
  else query.set("tab", tab);
  if (!canonical && next.hash) {
    const hash = next.hash.split("?", 1)[0];
    next.hash = query.size ? hash + "?" + query : hash;
  }
  return next;
}

export function shellRouteKey(url, canonical) {
  return withTab(url, canonical, undefined).href;
}

export function showShellTabs(root, url, canonical, follow) {
  const panels = [...root.querySelectorAll("section[data-shell-panel]")];
  if (!panels.length) return false;
  const initial = panels[0].dataset.shellPanel;
  const requested = shellAddress(url, canonical).get("tab");
  const selected =
    panels.some((panel) => panel.dataset.shellPanel === requested)
      ? requested
      : initial;

  for (const panel of panels) {
    panel.hidden = panel.dataset.shellPanel !== selected;
  }
  for (const link of root.querySelectorAll("a[data-shell-tab]")) {
    const tab = link.dataset.shellTab;
    if (!panels.some((panel) => panel.dataset.shellPanel === tab)) {
      link.hidden = true;
      link.removeAttribute("aria-current");
      link.removeAttribute("href");
      link.onclick = null;
      continue;
    }
    link.hidden = false;
    link.href = withTab(url, canonical, tab === initial ? undefined : tab).href;
    link.onclick = follow;
    if (tab === selected) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  return true;
}
