/**
 * Shows above a view the text that was not saved. It stays until the mount
 * closes, so that the person can copy it. `close()` returns what it still shows.
 */
export function unsavedNotices(root: HTMLElement) {
  let alerts: HTMLElement[] = [];
  let closed = false;
  return {
    show(notice: HTMLElement) {
      if (closed) return;
      const alert = root.ownerDocument.createElement("div");
      alert.setAttribute("role", "alert");
      alert.append(notice);
      alerts.unshift(alert);
      root.prepend(alert);
    },
    /** A fresh subscription to the same address keeps the notices. */
    replaceView(...view: HTMLElement[]) {
      if (closed) return;
      alerts = alerts.filter((alert) => alert.parentNode === root);
      root.replaceChildren(...alerts, ...view);
    },
    close(): HTMLElement[] {
      closed = true;
      const shown = alerts.filter((alert) => alert.parentNode === root);
      for (const alert of alerts.splice(0)) alert.remove();
      return shown;
    },
  };
}
