import {
  editingRow,
  formatTimestamp,
  mountTemplate,
  templateItem,
  templatePresentation,
  templateReferences,
  templateSearch,
  templateViewer,
  templateWindow,
  textExcerpt,
} from "./template.js";

function httpUrl(value) {
  if (typeof value !== "string" || !URL.canParse(value)) return null;
  const url = new URL(value);
  return ["http:", "https:"].includes(url.protocol) &&
      !url.username && !url.password
    ? url.href
    : null;
}

function searchMetadata(value, kind) {
  if (kind === "text") return typeof value === "string" ? value : null;
  if (kind === "integer" || kind === "count") {
    return Number.isSafeInteger(value) && (kind === "integer" || value >= 0)
      ? value
      : null;
  }
  return kind === "dateTime" ? formatTimestamp(value) || null : null;
}

function projectionAllowsWrite(item, projection, field) {
  return Object.hasOwn(item, projection) && item[projection]?.[field] === true;
}

function itemChildPage(state, spec, requested) {
  const item = state.fresh ? state.item?.item : undefined;
  const collections = spec.sources.map((source) => {
    const projection = source.projection === "$item"
      ? item
      : item && Object.hasOwn(item, source.projection)
      ? item[source.projection]
      : undefined;
    const data = projection && Object.hasOwn(projection, source.collection)
      ? projection[source.collection]
      : undefined;
    return Array.isArray(data) ? data : [];
  });
  const wire = spec.op === "itemChildren" && item && state.item.childPage;
  const total = wire?.total ??
    collections.reduce((count, rows) => count + rows.length, 0);
  const last = Math.max(0, Math.ceil(total / spec.pageSize) - 1);
  const page = wire?.index ?? Math.min(Math.max(0, requested), last);
  let skip = wire ? 0 : page * spec.pageSize;
  let remaining = spec.pageSize;
  const rows = [];
  const keys = new Set();
  const aliases = new Set(
    spec.sources.flatMap(({ fields }) => Object.keys(fields)),
  );
  for (const [index, source] of spec.sources.entries()) {
    const collection = collections[index];
    if (skip >= collection.length) {
      skip -= collection.length;
      continue;
    }
    const visible = collection.slice(skip, skip + remaining);
    skip = 0;
    remaining -= visible.length;
    const fields = Object.entries(source.fields);
    for (const record of visible) {
      if (
        !record || typeof record !== "object" || Array.isArray(record) ||
        !Object.hasOwn(record, source.key)
      ) continue;
      const value = record[source.key];
      if (typeof value !== "string" && !Number.isSafeInteger(value)) continue;
      const key = `${source.projection}.${source.collection}:${value}`;
      if (keys.has(key)) continue;
      keys.add(key);
      const row = { $key: key };
      for (const alias of aliases) row[alias] = null;
      for (const [alias, [field, kind]] of fields) {
        const value = Object.hasOwn(record, field) ? record[field] : null;
        if (kind === "self" || kind === "manage") {
          const own = typeof value === "string" && value === state.viewer;
          row[alias] = kind === "self" ? own : own && state.canWrite &&
            projectionAllowsWrite(
              item,
              source.projection,
              source.permission ?? "canManageComments",
            );
        } else {
          row[alias] = kind === "httpUrl"
            ? httpUrl(value)
            : searchMetadata(value, kind);
        }
      }
      rows.push(row);
    }
    if (!remaining) break;
  }
  return { rows, page, last, total, waiting: state.item?.loading === true };
}

