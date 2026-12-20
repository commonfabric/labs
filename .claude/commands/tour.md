# Platform tour

Use `/tour <base-url>` to explore a running shell with the user. Use the
supplied URL or the URL printed by `bin/cf dev` (default
`http://127.0.0.1:8090/`). See `docs/development/LOCAL_DEV_SERVERS.md` for
setup. Use the agent-browser skill and narrate what you see.

1. Open Home. If the shell asks to link a device, let the user complete
   the dialog. Keep key material out of screenshots and logs.
2. Describe the visible spaces and installed patterns. Open one through
   its visible controls. Note the title and the address the shell selects.
3. Exercise an interaction the user requested. In a disposable test space,
   try a small edit, observe its result and reload the page to check that
   the view recovers. On a shared deployment, stay within the changes the
   user authorized.
4. Follow a visible link, try Back and open the instance address in another
   tab. Compare the resulting views. Use accessible names to locate controls
   across shadow roots as described in `docs/development/UI_TESTING.md`.
5. Summarize the paths you tried, any changes you made and the first step
   where behavior differed from what you expected. Include screenshots
   when requested and label any untested flows.
