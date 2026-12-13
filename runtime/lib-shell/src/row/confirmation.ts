/** User consent in a shell-owned document, including embedded shells. */

/** Returns the time of a trusted click on an unchanged modal disclosure. */
function ask(doc: Document, title: string, details: string, label: string) {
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
    result.resolve(BigInt(Date.now()));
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
    view.removeEventListener("pagehide", abort);
    observer.disconnect();
    dialog.onclose = null;
    dialog.close();
    dialog.remove();
  });
}

/** Requires the final gesture in a top-level window the host cannot overlay. */
export async function confirmInShell(title: string, details: string) {
  if (globalThis.self === globalThis.top) {
    return await ask(document, title, details, "Confirm");
  }
  await ask(document, "Review in a separate window", title, "Open review");
  const popup = globalThis.open("about:blank", "_blank", "popup");
  if (!popup || popup.top !== popup) {
    throw new Error("Review window unavailable");
  }
  try {
    popup.opener = null;
    popup.document.title = location.origin;
    return await ask(popup.document, title, details, "Confirm");
  } finally {
    popup.close();
  }
}