function itemReferenceRows(descriptor, state) {
  const config = descriptor.itemReferenceView;
  const window = descriptor.publicWindow;
  const selected = state.item?.item;
  if (!config || !window || !state.fresh || !selected) return undefined;
  const read = (name) =>
    Array.isArray(state.referenceView?.[name]) ? state.referenceView[name] : [];
  const targets = new Set(
    read(config.links)
      .filter((row) => row[config.source] === selected.key)
      .map((row) => row[config.target]),
  );
  const format = ($key, title, position) => {
    if (
      typeof $key !== "string" || typeof title !== "string" ||
      !Number.isSafeInteger(position)
    ) return undefined;
    const itemKey = descriptor.itemRoute === "number"
      ? $key.match(/^\[([1-9]\d*)\]$/)?.[1]
      : $key;
    return itemKey ? { $key, title, position, itemKey } : undefined;
  };
  const windowRows = read(window.window)
    .map((row) => format(row.$key, row[window.title], row[window.position]))
    .filter(Boolean);
  const linked = windowRows.filter((row) => targets.has(row.$key));
  for (const row of read(config.targets)) {
    if (!targets.has(row.key)) continue;
    const candidate = format(row.key, row[window.title], row[window.position]);
    if (candidate) linked.push(candidate);
  }
  const extra = config.additional;
  const declared = extra && selected[extra.rows];
  if (Array.isArray(declared)) {
    for (const row of declared) {
      const key = row[extra.key];
      if (targets.has(key)) continue;
      const candidate = format(key, row[extra.title], row[extra.position]);
      if (!candidate) continue;
      targets.add(key);
      linked.push(candidate);
    }
  }
  const choices = windowRows.filter((row) =>
    row.$key !== selected.key && !targets.has(row.$key)
  );
  return { linked, choices };
}

function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function labelFor(name) {
  if (name === "id") return "ID";
  if (name === "$key") return "Row ID";
  const label = name.replace(/[_-]/g, " ").replace(/([a-z])([A-Z])/g, "$1 $2");
  return label.charAt(0).toUpperCase() + label.slice(1);
}

function projection(value) {
  if (Array.isArray(value)) {
    if (!value.length) return element("p", "No items yet.", "empty");
    const list = element("ul", undefined, "installed-rows");
    for (const item of value) {
      const row = element("li");
      row.append(projection(item));
      list.append(row);
    }
    return list;
  }
  if (value !== null && typeof value === "object") {
    const fields = element("dl", undefined, "installed-fields");
    for (const [name, item] of Object.entries(value)) {
      const field = element("dd");
      field.append(projection(item));
      fields.append(element("dt", labelFor(name)), field);
    }
    return fields;
  }
  return element(
    "span",
    value === null
      ? "—"
      : typeof value === "boolean"
      ? value ? "Yes" : "No"
      : String(value),
  );
}

const argTypes = new Set(["string", "integer", "boolean", "json"]);

function fieldFor({ name, type, required }) {
  const label = element("label", labelFor(name), "field");
  const input = element(
    type === "boolean" ? "select" : type === "json" ? "textarea" : "input",
  );
  input.required = required !== false;
  if (type === "boolean") {
    for (
      const [value, text] of [["", "Choose…"], ["true", "Yes"], ["false", "No"]]
    ) {
      const option = element("option", text);
      option.value = value;
      input.append(option);
    }
  } else if (type === "integer") {
    input.type = "number";
    input.step = "1";
  } else if (type === "json") {
    input.placeholder = "JSON value";
  }
  label.append(input);
  input.addEventListener("input", () => input.setCustomValidity(""));
  return {
    label,
    input,
    read() {
      if (input.value === "" && required === false) return undefined;
      if (type === "boolean") return input.value === "true";
      if (type === "integer") {
        if (!Number.isSafeInteger(input.valueAsNumber)) {
          throw new Error("Enter a safe integer.");
        }
        return input.valueAsNumber;
      }
      if (type === "json") return JSON.parse(input.value);
      return input.value;
    },
  };
}

function verbForm({ name, args, acceptsAttachments }, send, bindComposer) {
  const form = element("form", undefined, "form");
  form.setAttribute("aria-label", labelFor(name));
  const box = element("fieldset", undefined, "panel installed-verb");
  box.append(element("legend", labelFor(name)));
  form.append(box);
  if (!args.every(({ type }) => argTypes.has(type))) {
    box.append(element("p", "This action requires an unsupported input type."));
    return { node: form, box };
  }
  const fields = args.map((argument) => fieldFor(argument));
  const submit = element("button", labelFor(name), "primary");
  submit.type = "submit";
  box.append(...fields.map(({ label }) => label), submit);
  const composer = acceptsAttachments && bindComposer?.(form);
  let composing = false;
  form.addEventListener("compositionstart", () => composing = true);
  form.addEventListener("compositionend", () => composing = false);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (composing || box.disabled) return;
    const inputs = Object.create(null);
    for (const [i, field] of fields.entries()) {
      try {
        const value = field.read();
        if (value !== undefined) inputs[args[i].name] = value;
      } catch (error) {
        field.input.setCustomValidity(
          args[i].type === "json" ? "Enter valid JSON." : error.message,
        );
        field.input.reportValidity();
        return;
      }
    }
    send(
      name,
      inputs,
      () => form.reset(),
      composer ? composer.read() : undefined,
    );
  });
  return { node: form, box, composer };
}

