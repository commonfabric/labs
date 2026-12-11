/**
 * Shows the times a page marks in the reader's own time zone. The server
 * writes each such time as a `<time>` element carrying a `data-viewer-time`
 * attribute and the moment in its `datetime` attribute, with the time in UTC
 * as its text, which this replaces in the browser.
 */

type ViewerTimeElement = Pick<HTMLTimeElement, "dateTime" | "textContent">;

/** Replace marked absolute timestamps with the viewer's local wall-clock time. */
export function formatViewerTimes(
  times: Iterable<ViewerTimeElement> = document.querySelectorAll<
    HTMLTimeElement
  >(
    "time[data-viewer-time][datetime]",
  ),
  formatter: { format(value: number): string } = new Intl.DateTimeFormat(
    undefined,
    {
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    },
  ),
): void {
  for (const time of times) {
    const at = Date.parse(time.dateTime);
    if (Number.isFinite(at)) time.textContent = formatter.format(at);
  }
}
