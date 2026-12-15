/** Selects a shell before any component registration or network discovery. */

try {
  const theme = localStorage.getItem("cf-theme-preference");
  if (theme === "light" || theme === "dark") {
    document.documentElement.setAttribute("data-theme", theme);
  }
} catch {
  // Storage can be disabled for an embedded shell.
}

if (
  /^\/(?:$|index\.html$|join(?:\/|$)|(?:\.embed\/)?cf%3A%2F%2F)/.test(
    location.pathname,
  )
) {
  const initial = location.href;
  if (/^\/join(?:\/|$)/.test(location.pathname)) {
    history.replaceState(null, "", "/join");
  }
  // deno-lint-ignore cf-imports/no-inline-module-import -- Only a row route may load the row component registry.
  const { startRowShell } = await import("/scripts/row.js");
  await startRowShell(initial);
} else {
  document.body.append(document.createElement("x-root-view"));
  // deno-lint-ignore cf-imports/no-inline-module-import -- The cell shell owns the other component registry.
  await import("/scripts/index.js");
}
