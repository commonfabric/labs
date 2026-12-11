// Project only text received through the fixed, session-bound response route.
export function displayEffectText(node, id) {
  const base = node.ownerDocument.baseURI;
  const url = new URL(
    "api/effects/" + encodeURIComponent(id) + "/stream",
    base,
  );
  const events = new EventSource(url);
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