function mountAuthored(
  content,
  descriptor,
  send,
  fail,
  invokeLocal,
  bindComposer,
  onLocalUpdate,
) {
  const visible = element("section");
  visible.setAttribute("aria-label", "Pattern view");
  content.replaceChildren(visible);
  const verbs = new Map(descriptor.verbs.map(({ name, args }) => [name, args]));
  const attachmentVerbs = new Set(
    descriptor.verbs.filter((verb) => verb.acceptsAttachments).map((verb) =>
      verb.name
    ),
  );
  const localForms = new Map();
  const drafts = new Map();
  const effectSlots = new Map();
  const pendingInputs = new Set();
  const dialogs = new Set();
  let state;
  let mounted;
  let activeEditor;
  let editorEpoch = 0;

  function editorElements(marker, owner, root = visible) {
    return [...root.querySelectorAll(
      `[data-editor-${marker}="${CSS.escape(owner.key)}"]`,
    )].filter((element) => element[editingRow] === owner.group);
  }

  function changeEditor(next) {
    for (const key of activeEditor?.draftKeys ?? []) drafts.delete(key);
    activeEditor = next && { ...next, draftKeys: new Set() };
    editorEpoch++;
  }

  function trackEditor() {
    if (!activeEditor) return;
    const forms = editorElements("save", activeEditor);
    if (!forms.length) {
      changeEditor(undefined);
      return;
    }
    for (const form of forms) {
      for (const field of form.querySelectorAll("[data-draft-key]")) {
        activeEditor.draftKeys.add(field.dataset.draftKey);
      }
    }
  }

  function registerEffect(verb, connect) {
    let generation = 0;
    let close;
    const show = (id) => {
      const current = ++generation;
      close?.();
      close = undefined;
      if (!id) return;
      // deno-lint-ignore cf-imports/no-inline-module-import -- load only for an accepted effect
      void import("../streams/effect.js").then((display) => {
        if (current === generation && state.fresh) {
          close = connect(display, id);
        }
      }).catch(() => {
        if (current === generation) close?.();
      });
    };
    effectSlots.set(verb, show);
    return () => {
      show();
      effectSlots.delete(verb);
    };
  }
  let searchSource;
  let windowSource;
  const selections = new Map();
  const windowSelections = new Map();
  const groupedInputs = new WeakMap();
  const host = {
    groupedChoices(spec, group) {
      const source = spec.context === "related"
        ? state.relatedView
        : state.projectedView;
      const rows = source?.[spec.collection];
      if (!Array.isArray(rows) || typeof group !== "string") return [];
      let indexes = groupedInputs.get(rows);
      if (!indexes) groupedInputs.set(rows, indexes = new Map());
      const fields = spec.groupField + "\0" + spec.valueField;
      let byGroup = indexes.get(fields);
      if (!byGroup) {
        byGroup = new Map();
        indexes.set(fields, byGroup);
        for (const row of rows) {
          const { issuer } = row;
          const key = row[spec.groupField];
          const value = row[spec.valueField];
          if (
            typeof issuer !== "string" || typeof key !== "string" ||
            typeof value !== "string"
          ) continue;
          if (!byGroup.has(key)) byGroup.set(key, new Map());
          const counts = byGroup.get(key);
          if (!counts.has(value)) counts.set(value, new Set());
          counts.get(value).add(issuer);
        }
      }
      const values = byGroup.get(group);
      return spec.choices.flatMap((value) => {
        const actors = values?.get(value);
        const count = actors?.size ?? 0;
        return (spec.mode === "present") === (count > 0)
          ? [{
            $key: value,
            group,
            value,
            count,
            mine: actors?.has(state.viewer) ?? false,
          }]
          : [];
      });
    },
    itemChildren: (spec, page) => itemChildPage(state, spec, page),
    changeItemChildPage: descriptor.itemChildPaging
      ? (page) => state.changeChildPage?.(page)
      : undefined,
    searchHits(fields, windowRows) {
      const hits = state.search?.hits;
      const window = state.publicWindow;
      if (hits !== searchSource || window !== windowSource) {
        searchSource = hits;
        windowSource = window;
        selections.clear();
        windowSelections.clear();
      }
      const cache = windowRows ? windowSelections : selections;
      if (!cache.has(fields)) {
        const selected = Object.entries(fields ?? {});
        const binding = descriptor.publicWindow;
        const from = windowRows ? window : hits;
        const rows = (Array.isArray(from) ? from : []).map((hit) => {
          const { key, title, body, number, score } = windowRows
            ? {
              key: hit.$key,
              title: hit[binding.title],
              body: hit[binding.body],
              number: hit[binding.position],
            }
            : hit;
          const excerpt = textExcerpt(body, 180);
          const itemKey = descriptor.itemRoute === "number"
            ? key.match(/^\[([1-9]\d*)\]$/)?.[1] ?? ""
            : key;
          const row = {
            $key: key,
            title,
            body,
            excerpt,
            position: number,
            score,
            itemKey,
          };
          for (const [name, [projection, field, kind]] of selected) {
            const summary = Object.hasOwn(hit, projection)
              ? hit[projection]
              : null;
            row[name] = searchMetadata(
              summary && Object.hasOwn(summary, field) ? summary[field] : null,
              kind,
            );
          }
          return row;
        });
        cache.set(fields, rows);
      }
      return cache.get(fields);
    },
    permitsAction: (local, verb) =>
      local ? Boolean(invokeLocal) : state.canWrite || (state.fresh &&
        Object.hasOwn(descriptor.sessionPlan?.events ?? {}, verb) &&
        !Object.hasOwn(descriptor.sessionTransfers ?? {}, verb)),
    toggleEditor(key, control) {
      if (
        typeof key !== "string" || !state.fresh || !state.canWrite ||
        state.saving
      ) return;
      const row = control.closest("article,li") ?? visible;
      const owner = { key, group: control[editingRow] };
      const opened = activeEditor?.key !== key ||
        activeEditor.group !== owner.group;
      changeEditor(opened ? owner : undefined);
      onLocalUpdate?.();
      const focus = opened
        ? editorElements("save", owner, row)[0]?.querySelector(
          "textarea,input,select,cf-input",
        )
        : editorElements("toggle", owner, row)[0];
      focus?.focus();
    },
    editorReceipt(key, form) {
      const epoch = editorEpoch;
      const row = form.closest("article,li") ?? visible;
      const owner = { key, group: form[editingRow] };
      return () => {
        if (
          key !== activeEditor?.key || owner.group !== activeEditor.group ||
          epoch !== editorEpoch
        ) return;
        const focused = form.contains(form.ownerDocument.activeElement);
        changeEditor(undefined);
        onLocalUpdate?.();
        if (focused) editorElements("toggle", owner, row)[0]?.focus();
      };
    },

    bindComposer(verb, form) {
      if (attachmentVerbs.has(verb)) return bindComposer?.(form);
    },
    allowAttachments: () => state.allowAttachments,
    reportUnavailable: fail,
    canWriteInput: () => state.fresh && state.canWrite,
    canCommitInput: () => state.fresh && state.canWrite && !state.saving,
    pendingInput(token, pending) {
      if (pending === pendingInputs.has(token)) return;
      if (pending) pendingInputs.add(token);
      else pendingInputs.delete(token);
      queueMicrotask(() => {
        if (visible.isConnected) onLocalUpdate?.();
      });
    },
    commitInput(verb, arg, value, settled) {
      return send(verb, { [arg]: value }, undefined, undefined, settled);
    },
    saving: () => state.saving || pendingInputs.size > 0,
    search: () => state.search,
    clearSearch() {
      if (visible.isConnected) invokeLocal?.("clearPublicSearch");
    },
    canPage: (direction) => Boolean(state.activityPaging?.[direction]),
    busy: () => state.busy,
    // Authored forms keep native input values until their action is accepted.
    getDraft: (key, field) => drafts.get(key)?.get(field),
    setDraft(key, field, value) {
      if (typeof key !== "string") return;
      if (value === undefined) {
        const form = drafts.get(key);
        form?.delete(field);
        if (form?.size === 0) drafts.delete(key);
      } else {
        if (!drafts.has(key)) drafts.set(key, new Map());
        drafts.get(key).set(field, value);
      }
    },
    bindLocalForm(verb, reset) {
      localForms.set(verb, reset);
      return () => {
        if (localForms.get(verb) === reset) localForms.delete(verb);
      };
    },
    bindEffectText(verb, node) {
      return registerEffect(
        verb,
        (display, id) => display.displayEffectText(node, id),
      );
    },
    bindEffectRecord(verb, update) {
      return registerEffect(
        verb,
        (display, id) => display.displayEffectRecord(update, id),
      );
    },
    bindEffectDialog(verb, prompt, region, clear, stop) {
      if (clear) {
        let disposed = false;
        let dialog;
        const refresh = () => dialog?.setFresh(state.fresh);
        dialogs.add(refresh);
        // deno-lint-ignore cf-imports/no-inline-module-import -- only dialog templates load this reader
        void import("../streams/effect.js").then(({ mountEffectDialog }) => {
          if (disposed) return;
          const url = new URL(
            "api/dialog/subscribe",
            region.ownerDocument.baseURI,
          );
          url.search = new URLSearchParams({ workload: descriptor.id, verb });
          dialog = mountEffectDialog(region, {
            url,
            clear: () => {
              if (state.canWrite && !state.saving) send(clear, {}, () => {});
            },
            ...(stop
              ? {
                stop: async (id) => {
                  if (!state.canWrite || !state.fresh) return;
                  try {
                    const response = await fetch(
                      new URL("api/dialog/stop", region.ownerDocument.baseURI),
                      {
                        method: "POST",
                        headers: { "Content-Type": "application/json" },
                        body: JSON.stringify({
                          workload: descriptor.id,
                          verb,
                          id,
                        }),
                      },
                    );
                    // A Clear can remove the turn before this request arrives.
                    if (response.ok || response.status === 404) return;
                  } catch {
                    // The transcript remains authoritative after transport failure.
                  }
                  if (!disposed) fail("Could not request Stop for this turn.");
                },
              }
              : {}),
          });
          refresh();
        }).catch(() => {
          if (!disposed) fail("Could not open the local dialog.");
        });
        return () => {
          disposed = true;
          dialogs.delete(refresh);
          dialog?.setFresh(false);
        };
      }

      let mountedDialog;
      let disposed = false;
      let generation = 0;
      // deno-lint-ignore cf-imports/no-inline-module-import -- only dialog templates load this reader
      const ready = import("../streams/effect.js").then(
        ({ mountEffectDialog }) => {
          if (!disposed) mountedDialog = mountEffectDialog(region);
        },
      ).catch(() => {
        if (!disposed) fail("Could not open the local dialog.");
      });
      const show = (id, args) => {
        if (!id) {
          generation++;
          mountedDialog?.clear();
          return;
        }
        const current = generation;
        void ready.then(() => {
          if (!disposed && state.fresh && generation === current) {
            mountedDialog?.append(id, args[prompt]);
          }
        });
      };
      effectSlots.set(verb, show);
      return () => {
        disposed = true;
        show();
        effectSlots.delete(verb);
      };
    },
    action(verb, supplied, _key, reset, local, child, attachments) {
      if (local) {
        invokeLocal?.(verb, supplied, reset);
        return;
      }
      const fields = verbs.get(verb);
      if (!fields) return;
      const args = Object.create(null);
      for (const { name, type, required } of fields) {
        if (name === child?.owner) continue;
        const value = Object.hasOwn(supplied, name)
          ? supplied[name]
          : undefined;
        if (value === undefined && required === false) continue;
        if (
          (type === "string" && typeof value === "string") ||
          (type === "boolean" && typeof value === "boolean") ||
          (type === "integer" && Number.isSafeInteger(value)) ||
          (type === "json" && value !== undefined)
        ) {
          args[name] = value;
        } else {
          fail(`Enter a valid value for ${labelFor(name)}.`);
          return;
        }
      }
      if (child) {
        args.$child = { site: child.site, key: child.key, token: child.token };
      }
      send(verb, args, (receipt) => {
        reset?.();
        const id = receipt?.effectId;
        if (
          state.fresh && typeof id === "string" &&
          /^cfrow1:[a-f0-9]{64}$/.test(id)
        ) {
          effectSlots.get(verb)?.(id, args);
        }
      }, attachments);
    },
  };
  return {
    update(next) {
      state = next;
      if (activeEditor !== undefined && (!next.fresh || !next.canWrite)) {
        changeEditor(undefined);
      }
      if (!next.fresh) { for (const show of effectSlots.values()) show(); }
      for (const refresh of dialogs) refresh();
      visible.dataset.canWrite = String(next.canWrite);
      const model = {
        ...next.view,
        [templatePresentation]: {
          roomScoped: next.roomScoped,
          roomTitle: next.roomTitle,
          relatedKey: next.relatedKey,
          relatedView: next.relatedView,
          attachmentDirectoryAvailable: next.attachmentDirectoryAvailable,
        },
        [templateReferences]: itemReferenceRows(descriptor, next),
        [templateWindow]: {
          hasRows: Boolean(next.publicWindow?.length),
          more: next.activityPaging?.more === true,
          fewer: next.activityPaging?.fewer === true,
        },
        [templateViewer]: {
          id: next.viewer,
          canWrite: next.fresh && next.canWrite,
        },
        [editingRow]: activeEditor,
        [templateSearch]: next.search,
        [templateItem]: {
          active: next.itemActive,
          detail: next.fresh ? next.item : undefined,
        },
      };
      if (mounted) mounted.update(model);
      else mounted = mountTemplate(visible, descriptor.template, model, host);
      trackEditor();
    },
    resetLocalForm(verb) {
      localForms.get(verb)?.();
    },
    dispose() {
      editorEpoch++;
      mounted?.dispose();
      visible.remove();
    },
  };
}

