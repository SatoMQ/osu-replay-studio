# osu! Replay Studio

Windows desktop app for opening and reviewing local osu!standard replays. Inspect timing and misses, compare compatible attempts, and track your own linked replays in a local player profile.

## Build from source

Requirements: Windows x64, Node.js/npm, Rust with the MSVC toolchain, Microsoft Edge WebView2, and the .NET 10 SDK.

```powershell
npm ci
npm run tauri -- build --bundles nsis
```

The build produces an unsigned NSIS installer. The local analytics screen is the default in production. The osu! profile sandbox uses synthetic data only and is excluded from production; see [development flags](docs/OSU_PROFILE_INTEGRATION.md#explicit-development-gate).

## About this snapshot

This public source snapshot starts at version 0.2.0. Internal Git history, workstation reports and screenshots, private replay inputs, and installers are not included. The app does not use the official osu! API. AI Coach is optional; no API credentials are included.

Third-party notices are provided with the relevant files. No license for reusing the project as a whole has been selected in this snapshot.
