const fileLimit = 2 * 1024 * 1024;
const bundleLimit = 8 * 1024 * 1024;
const countLimit = 8;

/** Bind one verified verb's attachment draft to the submitting form. */
export function bindComposer(form) {
  const slot = document.createElement("div");
  const placement = form.querySelector("[data-file-composer]");
  const submit = form.querySelector('[type="submit"]');
  if (placement) placement.append(slot);
  else if (submit) submit.before(slot);
  else form.append(slot);
  const label = document.createElement("label");
  label.textContent = "Attach files";
  const input = document.createElement("input");
  input.type = "file";
  input.multiple = true;
  label.append(input);
  const status = document.createElement("span");
  status.setAttribute("role", "status");
  const list = document.createElement("ul");
  list.setAttribute("aria-label", "Selected attachments");
  slot.append(label, status, list);
  let files = [];
  function renderSelection() {
    list.replaceChildren(...files.map((entry) => {
      const item = document.createElement("li");
      const remove = document.createElement("button");
      remove.type = "button";
      remove.textContent = "Remove " + entry.file.name;
      remove.addEventListener("click", () => {
        files = files.filter((file) => file !== entry);
        status.textContent = "";
        renderSelection();
      });
      item.append(remove);
      return item;
    }));
  }
  input.addEventListener("change", () => {
    const added = [...input.files];
    input.value = "";
    if (!added.length) return;
    if (added.some(({ size }) => size === 0 || size > fileLimit)) {
      status.textContent = "Choose nonempty files up to 2 MiB each.";
      return;
    }
    if (
      files.length + added.length > countLimit ||
      [...files.map(({ file }) => file), ...added].reduce(
          (bytes, file) => bytes + file.size,
          0,
        ) > bundleLimit
    ) {
      status.textContent = "Choose up to 8 files and 8 MiB per submission.";
      return;
    }
    status.textContent = "";
    files = [
      ...files,
      ...added.map((file) => ({
        file,
        id: globalThis.crypto.randomUUID(),
      })),
    ];
    renderSelection();
  });
  return {
    read() {
      if (!files.length || slot.hidden) return;
      const selected = files;
      return {
        files: selected,
        body: composeBody,
        clear() {
          const sent = new Set(selected.map(({ id }) => id));
          files = files.filter(({ id }) => !sent.has(id));
          status.textContent = "";
          renderSelection();
        },
      };
    },
    permit(writable) {
      slot.hidden = !writable;
      if (!writable && files.length) {
        files = [];
        renderSelection();
      }
    },
  };
}

function composeBody(event, files) {
  const header = new TextEncoder().encode(JSON.stringify({
    event,
    files: files.map(({ id, file }) => ({
      id,
      name: file.name,
      size: file.size,
    })),
  }));
  const length = new DataView(new ArrayBuffer(4));
  length.setUint32(0, header.length);
  return new Blob(
    [length.buffer, header, ...files.map(({ file }) => file)],
    { type: "application/octet-stream" },
  );
}
