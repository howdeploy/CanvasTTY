# Ресурсы CanvasTTY 2.2.2

Источник — [howdeploy/CanvasTTY, v2.2.2](https://github.com/howdeploy/CanvasTTY/tree/v2.2.2). Лицензия репозитория находится в ../LICENSE.

* [ghostty/ghostty-vt.wasm](ghostty/ghostty-vt.wasm) — модуль libghostty-vt 1.0.2 из [CanvasTTY 2.2.2](https://github.com/howdeploy/CanvasTTY/blob/v2.2.2/src/renderer/src/assets/ghostty/ghostty-vt.wasm). SHA-256 `96b619798ad941835cb29326182a46fd68a0aa948ee13c1b16e9bae9d1c84031`. [Лицензия MIT](ghostty/LICENSE) включена в пакеты приложения. Rust-адаптер реализован в `src/session/ghostty/`.
* icon.png взят из build. ../packaging/icon.icns взят из установленной версии для macOS. Для Windows build.rs использует пять исходных PNG из этого ICNS без масштабирования.
* Instrument Sans 400 и 700 получены из src/renderer/src/assets/vendor/sl-ui/text-input/instrument-sans-variable.woff2 при wdth=100. Лицензия приведена в InstrumentSans-OFL.txt. Системные шрифты не распространяются.
* Полная анимация Kisa’s Theme в дополнительном пакете совпадает с файлом в assets/live-terminal-presets/kisa-nocturne.zip. night-coast.webp и codex-128.png взяты из src/renderer/src/assets. Происхождение знаков провайдеров описано в providers.md.
* defaults и platforms содержат обезличенные значения SettingsStore.get() для трёх ОС. В lastDirectory нет пути пользователя. settings и i18n содержат метки, строки и ключевые слова из settingsSearch.ts и lib/i18n.ts. Это данные для интерфейса, не код движка.
* launch-profiles — аргументы CLI из shared/autoMode.ts для поддержанных режимов. terminal-catalog и canvas-catalog соответствуют shared/terminalBackgroundCatalog.ts и assets/live-terminal-presets/catalog.json.
* Опциональные файлы в dist/themes — остальные 143 элемента TERMINAL_BACKGROUND_CATALOG и шесть фонов из архивов live-terminal-presets. В финальном ресурсе themes/live находятся ещё 54 оригинальные рамки из этих ZIP. Исходные постеры фона и рамок берутся из src/renderer/src/features/settings/theme-posters. Для каталога фонов терминалов используются 144 постера из src/renderer/src/assets/ascii-posters, с одним встроенным вариантом. Встроенные ресурсы в папке не дублируются.

* lucide.png содержит 50 значков из src/renderer/src/assets/icons/lucide. Лицензия включена в Lucide-LICENSE.txt. При сборке атласа rsvg-convert отрисовал исходные SVG на белой маске с шагом 48 пикселей.
* gallery содержит шесть статичных фонов из src/renderer/src/assets/theme-backgrounds. Оригинальные AVIF преобразованы в WebP с качеством 90. Для выбора фона используются миниатюры 360 × 240. Тест полной анимации Kisa читает оригинал из дополнительного пакета themes/canvas, если тот распакован в dist/themes.
* provider-install.json содержит общедоступные ссылки из src/renderer/src/lib/providers.ts версии 2.2.2.
* dom/ и rtc/ содержат код Rust, скомпилированный в WebAssembly, и загрузчики, созданные wasm-bindgen. Команды сборки находятся в [dom/README.md](../dom/README.md) и [rtc/README.md](../rtc/README.md).

## Дополнительные ресурсы 0.10

* Обе Windows-ладони взяты из ветки Chromium, использованной в оригинальном приложении. Источник, контрольные суммы и лицензия в [chromium/README.md](chromium/README.md).
* Численные размеры в pixel-layout.json получены из [SkinLayout.ts](https://github.com/howdeploy/CanvasTTY/blob/v2.2.2/src/renderer/src/features/skins/SkinLayout.ts). Отдельный сборщик рамок (`packaging/build-frame-pack.rs`) переводит 53 исходных AVIF в WebP без потерь. Требуются avifdec и cwebp.
* Резервные глифы для китайского и японского текста основаны на [Noto Sans SC из Google Fonts](https://github.com/google/fonts/tree/main/ofl/notosanssc). Лицензия [SIL OFL](NotoSansSC-OFL.txt). Исходный файл NotoSansSC[wght].ttf имеет SHA-256 `a3041811a78c361b1de50f953c805e0244951c21c5bd412f7232ef0d899af0da`. Общий набор получен через FontTools 4.69.1, расширенный в этом срезе пересобран через FontTools 4.68.0. Использован вес 400 без хинтинга и дополнительных функций раскладки. Сжатие gzip уровня 9 с нулевой меткой времени.
* В 0.10.3 `NotoSansSC.ttf.gz` встроен в исполняемый файл и содержит 29 240 кодовых точек в U+2E80…9FFF, U+F900…FAFF и U+FF01…FFEF. Шрифт распаковывается по запросу. Старый поднабор `NotoSansSC-common.ttf.gz` отдельно в приложение не включается.
* `theme-index.json` содержит размеры, хеши и диапазоны WebP в `theme-previews.bin`. Исходники миниатюр и загружаемые оригиналы взяты из [зафиксированной версии 2.2.2](https://github.com/howdeploy/CanvasTTY/tree/a8b3c1d80d522f0f82a5c223dfc4bd319740c880). Команда генерации и проверки описана в [руководстве по сборке](../BUILD.md#темы-и-пакеты).
* Тексты pixel-brief-ru.txt и pixel-brief-en.txt получены вызовом pixelThemeAgentPrompt из src/renderer/src/features/settings/pixelThemeAgentPrompt.ts версии 2.2.2. Это тексты, копируемые кнопкой редактора темы.

* `author-themes.json` содержит 6 описаний `assets/*-profile/preset.json` из v2.2.2, имена файлов, размеры и контрольные суммы. При сборке большие обои сверяются с `themes/canvas`. В `themes/authors` копируются 12 оригинальных GIF для слотов часов и аватара. Расширенный шрифт хранится в исходном дереве и копируется в `themes/fonts` при сборке.
* `tests/fixtures/green.avif` служит только для проверки отрисовки и копирования. Это искусственный прямоугольник 96 × 64 пикселя в YUV 4:4:4 с постоянными значениями 145, 54 и 34 в ограниченном диапазоне. К файлам темы он не относится.
* Сборка [модулей WebAssembly и комплекта оформления](../BUILD.md) запускается из Rust через `cargo run --locked --example assets`. Браузерный код использует привязки к системному движку и встроенные HTML/CSS. Сторонний исполняемый код в авторские пакеты не добавляется.
