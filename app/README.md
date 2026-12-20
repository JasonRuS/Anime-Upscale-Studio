# Anime Upscale Studio — Инструкция воспроизводимой сборки

Настольное портативное приложение на базе **Tauri 2 + Rust + React 19 + TypeScript + Motion** для нейросетевого апскейла, интерполяции и кодирования аниме в Windows 11 x64.

## 1. Требования для сборки из исходников

- **Windows 11 x64**
- **Node.js 20.19+ в ветке 20 или Node.js 22.12+** и `npm`
- **Rust 1.93+** (`stable-x86_64-pc-windows-msvc` или `stable-x86_64-pc-windows-gnu`)
- C-компилятор под выбранный Rust target. Для MSVC используйте Visual Studio Build Tools с C++. Для GNU подойдёт LLVM-MinGW. Укажите пути к его `clang.exe` и `llvm-ar.exe` в переменных `CC` и `AR`.

Готовому приложению (`AnimeUpscaleStudio.exe`) Node.js, Rust, Python, терминал или права администратора **не требуются**.

## 2. Проверка и сборка приложения

```powershell
cd app
$env:CARGO_TARGET_DIR = "E:\aus-build\target"
npm ci

# Проверка типов TypeScript и сборка фронтенда
npx tsc --noEmit
npm run build

# Проверка и модульные тесты Rust
cd src-tauri
cargo check --locked
cargo test --locked

# Нативная release-сборка Tauri (встраивает dist/ внутрь AnimeUpscaleStudio.exe)
cd ..
npx tauri build --no-bundle
```

Если путь рабочей папки содержит пробелы или кириллицу и используется GNU-линковщик, задайте путь для артефактов без пробелов и кириллицы перед всеми командами Cargo и Tauri.

```powershell
$env:CARGO_TARGET_DIR = "E:\aus-build\target"
npx tauri build --no-bundle
```

Готовый бинарник создаётся по пути `$env:CARGO_TARGET_DIR\release\AnimeUpscaleStudio.exe` (или `app\src-tauri\target\release\AnimeUpscaleStudio.exe`).

## 3. Сборка поставок Full Portable и Light Portable

Архивы официальных зависимостей и их SHA-256 перечислены в `../distribution/SOURCES.md`. Упаковщик проверяет хеш каждого архива перед извлечением и записывает `SHA256SUMS.txt` в поставку. Для обеих поставок используйте один release-бинарник.

Из каталога `app` запустите `..\_downloads\fetch.ps1`, чтобы скачать и проверить входные архивы Full. Параметр `-IncludeTensorRt` дополнительно загрузит пакеты TensorRT для локального использования.

```powershell
# Полная портативная сборка + ZIP
powershell -ExecutionPolicy Bypass -File tools\assemble-portable.ps1 `
  -Variant Full `
  -Exe "$env:CARGO_TARGET_DIR\release\AnimeUpscaleStudio.exe" `
  -Out "..\release\v4.4.0\Full\AnimeUpscaleStudio" `
  -Zip "..\release\v4.4.0\AnimeUpscaleStudio-v4.4.0-Full-Portable-win-x64.zip"

# Облегчённая сборка Light + ZIP
powershell -ExecutionPolicy Bypass -File tools\assemble-portable.ps1 `
  -Variant Light `
  -Exe "$env:CARGO_TARGET_DIR\release\AnimeUpscaleStudio.exe" `
  -Out "..\release\v4.4.0\Light\AnimeUpscaleStudio" `
  -Zip "..\release\v4.4.0\AnimeUpscaleStudio-v4.4.0-Light-Portable-win-x64.zip"
```

Для Authenticode-подписи используйте доверенный сертификат издателя из `Cert:\CurrentUser\My`. Подпишите release-бинарник один раз перед упаковкой, чтобы EXE в обоих архивах совпадали по SHA-256. Упаковщик также поддерживает `-SigningCertificateThumbprint` и `-TimestampServer` для подписи отдельной поставки.

## 4. Сквозной перенос дорожек

При экспорте в MKV, MP4 или MOV приложение обрабатывает видеоряд и копирует совместимые аудиодорожки и встроенные субтитры из исходника. Вложения, главы, языки, названия и флаги дорожек также берутся из источника. Уже вжитые надписи остаются частью видеоряда. Предпросмотр, сравнение моделей и последовательности PNG/WebP содержат только изображение.

Перед добавлением в очередь мастер проверяет совместимость всех файлов с выбранными контейнерами пробной сборкой с комплектным FFmpeg. Для несовместимых аудиодорожек и текстовых субтитров мастер показывает исходный и выходной кодек и запрашивает одно подтверждение на всю пачку. Для графических субтитров и вложений нужен контейнер, который позволяет сохранить их целиком. Например, ASS со вложенными шрифтами сохраняются в MKV. Консольный режим и автоматические задания из папки наблюдения копируют совместимые дорожки. При необходимости конвертации задание нужно подтвердить в мастере.

Обрезка и экспорт сцен блокируются, когда у источника есть дорожки или главы, привязанные ко времени. Для такого источника с переменной частотой кадров требуется сохранить VFR и отключить интерполяцию, деинтерлейс и рендер сегментами. Устаревшие параметры звука, субтитров и OCR в сохранённых профилях и заданиях игнорируются.

Отдельная сквозная проверка использует установленный движок, модели и Vulkan. Запускайте её из каталога `app`, указав путь к Full Portable или к рабочей установке с загруженными компонентами. Скрипт создаёт короткие образцы и результаты во временной папке Windows.

```powershell
powershell -ExecutionPolicy Bypass -File tools\check-passthrough.ps1 -ComponentsDir 'D:\Programs\AnimeUpscaleStudio'
```

## Классификатор CGI

Веса встроены в приложение. Для повторного обучения запустите `python tools/train-cgi.py` из каталога app с NumPy 2.5.5 и Pillow 12.3.0. Сеть 12 → 20 → 1 сравнивает пространственные градиенты и кривизну яркости в областях 48×48. Для обучения использовано 2000 пар процедурных рисунков с дискретным и плавным затенением. Для проверки оставлено 400 других пар. На этой синтетической выборке точность составила 95,25%. Для аниме с ручной разметкой метрика не измерена. Оценка не является калиброванной вероятностью.
