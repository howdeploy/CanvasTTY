# Browser HUD acceptance

Use a built source checkout and a disposable desktop session. Run the checks on each target platform with a focused app window large enough for the Browser card and the HUD. Keep the existing browser smoke as a separate check.

## Automated OS input

```sh
npm run smoke:browser
npm run smoke:browser -- --hud
```

The opt-in HUD run uses an isolated app profile, an HTTP loopback fixture and the app's default GPU setting. Its input targets the test window and uses Quartz on macOS, SendInput on Windows, or XTEST on an X11 session. Keep the test window unobstructed. On macOS the launching process needs event-posting access. Windows uses the installed Windows PowerShell. X11 requires Python 3, the X11 and XTEST runtime libraries, an X server with the XTEST extension and a window manager for dragging, maximizing and minimizing. The harness reports missing input access as a failed setup. Use the real-session steps below when automation is unavailable. The app's launch button and some initial canvas placements are driven by renderer JS. The pointer, wheel, Tab, Escape, Enter and drag assertions use OS input after that setup.

On X11, the isolated top-edge check uses Ctrl + left drag to pan the canvas because window managers such as Openbox reserve Alt + left drag for moving windows. Keep Ctrl + left drag available to the app on the test display.

Record the commit, platform, Electron version, desktop backend, display scale and exit status. A successful X11 run applies to X11. A run in Xvfb applies to the virtual X11 display. Use a native Wayland session for Wayland evidence. Discrete injected wheel events exercise routing. The hardware momentum case uses a physical touchpad.

The titlebar checks open Usage History and Canvas Duo with no Browser card and with a live page panned beneath the titlebar. The smoke confirms the Duo beta notice before checking the panel. Escape closes each dialog and returns focus to the exact titlebar button. The smoke also moves the isolated window by dragging the titlebar. On Windows and X11 it dismisses the close confirmation with both Escape and Cancel and activates the maximize, restore and minimize buttons. Check window close and the standard macOS traffic lights in the real-session steps.

The remark check opens an editor over the shortcuts panel, types at their intersection and checks that closing the editor restores the live page. The focus check uses a temporary terminal card with an empty buffer, selects it twice from the Attention Queue with each terminal engine (Ghostty and xterm) and sends a directional shortcut from the HUD to the browser. It checks which element receives the next OS key in each case. Use a real session to verify shell input and Chat History.

## Real-session HUD checklist

Run these steps for native Wayland and for the hardware momentum and dynamic state checks on the other platforms. Start the fixture from this checkout and paste its printed loopback URL into the Browser card.

```sh
node scripts/browser-hud-fixture.mjs
```

Open a built app in a fresh profile in a disposable desktop login without provider credentials. On macOS or Linux, from the checkout that supplies the app build, use:

```sh
profile="$(mktemp -d /tmp/ctty-hud.XXXXXX)"
printf '{"agentLifecycleHooksEnabled":false,"browserAgentAccess":false}' > "$profile/settings.json"
CANVASTTY_USER_DATA_DIR="$profile" ./node_modules/.bin/electron .
```

For native Wayland, launch from a Wayland desktop and append `--ozone-platform=wayland` to the Electron command. Check the app window against the compositor's client list or its Wayland diagnostics before recording the backend. On Windows, use:

```powershell
$profile = Join-Path $env:TEMP "ctty-hud-$([guid]::NewGuid())"
New-Item -ItemType Directory $profile | Out-Null
Set-Content -Encoding Ascii (Join-Path $profile "settings.json") '{"agentLifecycleHooksEnabled":false,"browserAgentAccess":false}'
$previousProfile = $env:CANVASTTY_USER_DATA_DIR
$env:CANVASTTY_USER_DATA_DIR = $profile
try { & .\node_modules\.bin\electron.cmd . }
finally { $env:CANVASTTY_USER_DATA_DIR = $previousProfile }
```

