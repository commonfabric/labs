/**
 * Observes a page of the web shell from inside: the visible changes, and the
 * messages that the page exchanges with the server.
 */

/** A change of the page's content, in milliseconds on the page's clock. */
export interface Change {
  /** When the change was made. */
  at: number;

  /** When the frame that shows it was drawn, once that has happened. */
  painted?: number;

  /** Whether the shell's navigation was on the page when it was drawn. */
  shell: boolean;

  /**
   * The number of characters that the pattern had when it was drawn, including
   * labels. Text that only a style hides is counted too. It is zero until then.
   */
  characters: number;

  /** Whether it only marks a control as waiting for an answer. */
  waiting: boolean;
}

/** One message of the page's socket. */
export interface Message {
  at: number;
  sent: boolean;
  bytes: number;
}

/** What the page has recorded since the last navigation or `reset`. */
export interface Observed {
  /** The time of the last click, on the page's clock. */
  click?: number;
  changes: Change[];
  messages: Message[];
}

declare global {
  interface Document {
    pageBench: Observed & { reset(): void };
  }
}

/** The attributes that mark a control as waiting. */
const waitingAttributes = ["aria-busy", "data-busy", "data-pending"];

/**
 * Runs in the page before its own scripts. It records changes in the document
 * and in every shadow root.
 */
export function observe(waitingNames: string[]) {
  // deno-lint-ignore no-explicit-any
  const calls: any[] = (globalThis as any).trialCalls = [];
  new BroadcastChannel("trial").onmessage = ({ data }) => calls.push(data);
  const state: Document["pageBench"] = document.pageBench = {
    changes: [],
    messages: [],
    reset() {
      calls.length = 0;
      state.changes = [];
      state.messages = [];
      delete state.click;
    },
  };

  /** Whether the shell put this element around the pattern. */
  const isFrame = (node: Node) =>
    node instanceof Element && /^(NAV|ASIDE)$/.test(node.nodeName) &&
    !!node.parentElement?.classList.contains("row-shell");

  /** Whether a person can see nothing of this node, without computing styles. */
  const isHidden = (node: Node) =>
    node instanceof HTMLElement && node.hidden ||
    node.parentNode instanceof HTMLDetailsElement && !node.parentNode.open &&
      node.nodeName !== "SUMMARY";

  /**
   * The characters that a tree shows or gives as labels, without those of the
   * shell. A page of drawings may have only labels.
   */
  function characters(node: Node): number {
    if (node instanceof Text && !isHidden(node)) {
      return node.data.replace(/\s+/g, "").length;
    }
    if (
      node instanceof HTMLStyleElement || node instanceof HTMLScriptElement ||
      isFrame(node) || isHidden(node)
    ) {
      return 0;
    }
    let sum = 0;
    if (node instanceof Element) {
      const label = node.getAttribute("aria-label") ?? node.getAttribute("alt");
      sum += label?.replace(/\s+/g, "").length ?? 0;
      if (node.shadowRoot) sum += characters(node.shadowRoot);
    }
    for (const child of node.childNodes) sum += characters(child);
    return sum;
  }

  /** The changes since the last frame began. */
  let undrawn: Change[] = [];

  /**
   * Runs after a frame is drawn. The count of a large page takes long, so it
   * must not delay the frame.
   */
  function drawn(changes: Change[]) {
    const painted = performance.now();
    const shell = !!document.querySelector(".row-shell > nav");
    const shown = characters(document.body);
    for (const change of changes) {
      Object.assign(change, { painted, shell, characters: shown });
    }
  }
  function changed(records: MutationRecord[]) {
    if (!document.body) return;
    const change: Change = {
      at: performance.now(),
      shell: false,
      characters: 0,
      waiting: records.every(({ type, attributeName }) =>
        type === "attributes" && waitingNames.includes(attributeName ?? "")
      ),
    };
    state.changes.push(change);
    if (undrawn.push(change) > 1) return;
    requestAnimationFrame(() => {
      const changes = undrawn;
      undrawn = [];
      const { port1, port2 } = new MessageChannel();
      port1.onmessage = () => drawn(changes);
      port2.postMessage(0);
    });
  }
  function watch(root: Node) {
    new MutationObserver(changed).observe(root, {
      subtree: true,
      childList: true,
      characterData: true,
      attributes: true,
    });
  }
  watch(document);
  const attach = Element.prototype.attachShadow;
  Element.prototype.attachShadow = function (init) {
    const root = attach.call(this, init);
    watch(root);
    return root;
  };

  document.addEventListener("click", ({ timeStamp }) => {
    state.click = timeStamp;
  }, { capture: true });

  const bytesOf = (data: unknown) =>
    typeof data === "string"
      ? new TextEncoder().encode(data).length
      : data instanceof Blob
      ? data.size
      : (data as ArrayBufferLike | ArrayBufferView).byteLength;
  globalThis.WebSocket = class extends WebSocket {
    constructor(...args: ConstructorParameters<typeof WebSocket>) {
      super(...args);
      this.addEventListener("message", ({ data, timeStamp }) => {
        state.messages.push({
          at: timeStamp,
          sent: false,
          bytes: bytesOf(data),
        });
      });
    }
    override send(data: Parameters<WebSocket["send"]>[0]) {
      state.messages.push({
        at: performance.now(),
        sent: true,
        bytes: bytesOf(data),
      });
      super.send(data);
    }
  };
}

