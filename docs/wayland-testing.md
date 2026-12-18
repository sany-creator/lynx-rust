# Background Wayland testing on Linux

Run GUI checks in a separate Wayland session that cannot take focus from the
user's desktop. Putting a process in the background with `&` alone still lets
it open windows on the current desktop.

1. Use an existing isolated test session or start a headless compositor with
   tools already available on the machine. No particular compositor is required.
2. Before launching the app, verify that `WAYLAND_DISPLAY` resolves to the test
   session's socket. Clear inherited `WAYLAND_SOCKET`, `DISPLAY`, and desktop
   IPC variables. Direct any window queries or screenshots to the test session.
3. Close only the test windows and stop any session you started.

If isolation is unavailable, skip the GUI check and report it. Continue with
non-GUI checks. Do not download or install tools automatically or fall back to
the user's desktop.
