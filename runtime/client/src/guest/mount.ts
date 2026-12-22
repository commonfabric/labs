/** Mounts verified plan files in the row component's shadow tree. */

import { createGuestBridge, type GuestHost } from "./bridge.ts";
import { createGuestDocumentLoader } from "./document.ts";

/** Page-wide limit, including mounts waiting for their files (CLIENT-107). */
export const MAX_GUEST_FRAMES = 16;

const mounted = new WeakMap<Document, number>();

/** The row component owns the frame's position in its shadow tree. */
interface GuestElement extends HTMLElement {
  /** Public style tokens supplied by the enclosing theme. */
  readonly guestTheme?: Record<string, string>;

  /** Returns the operation that releases this particular frame. */
  mountGuest(frame: HTMLIFrameElement, refresh: () => void): () => void;
}

/** Encodes a bundle-relative path without allowing URL normalization. */
function filePath(specifier: string) {
  const parts = specifier.split("/");
  if (
    /[\0\\:?#]/u.test(specifier) ||
    parts.some((part) => !part || part === "." || part === "..")
  ) throw new TypeError("Invalid guest file path");
  return parts.map(encodeURIComponent).join("/");
}

/**
 * Returns the mount function for one plan held by one session. Drop the
 * function with the plan to release its verified files. Aborting a mount
 * leaves shared reads available to the plan's other frames.
 *
 * `holder` locates the document that holds a guest for a page whose own
 * policy admits no inline script. A guest embedded by the page itself
 * inherits that policy, which would refuse the guest's script.
 */
export function createGuestMount(
  base: URL,
  token: string | (() => string),
  space: string,
  planHash: string,
  holder?: URL,
) {
  const digest = /^[0-9a-f]{64}$/;
  if (!digest.test(space) || !digest.test(planHash)) {
    throw new TypeError("Invalid guest plan address");
  }
  const origin = base.origin;
  const load = createGuestDocumentLoader(planHash, async (hash, specifier) => {
    const path = `/spaces/${space}/plans/${hash}/files/${filePath(specifier)}`;
    const response = await fetch(new URL(path, origin), {
      headers: {
        Authorization: "Bearer " +
          (typeof token === "string" ? token : token()),
      },
      credentials: "omit",
      redirect: "error",
      referrerPolicy: "no-referrer",
    });
    if (!response.ok) throw new Error("Guest file refused");
    return new Uint8Array(await response.arrayBuffer());
  });

  return async function mountGuest<L>(
    element: GuestElement,
    node: Parameters<typeof load>[0],
    host: GuestHost<L>,
    signal?: AbortSignal,
  ) {
    signal?.throwIfAborted();
    function checkPlacement() {
      if (element.closest("dialog") !== null) {
        throw new Error("Cannot mount a guest inside a `dialog`");
      }
    }
    checkPlacement();
    const doc = element.ownerDocument;
    const count = mounted.get(doc) ?? 0;
    if (count >= MAX_GUEST_FRAMES) throw new Error("Guest frame limit reached");
    mounted.set(doc, count + 1);
    const lifetime = new AbortController();
    const options = { signal: lifetime.signal };
    let detach: (() => void) | undefined;
    let observer: IntersectionObserver | undefined;
    let bridge: ReturnType<typeof createGuestBridge<L>> | undefined;

    // The guest owns its blob URLs. Removing its browsing context releases
    // them even when its code never calls the SDK's close method.
    function unmount() {
      if (lifetime.signal.aborted) return;
      lifetime.abort();
      mounted.set(doc, mounted.get(doc)! - 1);
      observer?.disconnect();
      bridge?.close();
      detach?.();
    }

    signal?.addEventListener("abort", unmount, options);
    try {
      const readTheme = () => element.guestTheme;
      const files = await load(node, readTheme);
      signal?.throwIfAborted();
      checkPlacement();
      const channel = bridge = createGuestBridge(host, files.assets, readTheme);
      const frame = doc.createElement("iframe");
      frame.setAttribute("sandbox", files.sandbox);
      if (files.allow) frame.setAttribute("allow", files.allow);
      frame.title = element.getAttribute("title") ??
        element.getAttribute("aria-label") ?? "Guest";
      frame.referrerPolicy = "no-referrer";
      if (holder) frame.src = holder.href;
      else frame.srcdoc = files.srcdoc;
      frame.addEventListener("load", () => {
        const target = frame.contentWindow;
        if (!target) return;
        if (!holder) return channel.attach(target);
        // The holder passes the port on once the guest has loaded.
        const { srcdoc, sandbox, allow } = files;
        const guest = {
          srcdoc,
          sandbox,
          allow,
          title: frame.title,
          scheme: scheme(),
        };
        channel.attach({
          postMessage: (_, origin, ports) =>
            target.postMessage(
              { kind: "guest-document", ...guest },
              origin,
              ports,
            ),
        });
      }, { ...options, once: true });

      // A frame is transparent only where its document has the color scheme of
      // the element that embeds it, so the holder follows this one.
      const scheme = () => getComputedStyle(frame).colorScheme;
      const refresh = () => {
        if (holder) {
          frame.contentWindow?.postMessage(
            { kind: "guest-scheme", scheme: scheme() },
            "*",
          );
        }
        channel.refresh();
      };

      let visible = false;
      const visibility = () => {
        channel.setHidden(doc.hidden || !visible);
      };
      visibility();
      doc.addEventListener("visibilitychange", visibility, options);
      observer = new IntersectionObserver((entries) => {
        visible = entries[entries.length - 1].isIntersecting;
        visibility();
      });
      observer.observe(frame);
      detach = element.mountGuest(frame, refresh);
      return {
        get label() {
          return channel.label;
        },
        refresh: channel.refresh,
        unmount,
      };
    } catch (error) {
      unmount();
      throw error;
    }
  };
}