/** The argument that `observe` takes. */
export const observeArgument = waitingAttributes;

/** When the parts of a page appeared, in milliseconds after the navigation. */
export interface Load {
  /** The first drawing of the shell's navigation. */
  shellMs: number;

  /** The first drawing with nine tenths of the finished page's characters. */
  contentMs: number;

  /** The drawing of the last change. */
  lastMs: number;

  /** The socket messages in both directions, until the page was quiet. */
  messages: number;

  /** Their bytes. */
  bytes: number;
}

const shown = ({ at, painted }: Change) => painted ?? at;

/** Summarizes a navigation. */
export function summarizeLoad({ changes, messages }: Observed): Load {
  const real = changes.filter(({ waiting }) => !waiting);
  const final = real.at(-1);
  const shell = real.find((change) => change.shell);
  // A notice of the shell, such as one about loading, is not enough.
  const content = real.find(({ characters }) =>
    characters > 0 && characters >= 0.9 * (final?.characters ?? 0)
  );
  if (!final || !shell || !content) {
    throw new Error("The page showed no content");
  }
  return {
    shellMs: shown(shell),
    contentMs: shown(content),
    lastMs: shown(final),
    messages: messages.length,
    bytes: messages.reduce((sum, { bytes }) => sum + bytes, 0),
  };
}

/** What a press did, in milliseconds after the click. */
export interface Press {
  /** The drawing of the first change, unless it only marks the control. */
  firstMs: number;

  /** The drawing of the last change. */
  lastMs: number;

  /** The first message from the server after the page had sent one. */
  answerMs?: number;

  /**
   * Whether the page changed before the server's answer arrived. A busy machine
   * can draw that change later than the answer.
   */
  local: boolean;

  /** The socket bytes in both directions. */
  bytes: number;
}

/** Summarizes a press. Returns nothing when the page did not change. */
export function summarizePress(
  { click, changes, messages }: Observed,
): Press | undefined {
  if (click === undefined) throw new Error("The press did not reach the page");
  const real = changes.filter(({ at, waiting }) => !waiting && at >= click);
  if (!real.length) return;
  const sent = messages.find((m) => m.sent && m.at >= click);
  const answer = sent && messages.find((m) => !m.sent && m.at >= sent.at);
  return {
    firstMs: shown(real[0]) - click,
    lastMs: shown(real.at(-1)!) - click,
    answerMs: answer && answer.at - click,
    local: !answer || real[0].at < answer.at,
    bytes: messages.filter(({ at }) => at >= click)
      .reduce((sum, { bytes }) => sum + bytes, 0),
  };
}
