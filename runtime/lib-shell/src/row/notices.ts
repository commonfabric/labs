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

/** A report of unsaved text from a view that has left the page. */
interface Report {
  readonly element: HTMLElement;
  readonly owner: string;
  hidden: boolean;
}

let reports: Report[] = [];

/** The person who mounted a view last. */
let viewer: string | undefined;

/**
 * Shows the reports of `principal` at the end of the page, and no others. A
 * report that the application has taken off the page is forgotten.
 */
export function showReportsOf(
  principal: string,
  page: Pick<HTMLElement, "append"> = document.body,
) {
  viewer = principal;
  reports = reports.filter(({ hidden, element }) =>
    hidden || element.isConnected
  );
  for (const report of reports) {
    const hidden = report.owner !== principal;
    if (hidden === report.hidden) continue;
    report.hidden = hidden;
    if (hidden) report.element.remove();
    else page.append(report.element);
  }
}

/**
 * Shows a report while the person it belongs to is the last who mounted a
 * view. Another person can use the page before the server has answered.
 */
export function addReport(
  element: HTMLElement,
  owner: string,
  page?: Pick<HTMLElement, "append">,
) {
  reports.push({ element, owner, hidden: true });
  showReportsOf(viewer ?? owner, page);
}
