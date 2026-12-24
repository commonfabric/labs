/** Shows above a view what became of the actions of the person. */
export function notices(root: HTMLElement) {
  const create = (name: string) => {
    const element = root.ownerDocument.createElement(name);
    element.setAttribute("role", "alert");
    return element;
  };
  const refusal = create("p");
  const unsaved: HTMLElement[] = [];
  return {
    /** Says why the last action was refused, until `settled` or the next one. */
    refused(message: string) {
      refusal.textContent = message;
      root.prepend(refusal);
    },
    /** Takes the refusal away, because a later action was accepted. */
    settled() {
      refusal.remove();
    },
    /**
     * Shows text that was not saved. It stays until the view closes, so that
     * the person can copy it.
     */
    unsaved(notice: HTMLElement) {
      const alert = create("div");
      alert.append(notice);
      unsaved.push(alert);
      root.prepend(alert);
    },
    close() {
      for (const element of [refusal, ...unsaved]) element.remove();
    },
  };
}

/** A report of unsaved text from a view that has left the page. */
interface Report {
  readonly element: HTMLElement;
  readonly owner: string;
  hidden: boolean;
}

const reports: Report[] = [];

/** The person who mounted a view last. */
let viewer: string | undefined;

/** Shows the reports of `principal` at the end of the page, and no others. */
export function showReportsOf(
  principal: string,
  page: Pick<HTMLElement, "append"> = document.body,
) {
  viewer = principal;
  for (const report of reports) {
    const hidden = report.owner !== principal;
    // The application can have removed a report that it has shown.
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
