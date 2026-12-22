<div align="center">
  <img src="app/public/app-icon.png" width="82" alt="">
  <h1>Anime Upscale Studio</h1>
  <p>Апскейл аниме, интерполяция кадров и проверка результата на Windows.</p>
  <p>
    <a href="https://github.com/JasonRuS/Anime-Upscale-Studio/releases/latest"><img alt="Windows x64" src="https://img.shields.io/badge/Windows-x64-5476C1?style=flat-square"></a>
    <a href="LICENSE"><img alt="GPL-3.0-or-later" src="https://img.shields.io/badge/Studio-GPL_3.0+-C95470?style=flat-square"></a>
    <img alt="Tauri 2" src="https://img.shields.io/badge/Tauri-2-39686E?style=flat-square">
  </p>
  <p><a href="https://github.com/JasonRuS/Anime-Upscale-Studio/releases/latest"><b>Скачать для Windows</b></a> · <a href="app/README.md">Сборка</a> · <a href="docs/RELEASES.md">Обновления</a> · <a href="distribution/NOTICE.txt">Авторы и лицензии</a></p>
</div>

![Стартовый экран Studio](docs/images/welcome.png)

> **О происхождении проекта**  
> Неофициальная адаптация идей [VideoJaNai](https://github.com/the-database/VideoJaNai) с отдельным интерфейсом на Tauri, React и Rust. За нейросетевую обработку отвечает [AnimeJaNai Inference](https://github.com/the-database/animejanai-inference) от **the-database**. Все права на исходные движки, модели и сторонние компоненты принадлежат их авторам. Это самостоятельная ветка развития интерфейса без подтверждённой истории прямого Git-форка. Проект не является официальным релизом the-database.

## Что нового в 0.0.2

В **Light** весь путь от выбора серий до экспорта помещается на одном экране. Для цепочек моделей, обрезки, профилей и покадровой проверки откройте **Studio**. Если раньше был выбран Smart, откроется Light. Сохранённый Expert откроет Studio с доступом ко всем расширенным настройкам.

![Light с выбранными сериями и моделью «Скорость + детали»](docs/images/light-mode.png)

**Масштаб до модели.** Для видео 3840×2160 выберите «Скорость + детали», оставьте размер кадра «По модели» и задайте ×1,5. На вход Sharp Performance ×2 пойдёт кадр 2880×1620, а на выходе получится 5760×3240. Отдельная настройка «Размер кадра» задаёт разрешение после обработки.

| Фильтры | Экспорт |
| --- | --- |
| [![Настройки RIFE и обработки дублей](docs/images/light-filters.png)](docs/images/light-filters.png) | [![Настройки контейнера, кодера и качества](docs/images/light-export.png)](docs/images/light-export.png) |
| Выберите модель RIFE и множитель FPS. Для статичных рисунков можно отключить создание промежуточного движения. | Выберите контейнер, кодер и качество. Сохраните результат рядом с исходником или задайте папку и шаблон имени. |

## Установка и обновление

| Задача | Что делать |
| --- | --- |
| Первая установка на Windows x64 | [Скачайте ZIP 0.0.2](https://github.com/JasonRuS/Anime-Upscale-Studio/releases/download/v0.0.2/AnimeUpscaleStudio-v0.0.2.zip), распакуйте в доступную для записи папку и запустите `AnimeUpscaleStudio.exe`. Установите базовые пакеты через интернет. |
| Обновление с 0.0.1 | Завершите очередь и откройте **Компоненты → Проверить обновления → Скачать обновление Studio**. После проверки SHA-256 закройте приложение и запустите `AnimeUpscaleStudio-v0.0.2.exe` рядом с папкой `data`. |
| Ручное обновление | Скачайте [EXE](https://github.com/JasonRuS/Anime-Upscale-Studio/releases/download/v0.0.2/AnimeUpscaleStudio-v0.0.2.exe) и сверьте хеш с [SHA256SUMS.txt](https://github.com/JasonRuS/Anime-Upscale-Studio/releases/download/v0.0.2/SHA256SUMS.txt). Оставьте прежний EXE для отката. |

Для перехода с прежней нумерации используйте ручное обновление. [Инструкция](docs/RELEASES.md) · [Изменения](docs/CHANGELOG.md) · [Проверка на Windows](docs/QA.md)

## Работа с сериями

Откройте папку в Light. Щелчок по миниатюре меняет кадр для просмотра, галочка добавляет серию в выборку. Чтобы отметить диапазон, удерживайте Shift при выборе последней серии.

В Studio откройте «Анализ сезона», чтобы подобрать модели для отдельных серий. Проверьте рекомендации перед применением. Серии с индивидуальными настройками останутся без изменений.

После экспорта откройте «Кинозал и проверка результата». Из предупреждения можно перейти к нужному кадру или подготовить короткое превью.

### Контроль результата

- Проверка видеоряда и всех аудиодорожек. Метки длительных затемнений и неподвижных сцен можно открыть в плеере.
- Сохранение промежуточных сегментов для совместимых заданий от двух минут и пропуск проверенных готовых файлов.
- Сравнение исходника и результата по выборке кадров. Подозрительные участки можно отправить на отдельный пробный рендер.

Снимки сделаны на демонстрационных данных. Поддержка CUDA, Vulkan, DirectML и TensorRT зависит от видеокарты, драйвера и выбранной модели. Оценки лиц, текста и мерцания приблизительны.

## Благодарности и условия использования

Спасибо авторам [VideoJaNai](https://github.com/the-database/VideoJaNai), [AnimeJaNai Inference](https://github.com/the-database/animejanai-inference), [FFmpeg](https://ffmpeg.org/), [RIFE](https://github.com/hzwer/Practical-RIFE) и [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN).

Исходники оболочки распространяются по [GPL-3.0-or-later](LICENSE). У движка, моделей и библиотек свои условия. **Модели AnimeJaNai предназначены для некоммерческого использования** согласно [уведомлению поставки](distribution/NOTICE.txt). [Источники и контрольные суммы](distribution/SOURCES.md).
