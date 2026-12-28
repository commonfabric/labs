/** Guest entry bundled into the opaque document by the Chrome test. */

import type { Principal } from "@commonfabric/pattern-language";
import { connect } from "@commonfabric/pattern-language/guest";

/** The browser test drives this connection through Chrome's frame context. */
type Contract = {
  inputs: { items: { text: string; owner: Principal }[] };
  verbs: { save: string };
  presence: { pointer: number };
  self: object;
  participants: object;
};

/** Names of the WebRTC interfaces this global object still has. */
const rtc = () =>
  Object.getOwnPropertyNames(self).filter((name) => /RTC/.test(name));

// A frame that a guest nests can run this admitted script again, with a
// global object of its own.
const source = document.currentScript!.textContent;
if (parent !== self.top) parent.postMessage({ nested: rtc() }, "*");

/** Runs this script in a nested frame and returns the names it finds there. */
function nestedRtc() {
  const frame = document.createElement("iframe");
  frame.srcdoc = "<script>" + source + "</script>";
  return new Promise<string[]>((resolve) => {
    self.addEventListener("message", function report({ source, data }) {
      if (source !== frame.contentWindow) return;
      self.removeEventListener("message", report);
      frame.remove();
      resolve(data.nested);
    });
    document.body.append(frame);
  });
}

const messages: unknown[] = [];
self.addEventListener("message", function observe(event) {
  if (event.source === parent && event.data?.kind === "guest-port") {
    if (event.ports.length !== 1) return;
    self.removeEventListener("message", observe);
    event.ports[0].addEventListener(
      "message",
      ({ data }) => messages.push(data),
    );
  }
});

/** Exercises the browser's restrictions from the hash-admitted script. */
async function isolation(navigation?: {
  kind: "location" | "refresh" | "anchor";
  url: string;
}) {
  // Each navigation replaces this document, even on a policy refusal.
  if (navigation) {
    const { kind, url } = navigation;
    if (kind === "location") {
      location.href = url;
    } else if (kind === "refresh") {
      const meta = document.createElement("meta");
      meta.httpEquiv = "refresh";
      meta.content = "0;url=" + url;
      document.head.append(meta);
    } else {
      const anchor = document.createElement("a");
      anchor.href = url;
      anchor.click();
    }
    return;
  }

  function denied(read: () => unknown) {
    try {
      read();
      return false;
    } catch (error) {
      return error instanceof DOMException && error.name === "SecurityError";
    }
  }
  const violations: string[] = [];
  const framed = Promise.withResolvers<void>();
  document.addEventListener("securitypolicyviolation", (event) => {
    violations.push(event.effectiveDirective);
    if (event.effectiveDirective === "frame-src") framed.resolve();
  });
  const url = new URL("/blocked", document.baseURI);
  const xhr = new XMLHttpRequest();
  const xhrDone = new Promise<void>((resolve) => {
    xhr.onloadend = () => resolve();
  });
  xhr.open("GET", url);
  xhr.send();
  const socket = new WebSocket(url.href.replace("http:", "ws:"));
  const events = new EventSource(url);
  const script = document.createElement("script");
  script.src = url.href;
  const prefetch = document.createElement("link");
  prefetch.rel = "prefetch";
  prefetch.href = url.href;
  const nested = document.createElement("iframe");
  nested.src = url.href;
  const inline = document.createElement("script");
  inline.textContent = "document.title = 'unexpected'";
  const form = document.createElement("form");
  form.action = url.href;
  const failures = Promise.all(
    [socket, events, script, prefetch].map((target) =>
      new Promise<void>((resolve) => {
        target.onerror = () => resolve();
      })
    ),
  );
  document.body.append(script, prefetch, inline, nested, form);
  form.submit();
  const fetched = await fetch(url).then(() => true, () => false);
  await Promise.all([xhrDone, failures, framed.promise]);
  events.close();
  nested.remove();
  return {
    origin: self.origin,
    storage: denied(() => localStorage),
    cookie: denied(() => document.cookie),
    dom: denied(() => parent.document),
    top: denied(() => self.top!.document),
    siblings: parent.frames.length,
    indexed: denied(() => parent.frames[0]),
    named: denied(() => Reflect.get(parent.frames, "other")),
    worker: denied(() => new SharedWorker(url)),
    popup: self.open("about:blank") === null,
    fetched,
    status: xhr.status,
    title: document.title,
    violations,
  };
}

// Chrome permits a channel within an opaque origin. A second channel in
// this document acknowledges delivery of the local marker.
const channel = new BroadcastChannel("guest");
const received: string[] = [];
channel.onmessage = ({ data }) => received.push(data);

/** Resolves once the local receiver has seen the marker. */
function broadcast(marker: string) {
  const sender = new BroadcastChannel("guest");
  return new Promise<void>((resolve) => {
    channel.addEventListener("message", function acknowledge({ data }) {
      if (data !== marker) return;
      channel.removeEventListener("message", acknowledge);
      sender.close();
      resolve();
    });
    sender.postMessage(marker);
  });
}

const fixture = {
  broadcast,
  received,
  rtc,
  nestedRtc,
  ready: connect<Contract>(),
  isolation,
  messages,
};
Object.assign(self, { fixture });

/** API available only inside the guest document. */
export type BrowserGuest = typeof fixture;
