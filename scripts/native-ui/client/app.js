// @ts-check
/// <reference path="./scene.d.ts" />
/** @param {string} id */
function required(id) {
  const el = document.getElementById(id);
  if (!el) throw Error("Missing scene element");
  return el;
}
const root = required("root");
/** @template {keyof HTMLElementTagNameMap} K @param {K} name */
const $ = (name) => document.createElement(name);
/** @type {Map<string,SceneSurface>} */
const surfaces = new Map();
/** @type {EventSource} */
let stream;
/** @type {SceneNode} */
let current;
let serial = 0, shown = 0, changing = false;

const drafts = new Map();

required("design").textContent = DATA.css;
/** @param {unknown} problem */
function fail(problem) {
  stream?.close();
  for (const surface of surfaces.values()) surface.dispose();
  surfaces.clear();
  root.replaceChildren();
  const error = required("failure");
  error.textContent = String(problem);
  error.hidden = false;
}
globalThis.addEventListener("error", (e) => fail(e.message));
globalThis.addEventListener("unhandledrejection", (e) => fail(e.reason));
/** @param {SceneNode} n @param {(node:SceneNode)=>void} fn */
function visit(n, fn) {
  fn(n);
  for (const c of n.children) visit(c, fn);
}
/** @param {string} message */
function refused(message) {
  changing = false;
  document.body.classList.remove("waiting");
  const error = required("failure");
  error.textContent = message;
  error.hidden = false;
}
/** @param {SceneNode} n */
function activate(n, text = "") {
  if (!n.action || changing) return;
  changing = true;
  document.body.classList.add("waiting");
  fetch("event/" + session, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ action: n.action, value: n.value, text }),
  }).then((r) => {
    if (r.status === 409) refused("Action expired. Use the latest controls.");
    else if (!r.ok) fail("Session unavailable.");
  }).catch(fail);
}
/** @param {SceneNode} tree */
function render(tree) {
  if (tree.kind !== "web-page" && tree.kind !== "gpu-surface") {
    throw Error("Unrecognized scene package.");
  }
  document.body.classList.remove("waiting");
  current = tree;
  document.title = tree.text;
  const old = root.querySelector("form")?.querySelector("input");
  const writing = old === document.activeElement;
  const offset = old?.selectionStart;
  const oldFocus = document.activeElement instanceof HTMLElement
    ? document.activeElement.dataset.key
    : undefined;
  const pane = root.querySelector("[data-scroll]");
  const previous = pane?.scrollTop || 0;
  let selection = 0;
  visit(tree, (n) => {
    if (n.kind === "gpu-point" && n.style === "active") selection = n.value;
  });
  const switched = selection !== shown;
  if (old) drafts.set(shown, old.value);
  const mounted = new Set();
  /** @param {SceneNode} n @returns {HTMLElement} */
  function draw(n) {
    /** @type {HTMLElement} */
    let el;
    switch (n.kind) {
      case "web-browser":
        el = directoryControl(n);
        break;
      case "web-group":
        el = $("div");
        break;
      case "web-heading":
        el = $("h2");
        break;
      case "web-text":
        el = $("p");
        break;
      case "web-status":
        el = $("span");
        el.setAttribute("role", "status");
        el.textContent = n.text;
        break;
      case "web-link": {
        if (!["scene", "card", "split"].includes(n.key)) {
          throw Error("Unknown destination");
        }
        el = $("a");
        el.setAttribute("href", "#" + n.key + "/" + selection);
        el.textContent = n.text;
        break;
      }
      case "gpu-surface": {
        if (n.style !== DATA.digest || !n.key || mounted.has(n.key)) {
          throw Error("Invalid surface");
        }
        mounted.add(n.key);
        let surface = surfaces.get(n.key);
        if (!surface) {
          el = $("div");
          el.className = "sky";
          el.role = "group";
          surface = new Surface(el, DATA, activate);
          surfaces.set(n.key, surface);
        }
        surface.host.ariaLabel = n.text;
        surface.host.style.setProperty("--height", n.size + "px");
        surface.update(n.children);
        return surface.host;
      }
      case "web-input": {
        el = $("form");

        const input = $("input"), button = $("button");
        input.type = "text";
        input.placeholder = n.text;
        input.maxLength = 500;
        input.autocomplete = "off";
        input.setAttribute("aria-label", n.text);
        input.disabled = !n.action;
        input.value = drafts.get(n.value) || "";
        button.type = "submit";
        button.title = n.key;
        button.setAttribute("aria-label", n.key);
        const updateInput = () =>
          button.disabled = !input.value.trim() || !n.action;
        input.oninput = updateInput;
        updateInput();
        el.append(input, button);
        el.onsubmit = (e) => {
          e.preventDefault();
          if (button.disabled || changing) return;
          const text = input.value;
          input.value = "";
          updateInput();
          activate(n, text);
        };
        break;
      }
      case "web-button": {
        el = $("button");
        const surface = surfaces.values().next().value;
        if (!surface) throw Error("Missing scene");
        el.dataset.key = n.key;
        el.title = n.text;
        const update = () => {
          if (n.key === "pause") {
            el.setAttribute("aria-pressed", String(surface.pause));
            el.title = surface.pause ? n.style : n.text;
          }
          el.setAttribute("aria-label", el.title);
        };
        update();
        el.onclick = () => {
          surface.tool(n.key);
          update();
        };
        break;
      }
      default:
        throw Error("Unsupported component " + n.kind);
    }
    el.className = n.style;
    if (n.kind === "web-heading" || n.kind === "web-text") {
      el.textContent = n.text;
    }
    if (n.kind === "web-heading" && n.action) {
      const button = $("button");
      button.title = n.key;
      button.setAttribute("aria-label", n.key);
      button.onclick = () => {
        const field = $("input");
        field.value = n.text;
        field.setAttribute("aria-label", n.key);
        field.maxLength = Math.max(n.text.length, n.size || 500);
        const cancel = () => el.replaceChildren(n.text, button);
        field.onkeydown = (e) => {
          if (e.isComposing) return;
          if (e.key === "Escape") cancel();
          if (e.key === "Enter") {
            e.preventDefault();
            const next = field.value.trim();
            if (next && next !== n.text) activate(n, next);
            cancel();
          }
        };
        field.onblur = cancel;
        el.replaceChildren(field);
        field.select();
        field.focus();
      };
      el.append(button);
    }
    for (const c of n.children) el.append(draw(c));
    if (el.matches(".scroll")) el.dataset.scroll = "";
    return el;
  }
  const solo = tree.kind === "gpu-surface";
  const mode = solo ? "solo" : tree.style;
  if (root.className !== mode) {
    for (const surface of surfaces.values()) surface.tool("home");
  }
  root.className = mode;
  root.replaceChildren(...(solo ? [tree] : tree.children).map(draw));
  if (solo) {
    const back = $("a");
    back.href = "#split/" + selection;
    back.textContent = "↙ Discussions";
    root.append(back);
  }
  for (const [key, surface] of surfaces) {
    if (!mounted.has(key)) {
      surface.dispose();
      surfaces.delete(key);
    }
  }

  if (!switched) {
    const scroller = root.querySelector("[data-scroll]");
    if (scroller) {
      scroller.scrollTop = changing ? scroller.scrollHeight : previous;
    }
    if (writing) {
      const next = root.querySelector("form")?.querySelector("input");
      next?.focus({ preventScroll: true });
      next?.setSelectionRange(offset ?? null, offset ?? null);
    } else if (oldFocus) {
      const target = root.querySelector(
        '[data-key="' + CSS.escape(oldFocus) + '"]',
      );
      if (target instanceof HTMLElement) target.focus({ preventScroll: true });
    }
  }
  shown = selection;
  changing = false;
  root.dataset.frame = String(++serial);
}
let session = crypto.randomUUID();
/** @param {number} id */
function gotoItem(id, mode = "split") {
  stream?.close();
  session = crypto.randomUUID();
  changing = true;
  document.body.classList.add("waiting");
  stream = new EventSource("stream/" + mode + "/" + id + "/" + session);
  stream.onmessage = (e) => {
    const frame = JSON.parse(e.data);
    if (frame.actionError) return refused(frame.actionError);
    required("failure").hidden = true;
    render(frame);
  };
  stream.onerror = () => fail("The subscription closed. Reopen the view.");
}
function navigate() {
  const [, mode, raw] = /^#(card|split|scene)\/(\d+)$/.exec(location.hash) ||
    [];
  gotoItem(
    DATA.directory.some(([id]) => id === Number(raw))
      ? Number(raw)
      : DATA.directory[0][0],
    mode,
  );
}
addEventListener("hashchange", navigate);
navigate();
/** @param {SceneNode} n */
function directoryControl(n) {
  const bar = $("div"),
    search = $("input"),
    results = $("div"),
    chapter = $("span");
  const entries = DATA.directory;
  visit(current, (x) => {
    if (x.kind === "gpu-point") {
      const pair = entries.find(([id]) => id === x.value);
      if (pair) pair[1] = x.text;
    }
  });
  const i = entries.findIndex(([id]) => id === n.value);
  const first = i - i % n.size;
  const pages = Math.ceil(entries.length / n.size);
  chapter.textContent = (1 + Math.floor(i / n.size)) + " / " + pages;
  chapter.title = entries.length.toLocaleString() + " items";
  /** @param {number} id */
  const go = (id) => {
    if (changing || !id) return;
    results.hidden = true;
    for (const surface of surfaces.values()) surface.tool("home");
    gotoItem(id);
  };
  /** @param {string} label @param {string} icon @param {number} pos */
  const arrow = (label, icon, pos) => {
    const b = $("button");
    b.setAttribute("aria-label", label);
    b.title = label;
    b.textContent = icon;
    b.disabled = !entries[pos];
    b.onclick = () => go(entries[pos]?.[0]);
    return b;
  };
  search.type = "search";
  search.placeholder = n.text;
  search.setAttribute("aria-label", n.text);
  search.autocomplete = "off";
  search.spellcheck = false;
  results.className = "results";
  results.hidden = true;
  const update = () => {
    const q = search.value.toLowerCase().trim();
    const raw = q.startsWith(n.key)
      ? q.slice(n.key.length)
      : q.replace(/^#/, "");
    const exact = /^\d+$/.test(raw);
    const words = raw.split(/\s+/);
    const list = entries.filter(([id, t]) =>
      exact
        ? String(id).startsWith(raw)
        : words.every((w) => t.toLowerCase().includes(w))
    );
    if (exact) {
      list.sort((a, b) => Number(b[0] === +raw) - Number(a[0] === +raw));
    }
    results.replaceChildren();
    for (const [id, text] of list.slice(0, 15)) {
      const item = $("button"), key = $("span");
      key.textContent = n.key + id;
      item.append(key, document.createTextNode(text));
      item.onclick = () => go(id);
      results.append(item);
    }
    if (!list.length) results.textContent = "No results";
    results.hidden = false;
  };
  search.oninput = search.onfocus = update;
  bar.addEventListener("focusout", (e) => {
    if (!(e.relatedTarget instanceof Node) || !bar.contains(e.relatedTarget)) {
      results.hidden = true;
    }
  });
  bar.onkeydown = (e) => {
    if (e.key === "Escape") {
      results.hidden = true;
      search.blur();
    }
    if (e.key === "Enter" && e.target === search) {
      results.querySelector("button")?.click();
    }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!(e.target instanceof Element)) return;
      const target = e.target === search
        ? results.firstElementChild
        : e.key === "ArrowDown"
        ? e.target.nextElementSibling
        : e.target.previousElementSibling || search;
      if (target instanceof HTMLElement) target.focus();
    }
  };
  bar.append(
    search,
    arrow("Previous page", "‹", first - n.size),
    chapter,
    arrow("Next page", "›", first + n.size),
    results,
  );
  return bar;
}
