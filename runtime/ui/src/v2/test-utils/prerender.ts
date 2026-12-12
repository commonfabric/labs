/** An isolated, script-free document for server rendering in browser tests. */

import { Window } from "happy-dom";

/** Creates a disposable DOM without modifying the process globals. */
export function prerenderWindow() {
  return new Window({
    settings: {
      disableJavaScriptEvaluation: true,
      disableJavaScriptFileLoading: true,
      disableCSSFileLoading: true,
      disableIframePageLoading: true,
    },
  });
}
