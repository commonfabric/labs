/** User consent in a shell-owned document, including embedded shells. */

/** Returns the time of a trusted click on an unchanged modal disclosure. */
export function ask(
  doc: Document,
  title: string,
  details: string,
  label: string,
  signal?: AbortSignal,
  now = () => BigInt(Date.now()),
) {
  signal?.throwIfAborted();
  const result = Promise.withResolvers<bigint>();
  const dialog = doc.createElement("dialog");
  const heading = doc.createElement("h2");
  heading.textContent = title;
  const body = doc.createElement("pre");
  body.style.whiteSpace = "pre-wrap";
  body.style.overflowWrap = "anywhere";
  body.textContent = details;
  const cancel = doc.createElement("button");
  cancel.textContent = "Cancel";
  const approve = doc.createElement("button");
  approve.textContent = label;
  dialog.append(heading, body, cancel, approve);
  const view = doc.defaultView!;
  const observer = new MutationObserver(abort);
  function abort() {
    result.reject(new Error("Confirmation canceled"));
  }
  signal?.addEventListener("abort", abort);
  cancel.onclick = abort;
  dialog.oncancel = abort;
  dialog.onclose = abort;
  view.addEventListener("pagehide", abort);
  approve.onclick = (event) => {
    if (!event.isTrusted || !view.navigator.userActivation.isActive) return;
    if (
      !dialog.open || dialog.parentNode !== doc.body ||
      observer.takeRecords().length || !doc.hasFocus()
    ) return abort();
    result.resolve(now());
  };
  doc.body.append(dialog);
  dialog.showModal();
  observer.observe(dialog, {
    subtree: true,
    attributes: true,
    characterData: true,
    childList: true,
  });
  return result.promise.finally(() => {
    signal?.removeEventListener("abort", abort);
    view.removeEventListener("pagehide", abort);
    observer.disconnect();
    dialog.onclose = null;
    dialog.close();
    dialog.remove();
  });
}

/** Reviews the server-selected position before allowing the recovery gesture. */
export async function confirmRecovery(
  space: string,
  position: bigint | string,
  signal: AbortSignal,
) {
  if (globalThis.top !== document.defaultView) return false;
  try {
    await ask(
      document,
      `Recover main to position #${position}?`,
      `Space ${space}\nThis restores main for everyone. Branch edits will stay separate.`,
      "Recover main",
      signal,
    );
    return true;
  } catch {
    return false;
  }
}
