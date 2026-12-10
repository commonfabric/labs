// Template descriptions have static elements and typed bindings to the render model.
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
const nodes = new Set([
  "a",
  "article",
  "button",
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
  "textarea",
]);

function read(value, scope) {
  return value && typeof value === "object" && Object.hasOwn(value, "slot")
    ? scope[value.slot]
    : value;
}

function bindProperties(attributes, element, scope, old) {
  for (const [name, value] of Object.entries(attributes)) {
    const next = read(value, scope);
    if (next === old.get(name) && old.has(name)) continue;
    if (name === "disabled") element.disabled = Boolean(next);
    else if (
      name === "href" && (typeof next !== "string" || !next.startsWith("#"))
    ) {
      throw new Error("Template links must target the current workspace");
    } else if (next == null) element.removeAttribute(name);
    else element.setAttribute(name, String(next));
    old.set(name, next);
  }
}

function compileElement(template) {
  if (!nodes.has(template.tag)) {
    throw new Error(`Unsupported template tag ${template.tag}`);
  }
  const { children, tag, attrs = {}, action, field } = template;
  for (const name of Object.keys(attrs)) {
    if (
      !/^(?:aria-[a-z-]+|data-[a-z-]+|class|id|type|href|name|value|disabled|required|maxlength|role)$/
        .test(name)
    ) {
      throw new Error(`Unsupported template attribute ${name}`);
    }
  }
  const mountChildren = children.map(compile);
  const prototypes = new WeakMap();
  const entries = Object.entries(attrs);
  const bound = Object.fromEntries(
    entries.filter(([, value]) =>
      value && typeof value === "object" && Object.hasOwn(value, "slot")
    ),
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
      bindProperties(fixed, element, {}, new Map());
      prototype.content.append(element);
      prototypes.set(document, prototype);
    }
    const element = prototype.content.firstChild.cloneNode(false);
    const properties = new Map();
    let scope = initial;
    let composing = false;
    let previousDefault;
    let previousDraft;
    if (field) {
      element.addEventListener("compositionstart", () => {
        composing = true;
        const form = element.form;
        if (form) form.dataset.composing = "true";
      });
      element.addEventListener("compositionend", () => {
        composing = false;
        const form = element.form;
        if (form) delete form.dataset.composing;
        host.setDraft(scope.formKey, field, element.value);
      });
      element.addEventListener("input", () => {
        host.setDraft(scope.formKey, field, element.value);
      });
    }
    if (action) {
      element.addEventListener(tag === "form" ? "submit" : "click", (event) => {
        if (tag === "form") {
          event.preventDefault();
          if (element.dataset.composing || host.saving()) return;
        }
        const args = Object.fromEntries(
          Object.entries(action.args ?? {}).map((
            [name, value],
          ) => [name, read(value, scope)]),
        );
        if (tag === "form") {
          Object.assign(args, Object.fromEntries(new FormData(element)));
        }
        host.action(
          action.verb,
          args,
          tag === "form" ? scope.formKey : undefined,
        );
      });
    }
    const childMounts = mountChildren.map((mount) =>
      mount(element, null, initial, host)
    );
    function update(next) {
      scope = next;
      bindProperties(bound, element, scope, properties);
      if (field && !composing) {
        const fallback = scope.defaults?.[field] ?? "";
        const draft = host.getDraft(scope.formKey, field);
        if (draft !== previousDraft || fallback !== previousDefault) {
          const value = draft ?? fallback;
          if (element.value !== value) element.value = value;
          previousDraft = draft;
          previousDefault = fallback;
        }
      }
      for (const child of childMounts) child.update(scope);
    }
    update(initial);
    parent.insertBefore(element, before);
    return {
      first: element,
      last: element,
      update,
      dispose: () => element.remove(),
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

function compileList(template) {
  const mountItem = compile(template.item);
  return (parent, before, initial, host) => {
    const start = parent.ownerDocument.createComment("");
    const end = parent.ownerDocument.createComment("");
    parent.insertBefore(start, before);
    parent.insertBefore(end, before);
    const items = new Map();
    function update(scope) {
      const rows = read(template.rows, scope);
      const keys = new Set();
      for (const row of rows) {
        if (
          (typeof row.key !== "string" && typeof row.key !== "number") ||
          keys.has(row.key)
        ) {
          throw new Error("Malformed template list identity");
        }
        keys.add(row.key);
      }
      for (const [key, item] of items) {
        if (!keys.has(key)) {
          item.dispose();
          items.delete(key);
        }
      }
      let anchor = end;
      for (const row of rows.toReversed()) {
        let item = items.get(row.key);
        if (item) {
          item.update(row);
          moveRange(parent, item, anchor);
        } else {
          item = mountItem(parent, anchor, row, host);
          items.set(row.key, item);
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
    const element = mount(parent, before, read(model, initial), host);
    return {
      ...element,
      update: (scope) => element.update(read(model, scope)),
    };
  };
}

function compile(template) {
  if (
    !template || typeof template !== "object" || Object.hasOwn(template, "slot")
  ) {
    return compileText(template);
  }
  let mount = factories.get(template);
  if (!mount) {
    mount = Object.hasOwn(template, "rows")
      ? compileList(template)
      : Object.hasOwn(template, "test")
      ? compileRegion(template)
      : Object.hasOwn(template, "model")
      ? compileScope(template)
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
