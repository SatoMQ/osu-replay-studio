# Windows WebDriver smoke

Run from the repository root in an interactive Windows session with Rust, Node.js, WebView2 and matching Microsoft Edge WebDriver installed. `tauri-driver` is installed with `cargo install tauri-driver --locked`. Download the Edge WebDriver matching the installed WebView2 runtime from Microsoft, then set `MSEDGEDRIVER` to the absolute path of `msedgedriver.exe`.

```powershell
cargo build --locked --manifest-path src-tauri/Cargo.toml --features e2e-tests
$env:MSEDGEDRIVER = 'C:\tools\msedgedriver.exe'
npm run test:e2e
```

The test starts Vite on port 1420 and tauri-driver on port 4444, so both ports must be free. It refuses to import unless the binary reports that the explicit `e2e-tests` feature and isolated data directory are active. A fresh test directory, WebView2 profile, SQLite files and screenshots are written under a temporary directory outside the tracked tree; no production user data is intentionally used. It configures fixture roots through a test-only IPC command and uses the real indexing and replay import commands. The generated silent test audio is not original game audio. The mock Coach does not make an external request. This smoke suite is not a substitute for real replay, original audio, skin, cache, cancellation, or performance validation.

`TAURI_DRIVER` and `E2E_APP` can override executable paths. The test build is separate in behavior from a normal build: never distribute a build with `e2e-tests` enabled. References: [Tauri WebDriver](https://v2.tauri.app/develop/tests/webdriver/) and [manual WebDriver setup](https://tauri.app/develop/tests/webdriver/manual-setup/).

Temporary artifacts are written beneath the system temporary directory (or `E2E_TEMP_ROOT` when set), which must be writable by the application and WebView2 processes. Optionally set both `E2E_REPLAY` and `E2E_MAP_ARCHIVE` to absolute paths for a real `.osr` and matching `.osz`; their contents are copied into the isolated run directory and never added to Git.

## Visual Coach

Set `VISUAL_SCENE=pair` together with `E2E_VISUAL_PYTHON` for the separate-attempt test. The runner imports two synthetic plays, links them to its isolated profile, checks the first note and the same four middle notes, opens the later replay, returns to the original loop, restarts and repeats the comparison from history. Use the matching protocol 3 sidecar. Without `VISUAL_SCENE=pair` the original slider and in-map comparison test runs.

With the isolated test app and drivers above, set `E2E_VISUAL_PYTHON` to a Python 3 executable and run `npm run test:e2e`. Use a build with the gameplay sidecar. Leave real replay, rendering and P2 fixture variables unset. The runner generates a synthetic map, two attempts and a WAV with short tones. It opens the first attempt in local mode and checks the 211 BPM comparison, keyboard navigation, loop bounds, the handoff from Analytics to Coach, slider events and a saved conversation. It removes context from one synthetic message in the isolated test database to verify archive recovery. A local HTTP server holds replies open during navigation for success, error and cancellation checks. Screenshots use the isolated run directory. This test measures player state in WebView2. It cannot measure physical audio latency.

## One exported lazer replay

Set `E2E_LAZER_REPLAY` to an absolute path to a local osu!standard export.
Leave the archive, paired replay and P2 variables unset. This mode copies only
the replay, skips fixture registration and reads the installed user's lazer
Realm and hashed files through the sidecar. Keep the game open for the concurrent
read check. Use a fresh Studio profile (created by the runner). Set
`E2E_EXISTING_VITE=1` only if this checkout is already serving port 1420.
Run `npm run test:e2e` with the drivers above and the updated gameplay sidecar.
The test checks automatic playback before opening Analytics.

## P2 integration and load scenarios

Use the same isolated E2E build and compatible Windows drivers. Clear `E2E_REPLAY` and `E2E_MAP_ARCHIVE`, then point `E2E_P2_PYTHON` at a local Python 3 executable. Python uses only its standard library.

```powershell
$env:E2E_P2_PYTHON = 'C:\path\to\python.exe'
npm run test:e2e
Remove-Item Env:E2E_P2_PYTHON
```

This generates 10 and 30 minute replays, silent audio, two skins with distinct cursor colours, and a queue of separate stress replays. The test checks rendered cursor colours while the same audio continues playing. It drives Coach through a loopback SSE server and holds the response open to test cancellation and retry. The batch test cancels after some results are saved and checks the final library count.

The output includes raw measurements for `Open` from the local index, library reopen, `library_open` IPC, application and WebView2 working set, and `requestAnimationFrame` intervals.

Previously captured replay inputs and frozen Coach evaluation exports are not included in this public snapshot. The automated test defaults and the generated synthetic fixture paths remain available.
