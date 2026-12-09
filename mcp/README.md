# Attempt lifecycle MCP

Four tools for the versioned desktop fork, using Python 3's standard library and
the MCP [stdio transport](https://modelcontextprotocol.io/specification/2025-06-18/basic/transports).
The bridge supports protocol version `2025-06-18` and the standard
[tool result format](https://modelcontextprotocol.io/specification/2025-06-18/server/tools).

| Tool | Arguments | Behavior |
| --- | --- | --- |
| `launch_timer` | `{}` | Reuse a compatible running timer or open the configured macOS app and wait for readiness. |
| `save_attempt` | `{}` or `{"path":"/absolute/run.lsattempt"}` | Pause and save the current document, or save to a new document. First save requires a path. |
| `load_attempt` | `{"path":"/absolute/run.lsattempt"}` | Restore its embedded route, clocks, progress and autosplitter settings into an idle timer, paused. |
| `close_timer` | `{}` | Refuse unsaved work/open editors; otherwise request exit and wait for the control server to stop. |

Save remembers a new path only after success. Save As refuses another existing
file. Write failures leave the timer paused. Load requires the saved WASM file
to remain available. Close never clicks a dialog or discards changes, and a
refused close does not pause a running attempt. Unsaved layout or ordinary split
file changes must be saved in the UI. A saved/loaded paused attempt can close
because its route is already embedded in the attempt document.

## Build the demo

This branch includes the merged save-dialog fix from PR #7. From a clean commit:

```sh
cargo test --offline --locked -j 2
python3 -m unittest discover -s mcp -v
cargo build --release --locked -j 2
python3 mcp/package_demo.py
```

The packager creates `target/LiveSplit MCP Demo.app`, with a disposable route,
the bridge, and an example `Contents/Resources/mcp-client.json`. Move an existing
target bundle aside before rebuilding. Install the bundle in `~/Applications`.
The packager does not overwrite installed apps or alter client configuration.

The demo uses port **16835**, starts with autosplitter updates deferred, and
blocks access to normal user/root timer configuration. Its own route and log
live in `~/Library/Application Support/LiveSplit MCP Demo/`. Start/Resume remain
manual controls. The main LiveSplit app and port 16834 are independent.

Example client configuration for the installed demo:

```json
{
  "mcpServers": {
    "livesplit-demo": {
      "command": "python3",
      "args": [
        "/Users/tuvyamacklin/Applications/LiveSplit MCP Demo.app/Contents/Resources/mcp/timer_mcp.py",
        "--app", "/Users/tuvyamacklin/Applications/LiveSplit MCP Demo.app",
        "--port", "16835"
      ]
    }
  }
}
```

`launch_timer` opens the app bundle's launcher, preserving demo isolation and
the existing macOS administrator authentication flow. Authentication cancellation
or a startup failure leaves the tool waiting up to 45 seconds for readiness,
then reports an error; it does not retry launching. Launches are serialized
across bridge processes. The bundle must declare `LiveSplitMCPVersion: 1` and
`LiveSplitMCPPort` matching the bridge's configured port. An incompatible process
already answering on that port produces an error instead of another launch.
The bridge's defaults remain the main app and port 16834; use the explicit demo
configuration above until a compatible production app is installed.

## Limits and validation

The app server binds only to `127.0.0.1`. It retains the existing timer protocol;
other local processes can issue those commands. Do not forward the port. Browser
HTTP requests are rejected, requests are bounded, and queued MCP actions expire
after ten seconds. File writes and app state changes reuse the UI's code paths.

After a timeout, inspect the app before retrying a save/load: it may already have
completed. Close is acknowledged before exit and rechecked on the UI thread. New
changes before exit keep the app open, and the bridge reports incomplete shutdown.

Tests cover lifecycle rules, expired actions, file preservation, invalid inputs,
stdio/TCP communication, launch reuse, and bundle/port validation. Packaged-app
authentication and fullscreen behavior require live validation.
