# osu!standard reference fixtures

## P4.2c — общие fixtures, OD и stacking (2026-12-11)

Rust telemetry tests читают общий tests/reference/osu-standard.json. Для lazer no-mod OD 0/5/10 проверены меховые окна 199,5/149,5/99,5 мс и соседние целочисленные нажатия с обеих сторон через find_candidates. Это проверка окна кандидата 50, не классификация игровых judgement. Stable, modded lazer и дробные replay timestamps на точной границе отдельно не подтверждены.

Исправлена геометрия playback для поддержанного lazer no-mod: analytics получает оригинальные координаты и вычисляет stack один раз; после анализа те же смещения применяются к координатам объекта и точкам slider path для renderer. Тест пары стекованных кругов сравнивает playback и аналитический центр. Формат карты до v6 и stable сохраняют прежнюю геометрию: их stacking и порядок HR/stacking не реализованы и не подтверждены. Modded lazer отклоняется. Версия кеша analytics-1.2.0; тест инвалидации кеша 1.1.0 прошёл.

Проверки: cargo test --locked --manifest-path src-tauri/Cargo.toml import:: — 26 passed, 1 ignored; cargo test --locked --manifest-path crates/telemetry/Cargo.toml — 46 passed; node --test tests/reference/*.test.mjs — 9 passed; cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings — успешно; feature build и штатные synthetic/real E2E — успешно. Нет сравнения физического пикселя renderer с аналитической геометрией, отдельных тестов HR+stack и полного набора границ 300/100: игровая реконструкция stable недоступна.


## P4.2 — геометрия и production reference tests (2026-12-11)

Stable HR CS исправлен с множителя 1,4 на 1,3; CS5 теперь 6,5. AR по-прежнему умножается на 1,4. Версия ANALYSIS_VERSION повышена до analytics-1.1.0 для инвалидации кеша. Источник — закреплённая официальная wiki osu! в tests/reference/osu-standard.json. Изменение проверено через реальный Rust import HR+DT, включая координаты и времена.

Проверки: cargo test --locked --manifest-path src-tauri/Cargo.toml import:: — 24 passed, 1 ignored; cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings — успешно; cargo test --locked --manifest-path crates/telemetry/Cargo.toml — 45 passed; node --test tests/reference/*.test.mjs — 9 passed; изолированные synthetic и real-replay npm run test:e2e — успешно. Generic тест инвалидации кеша прошёл; миграция заполненного кеша версии 1.0.0 отдельным end-to-end сценарием не проверена.

Этап P4.2 остаётся частичным: Rust production тесты используют отдельные hard-coded эталоны и лишь проверяют наличие идентификаторов JSON, а не читают значения из fixtures. Полная матрица HR/EZ/DT/NC/HT, OD и крайние случаи, отсутствие двойного применения, а также согласованность стековой геометрии renderer/backend не подтверждены. Modded lazer по-прежнему отклоняется. Legacy поправка радиуса renderer и physical A/V не изменялись. Реконструкция стабильных judgement по-прежнему недоступна.


Run the standalone suite from the repository root with:

```powershell
node --test tests/reference/reference.test.mjs
```

It uses only Node's built-in test/assert/fs modules and the checked-in
[`osu-standard.json`](./osu-standard.json). The expected numbers are materialized
in JSON and checked by independent formula code in `reference.test.mjs`; the
suite makes no network calls. Most vectors are independently checked reference
contracts, not direct production tests. One test imports production functions
from `src/playback.ts` to compare AR preempt, CS radius, and playback rate.

## Provenance and versioning

The official `ppy/osu-wiki` pages are pinned to repository revision
`4d342b094ed541d8a3afcd2f9c8b175fa36e610d` (resolved from its `master` ref on
2026-12-11). The stable/lazer-compatible hit-window implementation citation is
the official `ppy/osu` source snapshot
`554afa934fdf22339822a3976845dc46c0effd55`, supplied as a pinned source
reference. Each source record in the JSON identifies the claims for which it is
used. The formulas and small integer examples are independently transcribed and
calculated here; the fixtures do not call osu! code or claim that agreement
between formulas proves client parity.

Stable is closed-source. The wiki describes stable boundary behavior and slider
leniency, but no particular stable executable was run. The pinned lazer source
file is evidence for that source revision only; it does not prove that a stable
version or every lazer release behaves identically. Any client/version behavior
without direct execution or captured reference data is marked unverified or
null in the vectors.

## Coverage

- Stable-style base osu! 300/100/50 timing windows, strict boundaries, HR/EZ
  difficulty adjustment, DT/HT rate conversion, and formula rounding.
- CS radius including the documented legacy multiplier; AR preempt and HR
  vertical playfield mirroring.
- Audio-relative `.osu` object time/coordinates and synthetic circle, linear
  slider, and spinner records.
- Documented stable slider leniency and OD-based spinner requirement, kept
  distinct from observed slider/spinner outcomes.
- Timing error examples, a missing-observation case with unknown judgement/miss,
  population-standard-deviation UR, stable map-time rate effect, and lazer's
  documented real-time UR version boundary.
- Client-dependent and unobserved values (`actualSpinnerClear`, lazer slider
  judgement, and game judgement from incomplete observations) remain null.

## Limits

All inputs are synthetic; there are no `.osr`/`.osu` user replays, score files,
or game-client traces. The production comparison makes a known difference
explicit: `playback.ts` computes `54.4 - 4.48 * CS`, while the wiki reference
includes the `1.00041` legacy replay correction. At CS5 the values are 32 and
32.01312 osu!pixels; at HR-adjusted CS10 they are 9.6 and 9.603936. The test
asserts this is an expected difference, not a failure or a claim that the
renderer must change. AR preempt agrees with the formula vectors. This harness
does not directly call the Rust importer/reconstructor, so map parsing, mirror
transformation, actual hit association, and imported replay clock behavior are
fixture-contract-only here.

The suite validates documented arithmetic and selected frontend playback
helpers, not renderer output or the analysis engine. It does not settle exact
sub-millisecond judgments, replay timestamp
semantics across builds, slider tick/tail outcomes, notelock, lazer Classic
settings, or per-version stable/lazer parity. The JSON's `unverified` array is
part of the fixture contract and should be updated alongside any future
independent client-captured vectors.
