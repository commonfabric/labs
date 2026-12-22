/** Keeps a parameter of the page's URL in step with a value of its pattern. */

/** The parameters of the page's URL, held by the application that shows it. */
export interface UrlParameters {
  /** Returns a parameter's value, or `undefined` where the URL has none. */
  read(name: string): string | undefined;

  /** Sets a parameter, or removes it for `undefined`. */
  write(name: string, value: string | undefined): void;
}

/**
 * Accepts the names a pattern may give a parameter. The shell keeps `panel`,
 * the `k` of a device link and every name that begins with `cf-` for itself.
 */
export function isUrlParameter(name: unknown): name is string {
  return typeof name === "string" && /^[a-z][a-z0-9_-]{0,31}$/.test(name) &&
    name !== "panel" && name !== "k" && !name.startsWith("cf-");
}

/**
 * Returns the writer of a `cf-url-param` element's value. A value already in
 * the URL is passed to `open` once. From then on the URL follows the pattern.
 * `page` returns nothing where the element does not belong to the root of a
 * page.
 */
export function urlParameterWriter(
  name: string,
  page: () => UrlParameters | undefined,
  open: (value: string) => void,
) {
  let opened = false;
  // The value displayed when the link's value was sent. A repeat of it can
  // arrive before the pattern has answered.
  let replaced: string | undefined;
  return (value: unknown): boolean => {
    if (value === undefined) return true;
    if (typeof value !== "string") return false;
    const parameters = page();
    if (!parameters) return true;
    if (!opened) {
      opened = true;
      const requested = parameters.read(name);
      if (requested !== undefined && requested !== value) {
        replaced = value;
        open(requested);
        return true;
      }
    } else if (value === replaced) return true;
    replaced = undefined;
    parameters.write(name, value || undefined);
    return true;
  };
}
