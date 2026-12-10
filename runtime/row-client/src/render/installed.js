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

function verbForm({ name, args }, send) {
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
    send(name, inputs, () => form.reset());
  });
  return { node: form, box };
}

export function mountInstalled(content, descriptor, send) {
  const visible = element("section", undefined, "panel");
  visible.setAttribute("aria-label", "Pattern view");
  const forms = element("section", undefined, "stack");
  forms.setAttribute("aria-label", "Pattern actions");
  const verbs = descriptor.verbs.map((verb) => verbForm(verb, send));
  forms.append(...verbs.map(({ node }) => node));
  content.replaceChildren(visible, forms);
  let previous;
  return {
    update({ view, canWrite, saving }) {
      if (view !== previous) {
        visible.replaceChildren(projection(view));
        previous = view;
      }
      forms.hidden = !canWrite || verbs.length === 0;
      for (const { box } of verbs) box.disabled = saving;
    },
    dispose() {
      visible.remove();
      forms.remove();
    },
  };
}
