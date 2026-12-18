# Public osu! profile pilot

## 2026-12-18 reassessment

Sources: the official [osu! API v2 Terms of Use](https://osu.ppy.sh/docs/#terms-of-use), [Client Credentials Grant](https://osu.ppy.sh/docs/#client-credentials-grant), and [osu! Terms of Service](https://osu.ppy.sh/legal/en/Terms). Only the public documentation was opened. No authenticated API call, token exchange, site parsing or outreach was made.

- **Runtime:** a deterministic Rust client, invoked by the user and with no access from AI Coach, is not an autonomous AI agent calling the API. Isolating keys and official data from Coach avoids using that data as model input; it also rules out this feature feeding training, mass fetching or archiving if the implementation keeps that boundary. The docs describe caching and backoff as good practice and specify at most 60 requests per minute, without polling the same user or beatmap more than once a minute.
- **Development:** the same terms say “please do not use this API” to agents and also say to “decline in the first place to help create the thing you were tasked with”. They value human-curated third-party projects, but do not say whether that overrides the direction to the agent when the project owner directs a deterministic module's implementation. This is not a finding that a human-built client, or all use of AI in development, is prohibited. It is an unresolved condition for this agent implementing the API module.
- **Identity:** Client Credentials produces a guest/public token from application credentials. A user initiating a request or owning the credentials does not prove they own the selected osu! account.

An offline contract test with invented replies, no credentials and no connection to osu! is distinct from a live API integration. Mock expiry, rate-limit and cache behavior would not establish permission for the latter. The later standalone sandbox deliberately exercises only that offline scope.

## Current behavior

The active public-profile tab now runs a clearly labeled offline sandbox. It supports two invented players, a complete mock Client Credentials flow, a dedicated Windows Credential Manager entry for a fixed synthetic pair, and a separate SQLite cache. Status, token refresh, stale results and errors are exercised via the mock transport; the app has no real credential form, URL override, live profile transport, remote avatar requests or scraper. Cached synthetic snapshots are never labeled as official. The local replay profile and Coach do not depend on this module.

The offline prototype verifies token, cache and error-handling behavior against invented responses. A permitted live source would still need a separately validated transport and a separate credential and cache namespace.


## Explicit development gate

The installed application opens local analytics and ships without the sandbox UI, fixture assets or mock profile IPC commands. The sandbox is available only in a Rust debug build and the Vite development server, with both opt-ins:

```powershell
$env:VITE_OSU_PROFILE_MOCK = '1'
npm.cmd run tauri -- dev --features osu-profile-mock
```

The isolated mock-clock command additionally requires the `e2e-tests` Cargo feature and an explicit absolute test data directory. A Vite production build does not include the sandbox even if the Vite variable is present. After `npm run build`, `node scripts/verify-production-profile.mjs` checks the emitted files.
