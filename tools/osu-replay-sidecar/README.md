# Gameplay sidecar

Локальная реконструкция osu!standard. Использует официальный osu!lazer 2026.1204.0, ревизия `95df2fd0baece0fb5a51e7d7b95cdcf2f3d0ffbc`. [Исходники и тесты osu!](https://github.com/ppy/osu/tree/95df2fd0baece0fb5a51e7d7b95cdcf2f3d0ffbc) · [MIT](LICENCE.osu)

## Windows x64

Из корня Medium-копии с .NET 10 SDK в PATH (проверен 10.0.100), Rust и Node.js.

```powershell
npm ci
powershell -NoProfile -File scripts/publish-gameplay.ps1
npm run tauri dev
```

Для установщика выполните `npm run tauri -- build`. Хук сборки сам запускает locked restore и self-contained publish для win-x64. Весь каталог `gameplay` нужен рядом с приложением, включая runtime, DLL и лицензию. Используйте чистую сборочную директорию. Версия SDK определяет версию встроенного runtime. Для диагностики можно задать абсолютный путь к exe через `OSU_REPLAY_GAMEPLAY_SIDECAR`. Внешний файл должен быть доверенным и поддерживать тот же протокол.

## Контракт

`osu-replay-sidecar.exe --resolve-map <MD5>` ищет карту в стандартном хранилище
Windows пользователя. Realm открывается с IsReadOnly и IsDynamic. Успех возвращает
JSON с mapPath и audioPath для файлов без расширения. При отсутствии музыки
audioPath равен null. Код выхода 4 означает отсутствие базы или карты, 2 означает
некорректный MD5, 1 означает ошибку чтения. Пути остаются в нативном процессе.

Один запуск на промах кеша или ручной пересчёт. В stdin поступают JSON v3, команда `analyze-replay`, PID родителя и пути к двум временным копиям. В stdout возвращается один отчёт. При выходе родителя процесс завершается. Rust ограничивает ожидание 120 секундами и ответ 64 МиБ. Внутренний предел симуляции 70 секунд. Незавершённый результат отбрасывается.

В v3 для lazer NM возможен дополнительный отсчёт на открытии окна хвоста между удержанием и отпусканием за ≤16 мс, если обе позиции в пределах радиуса сопровождения от конца слайдера. Это консервативная эвристика дискретизации. Реальные моменты обновления клиента не записаны. Регрессия — `python tests/e2e/slider-tail.py <путь-к-exe>` из корня.

`ReplayClock` передаёт `FrameStabilityContainer` фиксированные отсчёты с шагом 16 мс карты. Обработку кадров, моды, judgement и scoring выполняет osu!lazer. Основной `timeOffset` берётся из HitEvents с фильтром AffectsUnstableRate. Он может отсутствовать, в том числе при промахе по голове слайдера. Смещения частей объекта служат диагностике и не входят повторно в UR. Время в контракте указано в мс карты, в аналитике и Coach смещения пересчитываются в реальные мс.

Импорт, пакетное добавление и открытие библиотеки используют один путь. В Analytics кнопка «Пересчитать в osu!lazer» принудительно обновляет анализ сохранённой записи. При изменении часов, фильтра, SDK с изменением поведения или upstream синхронно меняйте протокол/параметры кеша и версию анализа и повторяйте проверки.

Реплеи stable воспроизводятся с Classic. Интерфейс показывает исходный счёт stable и реконструкцию в шкале lazer. Для lazer сравнение score использует исходное значение из заголовка. Импорт Studio поддерживает стандартные настройки распространённых модов.

NuGet-пакет `ppy.osu.Game.Resources` использует отдельные условия. Большая часть ресурсов распространяется по CC BY-NC 4.0, у некоторых шрифтов собственные лицензии. [Условия osu-resources](https://github.com/ppy/osu-resources/blob/master/LICENCE.md)

Проверка с публичными реплеями скачивает закреплённые версии в `.tmp`, проверяет хеши и прогоняет импорт, библиотеку и процесс из Rust. Скрипт выводит записанные и реконструированные значения для каждого клиента.

```powershell
python scripts/check-gameplay-fixtures.py src-tauri/gameplay/osu-replay-sidecar.exe --repeat 3
```

[Пример stable HDHRDT](https://github.com/daladal/replayviewer-js/tree/13f14ae065a505634cf0176db8d75ea2d4a235fd/examples/minimal/assets) · [Пример stable NM](https://github.com/kszlim/osu-replay-parser/blob/dc47136bb3742b792e944b1be602a2fa525ff7d0/tests/resources/replay.osr) · [Атрибуция примеров lazer](https://github.com/ranelb/osu-critique/blob/70db60527db4510ecd527f550b428bf13431929d/tests/fixtures/ATTRIBUTION.md)

Пакеты osu! дают код правил, обработчик кадров и подсчёт очков из той же версии. Прямой перенос на Rust потребовал бы сохранить связанный жизненный цикл объектов и ввода. `osu-tools` обрабатывает сценарии очков и производительность по статистике. `replayviewer-js` имеет отдельную реализацию judgement под MIT. Локальный C# osuReplayAnalyzer 1.1.5 под MIT связывает hit detection с WPF. В `cmyui/ReplayAnalyzer` лицензия в дереве исходников отсутствует.

[osu-tools](https://github.com/ppy/osu-tools) · [replayviewer-js](https://github.com/daladal/replayviewer-js/blob/13f14ae065a505634cf0176db8d75ea2d4a235fd/src/analyze.ts) · [osuReplayAnalyzer 1.1.5](https://github.com/ravinyan/osuReplayAnalyzer/tree/v1.1.5) · [cmyui/ReplayAnalyzer](https://github.com/cmyui/ReplayAnalyzer)
