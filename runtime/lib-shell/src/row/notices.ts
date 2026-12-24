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
