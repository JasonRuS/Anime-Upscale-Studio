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

## Какую сборку выбрать

| [Скачать из Releases](https://github.com/JasonRuS/Anime-Upscale-Studio/releases/latest) | Для кого |
|---|---|
| **Full Portable** | Первый запуск без загрузки базовых моделей и FFmpeg. Дополнительные модели и TensorRT устанавливаются отдельно. |
| **Light Portable** | Небольшой архив. После запуска выберите необходимые пакеты в «Компонентах». |
| **EXE** | Обновление уже распакованной Studio. Для первой установки используйте ZIP. |

Распакуйте ZIP в доступную для записи папку и запустите **AnimeUpscaleStudio.exe**. Откройте видео или папку с сериями. Выберите масштаб, сравните короткий участок с оригиналом и добавьте задания в очередь.

## Один эпизод или целый сезон

![Smart с двумя эпизодами и настройками экспорта](docs/images/smart.png)

| Режим | Что можно сделать |
|---|---|
| **Smart** | Посмотреть рекомендации по исходнику и перенести выбранные настройки на совместимые серии. |
| **Studio** | Собрать цепочку обработки, выбрать модель, сравнить кадры шторкой и настроить экспорт. |
| **Expert** | Проверить движки на собственном видео, настроить интерполяцию и оценить расход видеопамяти. |

Для обновления из закрытого репозитория используйте [скрипт с GitHub CLI](docs/RELEASES.md). Встроенная проверка без авторизации рассчитана на публичные выпуски.

### Контроль результата

- Проверка видеоряда и всех аудиодорожек. Метки длительных затемнений и неподвижных сцен можно открыть в плеере.
- Сохранение промежуточных сегментов для совместимых заданий от двух минут и пропуск проверенных готовых файлов.
- Сравнение исходника и результата по выборке кадров. Подозрительные участки можно отправить на отдельный пробный рендер.

Снимки сделаны на демонстрационных данных. Поддержка CUDA, Vulkan, DirectML и TensorRT зависит от видеокарты, драйвера и выбранной модели. Оценки лиц, текста, мерцания и CGI приблизительны.

## Благодарности и условия использования

Спасибо авторам [VideoJaNai](https://github.com/the-database/VideoJaNai), [AnimeJaNai Inference](https://github.com/the-database/animejanai-inference), [FFmpeg](https://ffmpeg.org/), [RIFE](https://github.com/hzwer/Practical-RIFE) и [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN).

Исходники оболочки распространяются по [GPL-3.0-or-later](LICENSE). У движка, моделей и библиотек свои условия. **Full с моделями AnimeJaNai предназначена для некоммерческого использования** согласно [уведомлению поставки](distribution/NOTICE.txt). [Источники и контрольные суммы](distribution/SOURCES.md).
