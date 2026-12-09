# LiveSplit One Druid

A prototype Desktop version of LiveSplit One, using the Druid framework and the multiplatform
[livesplit-core][livesplit-core] library.

The Web Version is available at [one.livesplit.org](https://one.livesplit.org/).

## Installation Instructions

Download the latest release for your operating system and archictecture here:
https://github.com/AlexKnauth/livesplit-one-druid/releases/latest

When you run LiveSplit One Druid,
it needs to have permission to read memory of other processes.
- On Mac, that might require running it under `sudo`.
- On Linux, give it permission with one of:
  - setting the capabilities to include `CAP_SYS_PTRACE`, which can be done with
    `sudo setcap CAP_SYS_PTRACE=+eip LiveSplitOne` or some variation of that
  - setting `/proc/sys/kernel/yama/ptrace_scope` to 0, which can be done with
    `echo "0"|sudo tee /proc/sys/kernel/yama/ptrace_scope`
  - running it under `sudo`
- On Windows, it should just work. Windows allows memory reading by default.

## Build Instructions

In order to build LiveSplit One you need the [Rust
Compiler](https://www.rust-lang.org/). You can then build and run the project
with:

```bash
cargo run
```

In order to build and run a release build, use the following command:

```bash
cargo run --release
```

## macOS fullscreen overlay

The timer joins all Spaces and can stay above another application's fullscreen
window, including Silksong. Its existing always-on-top setting remains enabled.
Only the timer window receives the all-Spaces flags. On macOS the process runs
as an accessory application, so it has no running Dock icon or application menu
bar. Use the timer's right-click menu for its controls and Exit command.
Overlay initialization runs once on the first animation frame, after Druid has
selected its launch activation policy.

Run `cargo run -- --version` to identify the source revision of a build. A
`-dirty` suffix means the executable includes uncommitted changes.

Before marking an overlay build ready on macOS:

- Build with `cargo build --release --locked` and check `target/release/livesplit-one --version`.
- Test the packaged app launched from Applications, as well as any standalone
  executable; passing the standalone test alone is insufficient.
- Launch a separate timer with disposable splits and no autosplitter; leave any
  existing attempt untouched.
- Focus fullscreen Silksong and verify the timer stays visible above the game.
- Switch between the desktop and Silksong's fullscreen Space in both directions.
- Move and resize the timer, focus the game again, and repeat the Space switch.
- Exit the test timer normally. Check that ordinary desktop behavior still works.

Notes are not part of this change; showing, hiding, and moving notes will need
another overlay regression check when the notes panel is added.

Initial standalone validation on December 1, 2026 (Apple Silicon, macOS 26.6.2):

- `cargo build --locked -j 2` and `cargo fmt --check` passed.
- `cargo test --locked -j 2` passed; the current timer crate contains zero tests.
- `--version` identified the tested executable as `0.9.1 (e20237a78a92)`.
- The user confirmed the overlay looked correct over fullscreen Silksong.
- The test launch blocked access to the normal timer configuration with
  `sandbox-exec`; its SHA-256 was unchanged after launch.
- The user confirmed the timer stays visible after switching to the desktop
  and back to fullscreen Silksong.
- Moving/resizing and normal exit remain unverified.

A direct launch from Codex failed at the existing global-hotkey initialization
(`CouldntCreateEventTap`), before opening a window. The user launched the test
from Terminal with `sudo`. This overlay change does not fix that startup issue.

Packaged-app follow-up on December 1, 2026:

- The original installed release stayed above desktop windows but disappeared
  in fullscreen Silksong and Safari, despite having the correct window flags
  (`262401`) and floating level (`3`).
- The candidate changes the application to accessory mode after Druid's startup.
  The installed app's log confirms activation policy `1`, window flags `262401`,
  and floating level `3`; the user confirmed fullscreen behavior now looks correct.
- `cargo build --release --locked -j 2` and formatting checks passed for the fix.
- Moving/resizing, editor behavior in accessory mode, and other platforms remain
  unverified. Notes are still not implemented in this fork.

## Saving and loading unfinished attempts

The timer's right-click menu provides **Save Attempt**, **Save Attempt As…**, and
**Load Attempt…**. Saving pauses the timer and leaves it paused. Save asks for a
location the first time, then updates that `.lsattempt` document. Save As writes
a separate copy and makes that the current document. Cancelling a dialog or a
failed write leaves the timer open; a failed Save As keeps the previous document
location. Writes use a synced temporary file and atomic replacement.

One document contains the route and split order, reference times, autosplitter
selections/settings and script path, Real Time and Game Time, recorded split
times, skipped splits, current position, and attempt/pause bookkeeping. It does
not contain the WASM program, Silksong's game save, transient counters, or
internal autosplitter memory. Keep the referenced WASM file available. Prototype
version-1 checkpoints are not supported by the new version-2 document format.

Load requires an idle timer. It validates the document and any selected WASM
module before replacing state, restores the embedded route, and leaves the
attempt paused. It detaches the restored route from the previous `.lss` path so
saving splits cannot overwrite an unrelated route. Use the existing **Resume**
control when ready. Autosplitter updates stay suspended until then; dynamically
generated autosplitter settings controls may become available after resuming.
Close the splits, layout, and autosplitter settings editors before saving/loading.

Closing an unfinished attempt pauses it and asks **Save / Don't Save / Cancel**
only when its saved state has changed. A freshly saved or loaded attempt closes
without this prompt if it stays unchanged; unsaved layout changes still prompt
separately. On macOS, the attempt warning uses a native dialog like the layout
warning. Cancel keeps the timer open and paused. Failed or
cancelled checkpoint saves cannot complete a pending quit. Normal `.lss` saves
remain separate from attempt documents.

Validation: 121 timer-engine tests and six desktop integration tests pass. The
desktop tests cover atomic writes, failed Save As, remembered paths, restoring
both clocks and progress, selected event order, active-attempt refusal, missing
WASM refusal, suspended startup with a real WASM fixture, and cancelling a
pending quit. Live macOS checks are still required for Save/Save As/Load dialogs,
all three close choices, and dialog visibility over fullscreen applications.

## Global hotkey permissions

If the platform refuses global keyboard monitoring, the timer still opens with
its right-click controls. The Hotkeys menu is labelled unavailable; stored
bindings remain editable and key labels use their English physical-key names.
The launch log records the initialization error. Grant the required platform
permission and restart to enable global shortcuts. This does not change
checkpoint data or autosplitter permissions.

## Configuration

The config file and log file are located in the local data directory from [data_local_dir][data_local_dir]:
- Windows: `C:\Users\<name>\AppData\Local\LiveSplit\LiveSplit One\data\config.yml`
- Mac: `/Users/<name>/Library/Application Support/org.LiveSplit.LiveSplit-One/config.yml`
- Linux: `/home/<name>/.local/share/livesplitone/config.yml` or `/root/.local/share/livesplitone/config.yml` if running as `sudo`

If you want a log file, edit the `log` section of the config file to say

```yaml
log:
  enable: true
  level: INFO
  clear: true
```

 Once you run it with an autosplitter open, a `log.txt` file should appear in the same directory as the config.

  [data_local_dir]: https://docs.rs/directories/latest/directories/struct.ProjectDirs.html#method.data_local_dir
  [livesplit-core]: https://github.com/LiveSplit/livesplit-core

## Agent control through MCP

See [the attempt lifecycle MCP guide](mcp/README.md) for launch, save, load, and
safe close tools, setup, and validation.
