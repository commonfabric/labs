// Project only text received through the fixed, session-bound response route.
function subscribe(id, base) {
  return new EventSource(
    new URL("api/effects/" + encodeURIComponent(id) + "/stream", base),
  );
}

export function displayEffectText(node, id) {
  const events = subscribe(id, node.ownerDocument.baseURI);
  let closed = false;
  const append = ({ data }) => {
    if (closed) return;
    let part;
    try {
      part = JSON.parse(data);
    } catch {
      close();
      return;
    }
    if (typeof part !== "string" || node.data.length + part.length > 32768) {
      close();
      return;
    }
    node.appendData(part);
  };
  const settle = ({ data }) => {
    if (closed) return;
    let result;
    try {
      result = JSON.parse(data);
    } catch {
      close();
      return;
    }
    close();
    if (
      result?.kind === "text" && typeof result.text === "string" &&
      result.text.length <= 32768
    ) {
      node.data = result.text;
    }
  };
  const close = () => {
    closed = true;
    events.close();
    node.data = "";
  };
  events.addEventListener("chunk", append);
  events.addEventListener("settled", settle);
  // Revocation and connection loss both end the partial display.
  events.addEventListener("error", close);
  return close;
}

export function displayEffectRecord(update, id) {
  const empty = {
    pending: false,
    ready: false,
    error: false,
    value: null,
  };
  const events = subscribe(id, document.baseURI);
  let closed = false;
  update({ ...empty, pending: true });
  function close() {
    closed = true;
    events.close();
    update(empty);
  }
  events.addEventListener("error", close);
  events.addEventListener("settled", ({ data }) => {
    if (closed) return;
    closed = true;
    events.close();
    let result;
    try {
      result = JSON.parse(data);
    } catch {
      update(empty);
      return;
    }
    if (result?.kind === "error") {
      update({ ...empty, error: true });
      return;
    }
    const record = result?.value;
    if (
      result?.kind === "record" && record && typeof record === "object" &&
      !Array.isArray(record) && Object.values(record).every((value) =>
        typeof value === "string" || typeof value === "boolean" ||
        Number.isFinite(value)
      )
    ) {
      update({ ...empty, ready: true, value: record });
    } else update(empty);
  }, { once: true });
  return close;
}
