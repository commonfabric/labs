/** Mounts one verified instance in a local authenticated development session. */

import {
  decodeExecutablePlan,
  decodePlan,
  encodeExecutablePlan,
} from "../../../base/pattern-compiler/src/plan/codec.ts";
import { browserCoreCodec } from "../../core/abi/browser-codec.ts";
import {
  bindWasmCore,
  decodeServerMessage,
  FrameReader,
  RowClientHost,
  WebSocketRowTransport,
} from "../src/mod.ts";

/** A text control that emits component events with a value record. */
class TextControl extends HTMLElement {
  #input = document.createElement("input");

  /** Constructs an instance with a native editing surface. */
  constructor() {
    super();
    const emit = (type: string) =>
      this.dispatchEvent(
        new CustomEvent(type, { bubbles: true, detail: { value: this.value } }),
      );
    this.#input.addEventListener("input", () => emit("cf-input"));
    this.#input.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.isComposing) {
        e.preventDefault();
        emit("cf-submit");
      }
    });
  }

  /** Text supplied by the template or the user. */
  get value() {
    return this.#input.value;
  }

  /** Keeps the selection when a render confirms the current value. */
  set value(text: string) {
    if (this.value !== text) this.#input.value = text ?? "";
  }

  /** Hint supplied by the template. */
  set placeholder(text: string) {
    this.#input.placeholder = text;
  }

  /** Attaches the editor once the component has been mounted. */
  connectedCallback() {
    if (!this.#input.parentNode) this.append(this.#input);
    for (const key of ["aria-label", "placeholder"]) {
      const value = this.getAttribute(key);
      if (value !== null) this.#input.setAttribute(key, value);
    }
  }
}

customElements.define("cf-input", TextControl);

/** Returns the executable digest for either canonical file envelope. */
function planHash(bytes: Uint8Array): string {
  try {
    return encodeExecutablePlan(decodePlan(bytes).executable).planHash.toHex();
  } catch {
    return encodeExecutablePlan(decodeExecutablePlan(bytes)).planHash.toHex();
  }
}

/** Loads the development identity list and opens a challenge-bound socket. */
async function mount() {
  const metadata = await (await fetch("/api/bootstrap")).json();
  const url = new URL(location.href);
  const instance = metadata.instances[Number(url.searchParams.get("instance"))];
  const viewer = Number(url.searchParams.get("viewer"));
  if (!instance || !metadata.viewers[viewer]) {
    throw new Error("Missing instance or development signer");
  }
  const bar = document.createElement("select");
  bar.setAttribute("aria-label", "Development identity");
  for (const name of metadata.viewers) bar.add(new Option(name, name));
  bar.selectedIndex = viewer;
  bar.onchange = () => {
    url.searchParams.set("viewer", String(bar.selectedIndex));
    location.assign(url);
  };
  const root = document.getElementById("app")!;
  root.before(bar);
  const [plan, wasm] = await Promise.all([
    fetch("/plans/" + instance.planHash + ".plan").then((r) => r.bytes()),
    WebAssembly.instantiateStreaming(fetch("/commonfabric_core_wasm.wasm"), {}),
  ]);
  if (planHash(plan) !== instance.planHash) {
    throw new Error("Unexpected installed plan");
  }
  const socket = new WebSocket(
    new URL("/ws", location.origin.replace(/^http/, "ws")),
    "cf-row-v1",
  );
  socket.addEventListener("close", () => console.error("Session disconnected"));
  const challenge = await new Promise<string>((resolve, reject) => {
    socket.addEventListener("message", (e) => resolve(e.data), { once: true });
    socket.addEventListener("error", reject, { once: true });
  });
  const proof = await fetch("/auth/dev/" + viewer, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: challenge,
  });
  if (!proof.ok) throw new Error("Development authentication failed");
  socket.send((await proof.json()).proof);
  let sessionId = "";
  socket.addEventListener("message", (event) => {
    try {
      const first = decodeServerMessage(new Uint8Array(event.data));
      if (first.kind !== "first") throw new Error("Missing initial image");
      const meta = new FrameReader(first.identifiers, "payload");
      sessionId = meta.identifier();
      if (meta.text() !== metadata.viewers[viewer]) {
        throw new Error("Unexpected authenticated principal");
      }
      const plans = new FrameReader(first.plans, "payload");
      const count = plans.u32();
      for (let index = 0; index < count; index++) {
        const hash = plans.bytes(32).toHex();
        const bytes = plans.blob();
        if (
          hash === instance.planHash && planHash(bytes) === hash
        ) return;
      }
      throw new Error("Plan does not match the installed executable");
    } catch (error) {
      event.stopImmediatePropagation();
      socket.close();
      throw error;
    }
  }, { once: true });
  const host = new RowClientHost({
    document,
    root,
    get sessionId() {
      return sessionId;
    },
    transport: new WebSocketRowTransport(socket),
    core: bindWasmCore(wasm.instance.exports),
    codec: browserCoreCodec,
    entryCounter: {
      count(entry) {
        performance.mark("row-" + entry);
      },
    },
    onError: console.error,
    onRenderIssues: (issues) => console.error(JSON.stringify(issues)),
    onSubscriptionRefused: () => console.error("View refused"),
    renderer: { onRefused: () => console.warn("Action refused") },
  });
  host.subscribe({
    subId: 1,
    space: metadata.spaceId,
    instance: instance.instanceId,
    view: instance.rootViewId,
    parameters: new Uint8Array(),
    window: { cursor: new Uint8Array(), count: 65536 },
    includeChanges: false,
  });
}
await mount();