const itemDetails = new WeakMap();

export function renderItemDetail(content, detail, board) {
  let section = content.querySelector(":scope > [data-installed-item]");
  const list = content.querySelector("[data-item-list]");
  if (list) list.hidden = detail !== undefined;
  if (detail === undefined) {
    section?.remove();
    return;
  }
  if (!section) {
    section = element("section", undefined, "panel");
    section.dataset.installedItem = "";
    section.dataset.itemDetail = "";
    section.setAttribute("aria-label", "Record detail");
    content.append(section);
  }
  if (itemDetails.get(section) === detail) return;
  itemDetails.set(section, detail);
  const back = element("a", "Back to records");
  back.href = board;
  section.replaceChildren(
    back,
    element("h2", "Record detail"),
    detail.item
      ? projection(detail.item)
      : element("p", detail.error ?? "Loading record…"),
  );
}

export function renderRelatedCollection(content, selection) {
  const host = content.querySelector("[data-related-collection]");
  if (!host) return;
  let panel = host.querySelector(":scope > [data-related-records]");
  if (!selection) {
    panel?.remove();
    return;
  }
  if (!panel) {
    panel = element("section");
    panel.dataset.relatedRecords = "";
    panel.dataset.relatedPanel = "";
    panel.setAttribute("aria-label", "Related records");
    host.append(panel);
  }
  const heading = element("h3", "Related records");
  heading.dataset.relatedHeading = "";
  const close = element("button", "Close related records");
  close.type = "button";
  close.dataset.relatedClose = "";
  panel.replaceChildren(
    heading,
    close,
    selection.view
      ? projection(selection.view)
      : element("p", selection.error ?? "Loading related records…"),
  );
}

export function mountInstalled(
  content,
  descriptor,
  send,
  fail,
  invokeLocal,
  bindComposer,
  onLocalUpdate,
) {
  if (Array.isArray(descriptor.template)) {
    return mountAuthored(
      content,
      descriptor,
      send,
      fail,
      invokeLocal,
      bindComposer,
      onLocalUpdate,
    );
  }
  const visible = element("section", undefined, "panel");
  visible.setAttribute("aria-label", "Pattern view");
  const forms = element("section", undefined, "stack");
  forms.setAttribute("aria-label", "Pattern actions");
  const verbs = descriptor.verbs.map((verb) =>
    verbForm(verb, send, bindComposer)
  );
  forms.append(...verbs.map(({ node }) => node));
  content.replaceChildren(visible, forms);
  let previous;
  return {
    update({ view, canWrite, saving, allowAttachments }) {
      if (view !== previous) {
        visible.replaceChildren(projection(view));
        previous = view;
      }
      forms.hidden = !canWrite || verbs.length === 0;
      for (const { box, composer } of verbs) {
        box.disabled = saving;
        if (composer) composer.permit(allowAttachments);
      }
    },
    dispose() {
      visible.remove();
      forms.remove();
    },
  };
}
