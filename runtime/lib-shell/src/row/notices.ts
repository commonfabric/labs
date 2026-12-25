/**
 * Shows above a view the text that was not saved. It stays until the view
 * closes, so that the person can copy it.
 */
export function unsavedNotices(root: HTMLElement) {
  const alerts: HTMLElement[] = [];
  return {
    show(notice: HTMLElement) {
      const alert = root.ownerDocument.createElement("div");
      alert.setAttribute("role", "alert");
      alert.append(notice);
      alerts.push(alert);
      root.prepend(alert);
    },
    close() {
      for (const alert of alerts) alert.remove();
    },
  };
}
