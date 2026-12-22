/**
 * Playwright's own answers about its browsers. Importing this loads
 * Playwright, which reads the environment and the home directory, so a module
 * a unit test imports loads Playwright where it launches a browser instead.
 */

import * as playwright from "playwright-core";

import { browserInstalled } from "./installed.ts";

/**
 * Whether Playwright has finished installing the browser `name` at the
 * revision the pinned Playwright launches. A browser left over from another
 * Playwright, at another revision, does not count.
 */
export function playwrightInstalled(
  name: "chromium" | "firefox" | "webkit",
): boolean {
  return browserInstalled(playwright[name].executablePath());
}