1. Before opening the Browser card, open **Usage History** and **Duo** from the titlebar and dismiss each with Escape. After the Usage History report finishes loading, verify its dialog still has keyboard focus. Verify that Escape returns focus to the button that opened the dialog. Use Tab and Shift+Tab across the titlebar and into the canvas. Drag the window by the titlebar's empty area and repeat the system's configured double-click action there. Enable shortcut hints, minimap and canvas controls. Put at least two panels in the same corner. Open the purple fixture, type a recognizable value in **Message** and scroll around one viewport height. Record the field and the page's click, key and scroll counters.
2. Pan at fractional canvas zoom until the page and its yellow scrollbar reach the upper workspace edge. Continue through the upper-left corner and back out. Check the titlebar covers the page and scrollbar while their positions relative to the card stay fixed. Try an input just above the boundary and one just below. Open each titlebar dialog while the browser crosses the upper edge. The titlebar should still receive input and the page click counter should stay fixed. After Escape, check that the titlebar button regains focus and the exposed page can be scrolled again.
3. Pan and drag the Browser card underneath the stacked panels. Open and close shortcut hints, use the canvas zoom buttons, and use the minimap. Switch the minimap to drag mode and drag it past its own bounds before releasing. Check the panels remain visible over the live page and receive input across their rectangles. Click and scroll in a panel gap and next to the panels. The page counters should respond there. A panel action should affect only that panel or its canvas action.
4. Use Tab from a regular canvas control into the HUD. Use Tab and Shift+Tab between controls and across panel boundaries, then Enter to activate a control. Move the focused panel to another corner and hide it through Settings. Check the old area releases input and focus follows the next actual control.
5. Show and move Chat History. For the Attention Queue, use a disposable session that already has **Needs approval** or **Failed** status, enable the queue, and try its row and failure details over the Browser card. For the reference picker, add two local materials and begin a remark on one. Choose **Add reference**, pan the Browser underneath the instruction panel, and click **Cancel**. Check these panels withdraw their input areas when their state ends. Record missing fixture states as checks that were unavailable on that run.
6. With a physical touchpad, fling a canvas pan beside the browser so it moves under the pointer and across a HUD boundary. Repeat while the top is clipped. Keep the tail of the same gesture on the canvas. When it settles, start a fresh scroll over the uncovered page and check that the page receives it. Include a pinch or reserved zoom gesture and check continued wheel ownership after the zoom.
7. Drag the window again with the page crossing the workspace's upper edge. On Windows and Linux, verify maximize, restore, minimize and close. On macOS, verify the standard close and minimize buttons and enter and exit full screen with the green button. In macOS full screen, check that the titlebar is withdrawn and the visible page reaches the new workspace edge. Repeat the full-screen transition with a titlebar dialog open. After Escape, check focus returns to the matching action in its current location. Check close last, using the disposable app window.

Before closing the disposable window, check the following overlays with the same fixture.

- In macOS full screen, pan the page beneath the Usage History and Duo buttons. Open each with a click and close with Escape. Check focus returns to the opening button. Click and scroll immediately outside each button and check the page counters.
- Trigger a text-only notification with the background visibility shortcut. Click and scroll over the notification, then immediately beside it. Only the second location should change the page counters. After dismissal, repeat at the first location. For an actionable toast, use its settings button. With an update notice, a materials loading error or a closed-card Git warning available in the disposable profile, check each visible rectangle the same way.
- From a failed session on Home, open the error mark with the keyboard. Pan the canvas and scroll the activity list with its details open. Verify the panel follows the mark, its **Copy** button works over the page, and Escape returns focus to the mark.
- Open Settings and the Home clock editor in turn. Close each while observing the browser through the fading panel. The page should return after the final transition with the same field value and scroll position. Repeat with reduced motion enabled and by reopening Settings before its fade finishes. While the clock editor is open, Tab and clicks should stay within the modal and never increment the page counters.

Save the observed result for each step with the commit and actual desktop backend. Record manual results separately from automated smoke output. Stop the fixture and close the temporary app when done.

## Canvas Duo Full Canvas

Use a disposable host and guest session with **Entire canvas** selected. Grant the guest input if testing guest browser interaction. Open the local fixture on the host and pan the Browser card through the lower workspace edge.

1. On each participant, verify the Duo footer occupies its regular bottom row. Use its controls and click its empty padding. The page must receive neither click. Click and scroll the exposed page immediately above the footer. Verify the page responds and retains its field value and scroll position after moving across the edge.
2. Open **Duo Chat**. Verify the panel remains clear of the footer after resizing the window. Click its padding, scroll the message list and type in the input. Click and scroll the exposed page beside the panel and through the gap above the footer. Those points must still reach the page.
3. Open **Duo Chat** with the keyboard and check that the input receives focus. Type an unsent draft, close the panel with Escape and verify focus returns to **Duo Chat**. Reopen it and verify the draft remains. Repeat the footer and chat checks with the Mac app in full screen. Confirm that the terminal-only sharing mode keeps its existing controls.
