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

const fileSlots = new WeakMap();

function fileUrl(file, scope) {
  return "api/chat-files/" + encodeURIComponent(file.id) + "?" +
    new URLSearchParams(scope);
}

function fileLink(file, scope) {
  const link = document.createElement("a");
  link.href = fileUrl(file, scope);
  link.textContent = file.name;
  link.download = file.name;
  return link;
}

const fileDirectories = new WeakMap();

function bindFileDirectory(disclosure, slot, scope) {
  const status = document.createElement("p");
  status.setAttribute("role", "status");
  const list = document.createElement("ul");
  list.setAttribute("aria-label", "Room files");
  const refresh = document.createElement("button");
  refresh.type = "button";
  refresh.textContent = "Refresh files";
  refresh.className = "text-button";
  let request;
  let fresh = false;
  let signature;

  function clear() {
    request?.abort();
    request = undefined;
    slot.replaceChildren();
    list.replaceChildren();
  }

  async function load() {
    if (!disclosure.open || !disclosure.isConnected) return;
    if (!fresh) {
      status.textContent = "Reconnect to load room files.";
      slot.replaceChildren(status);
      return;
    }
    request?.abort();
    const current = new AbortController();
    request = current;
    status.textContent = "Loading files…";
    if (!slot.contains(list)) slot.append(status, list, refresh);
    try {
      const response = await fetch(
        "api/chat-files?" + new URLSearchParams(scope),
        {
          signal: current.signal,
        },
      );
      if (!response.ok) throw new Error("Could not list room files.");
      const { files } = await response.json();
      if (request !== current || !disclosure.open || !disclosure.isConnected) {
        return;
      }
      list.replaceChildren(...files.map((file) => {
        const item = document.createElement("li");
        item.append(fileLink(file, scope));
        return item;
      }));
      status.textContent = files.length ? "" : "No files in this room.";
    } catch {
      if (request !== current || !disclosure.open || !disclosure.isConnected) {
        return;
      }
      list.replaceChildren();
      status.textContent = "Could not list room files.";
    }
  }

  disclosure.addEventListener("toggle", () => {
    if (disclosure.open) void load();
    else clear();
  });
  refresh.addEventListener("click", () => void load());
  return (nextFresh, files) => {
    const next = files.map(({ id }) => id).join(",");
    const reload = nextFresh && (!fresh || next !== signature);
    fresh = nextFresh;
    signature = next;
    if (!fresh) {
      disclosure.open = false;
      clear();
    } else if (reload && disclosure.open) {
      void load();
    }
  };
}

function createRowUpload(key, scope) {
  const form = document.createElement("form");
  const label = document.createElement("label");
  label.textContent = "Attach a file";
  const input = document.createElement("input");
  input.type = "file";
  input.required = true;
  label.append(input);
  const send = document.createElement("button");
  send.type = "submit";
  send.textContent = "Upload";
  const status = document.createElement("span");
  status.setAttribute("role", "status");
  form.append(label, send, status);

  let id;
  let pending = false;
  input.addEventListener("change", () => {
    id = undefined;
    status.textContent = "";
  });
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const file = input.files[0];
    if (!file || pending || !form.isConnected) return;
    if (file.size === 0 || file.size > 2 * 1024 * 1024) {
      status.textContent = "Choose a non-empty file up to 2 MiB.";
      return;
    }
    id ??= crypto.randomUUID();
    pending = send.disabled = input.disabled = true;
    status.textContent = "Uploading…";
    const query = new URLSearchParams({
      ...scope,
      id,
      message: key,
      name: file.name,
    });
    try {
      const response = await fetch("api/chat-files?" + query, {
        method: "POST",
        headers: { "Content-Type": "application/octet-stream" },
        body: file,
      });
      if (!response.ok) {
        const result = await response.json().catch(() => null);
        throw new Error(
          result?.error?.message ??
            (response.status === 413
              ? "The attachment is too large."
              : "Upload failed. Try again."),
        );
      }
      form.reset();
      id = undefined;
      status.textContent = "File uploaded.";
    } catch (error) {
      status.textContent = error.message;
    } finally {
      pending = send.disabled = input.disabled = false;
    }
  });

  return form;
}

function createFileSlot(slot, key, scope) {
  const list = document.createElement("ul");
  list.setAttribute("aria-label", "Attachments");
  slot.append(list);
  let upload;
  let signature;
  return (files, editing) => {
    if (editing && !upload) {
      upload = createRowUpload(key, scope);
      slot.append(upload);
    } else if (!editing && upload) {
      upload.remove();
      upload = undefined;
    }
    const next = JSON.stringify(files);
    if (next === signature) return;
    signature = next;
    list.hidden = files.length === 0;
    list.replaceChildren(...files.map((file) => {
      const item = document.createElement("li");
      if (["image/png", "image/jpeg", "image/gif"].includes(file.mediaType)) {
        const image = document.createElement("img");
        image.src = fileUrl(file, { ...scope, preview: "true" });
        image.alt = "Preview of " + file.name;
        image.loading = "lazy";
        item.append(image);
      }
      item.append(fileLink(file, scope));
      return item;
    }));
  };
}

export function renderFiles(content, view, binding, session) {
  const { workload, instance, actor, canWrite, fresh } = session;
  const scope = instance ? { workload, instance } : { workload };
  const rows = Array.isArray(view[binding.source]) ? view[binding.source] : [];
  const available = fresh && Array.isArray(view[binding.output]);
  const files = available ? view[binding.output] : [];
  for (
    const directory of content.querySelectorAll(
      "details[data-row-file-directory]",
    )
  ) {
    const slot = directory.querySelector("[data-row-file-list]");
    directory.hidden = fresh && !available;
    if (!slot) continue;
    if (!fileDirectories.has(directory)) {
      fileDirectories.set(directory, bindFileDirectory(directory, slot, scope));
    }
    fileDirectories.get(directory)(available, files);
  }
  const owners = new Map(rows.map((row) => [row.$key, row.issuer]));
  const byKey = new Map();
  for (const file of files) {
    if (!byKey.has(file.messageId)) byKey.set(file.messageId, []);
    byKey.get(file.messageId).push(file);
  }
  for (const slot of content.querySelectorAll("[data-row-files]")) {
    const key = slot.dataset.rowFiles;
    const present = available && owners.has(key);
    const mayUpload = present && canWrite && binding.upload &&
      owners.get(key) === actor &&
      slot.dataset.rowFileUpload === "true";
    let control = fileSlots.get(slot);
    if (control?.key !== key) {
      slot.replaceChildren();
      control = { key, update: createFileSlot(slot, key, scope) };
      fileSlots.set(slot, control);
    }
    control.update(present ? byKey.get(key) ?? [] : [], mayUpload);
  }
}
