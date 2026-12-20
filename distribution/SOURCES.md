# Источники компонентов и соответствие исходному коду (SOURCES)

Внешние исполняемые файлы, библиотеки и модели загружаются из публичных источников с проверкой SHA-256.

## 1. Таблица официальных архивов и контрольных сумм SHA-256

Real-ESRGAN Anime 6B ×4 и архив AnimeJaNai HD V3 ModelsOnly доступны по запросу в разделе «Компоненты» обеих версий. Они исключены из состава Full.

| Компонент | Версия | Официальный URL загрузки | SHA-256 |
|---|---|---|---|
| mpv.exe | v0.42.0 | https://github.com/mpv-player/mpv/releases/download/v0.42.0/mpv-v0.42.0-x86_64-w64-mingw32-full.zip | c7d4ff6a67dd33659f71d81efa56335fea2213c7522fd67235f3abf0d9ea1dbd |
| `aji-0.35.1-windows-x64.zip` | `v0.35.1` | https://github.com/the-database/animejanai-inference/releases/download/v0.35.1/aji-windows-x64.zip | `e113f45eb0d651941aa2c949f06954613dcc0a948227951467b9d54a8d47fed7` |
| `aji-0.35.1-trtrtx-backend-windows-x64.zip` | `v0.35.1` | https://github.com/the-database/animejanai-inference/releases/download/v0.35.1/aji-trtrtx-backend-windows-x64.zip | `80a10d96b797981bfe3d2d71358a68e7841139e2f76756a32246a78c20f76c3e` |
| `4x_RealESRGAN_Anime_6B_fp32.onnx` | `v0.2.2.4`, ONNX SkillSafe | https://huggingface.co/skillsafe-ai/realesrgan-x4plus-anime-6b/resolve/c001be50fae1c7a2bae8b2b4dec5e6fcbdbcca96/model.onnx | `9a029dae374b2cd4c3eb2dbbed857e22e6d785687c767aa12828e7356b9fb378` |
| `2x_AnimeJaNai_HD_V3_ModelsOnly.zip` (UltraCompact и SuperUltraCompact ONNX) | `3.0.0` | https://github.com/the-database/mpv-AnimeJaNai/releases/download/3.0.0/2x_AnimeJaNai_HD_V3_ModelsOnly.zip | `50eefb2b657a19934f33ca002ab8f701b5c960566bd54b23f658bdeb19d7788f` |
| `dml-runtime-windows-x64.7z` | `1.24.4+1.15.4` | https://github.com/the-database/animejanai-inference/releases/download/runtime-2/dml-runtime-windows-x64.7z | `c53692042bdaca616044834b87f9c126634f0e397c12dc7b4c0709917de1e3d4` |
| `ffmpeg-9.1-full_build-shared.7z` | `9.1` | https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-full_build-shared.7z | `6bc6f09cd4379ed914489728044c1e0115861a9d47f7a1c07d71b8bec02708d7` |
| `videojanai-windows-x64.zip` (модели ONNX) | `2.14.3` | https://github.com/the-database/VideoJaNai/releases/download/2.14.3/videojanai-windows-x64.zip | `0ef66b706f1a4865c69790d372cb9f6ecc7a392a236ddcd8e50ef2b058380858` |
| `VapourSynth64-Portable-R82.zip` (опц. VS-DRBA) | `R82` | https://github.com/vapoursynth/vapoursynth/releases/download/R82/VapourSynth64-Portable-R82.zip | `f97ea50c4c9f778eeac4bc4e3e43f86fb3b71787371d06e584e0c47f396874ca` |
| `rife-fp16-2.7z` (`rife_v4.26`, `rife_v4.26_heavy`, `rife_v4.22_lite`) | `models-rife-fp16-2` | https://github.com/the-database/animejanai-inference/releases/download/models-rife-fp16-2/rife-fp16-2.7z | `85fa8aa7408f82636f53a3179998e021708746ff85c7468ae11a0d3157af1451` |
| `packs-windows-x64.json` | `runtime-2` | https://github.com/the-database/animejanai-inference/releases/download/runtime-2/packs-windows-x64.json | `5b6f0450ba4eed34d6e25dde072ce1298f083d91d142fd858495483e7711aea1` |
| `trt-runtime-windows-x64.7z` | `11.4.0.106` | https://github.com/the-database/animejanai-inference/releases/download/runtime-2/trt-runtime-windows-x64.7z | `e90ecfce92ff35af48a595cb16003e4df7a3f77e812737d8e9d14a4a41722d95` |
| `trt-sm75-windows-x64.7z` | `11.4.0.106` | https://github.com/the-database/animejanai-inference/releases/download/runtime-2/trt-sm75-windows-x64.7z | `4ee3d28dd285c7cd477a3938ded3de8e6391c89f24e7c6e0f6a1cf59ad11abd4` |
| `trt-sm86-windows-x64.7z` | `11.4.0.106` | https://github.com/the-database/animejanai-inference/releases/download/runtime-2/trt-sm86-windows-x64.7z | `72ab75e4a6edbdc28381c897821e0b01d4b05d027b70e52d62193220274288bc` |
| `trt-sm89-windows-x64.7z` | `11.4.0.106` | https://github.com/the-database/animejanai-inference/releases/download/runtime-2/trt-sm89-windows-x64.7z | `0983741bb6fc64a7e991fb4a53c73c051bf127b5a13f4faf0f1ec6b572752833` |
| `trt-sm120-windows-x64.7z` | `11.4.0.106` | https://github.com/the-database/animejanai-inference/releases/download/runtime-2/trt-sm120-windows-x64.7z | `f36b2ab932e0ce212a2b612ca14c34981f5f11b37d55b00bccd3565e2ec3d292` |
| `trtrtx-runtime-windows-x64.7z` | `1.7.1.116` | https://github.com/the-database/animejanai-inference/releases/download/runtime-2/trtrtx-runtime-windows-x64.7z | `b2bcc091c399b0e3f0779e298f4a33c721d52d493da707e4356bd2b9a99d66bd` |

## 2. Исходные коды компонентов GPL и открытых проектов

- **Anime Upscale Studio**: полный исходный код Rust (Tauri 2) и React/TypeScript находится в каталоге `app/` репозитория разработки.
- **FFmpeg 9.1 (GPL v3)**:
  - Официальный архив исходников релиза 9.1: `https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz`
  - Скрипты сборки gyan.dev: `https://github.com/GyanD/codexffmpeg`
- **animejanai-inference v0.35.1**:
  - Исходный код тега `v0.35.1`: `https://github.com/the-database/animejanai-inference/tree/v0.35.1`
- **Шрифты интерфейса**:
  - Onest Variable (`OFL-1.1`): `https://github.com/nickshanks/Onest` / `@fontsource-variable/onest`
  - JetBrains Mono Variable (`OFL-1.1`): `https://github.com/JetBrains/JetBrainsMono` / `@fontsource-variable/jetbrains-mono`

Full includes mpv.exe and LICENSE.GPL from the official Windows release. Source and build files are available at https://github.com/mpv-player/mpv/tree/v0.42.0 and https://github.com/mpv-player/mpv/releases/tag/v0.42.0.

The embedded LBP classifier is from https://github.com/nagadomi/lbpcascade_animeface (MIT, see LICENSES/animeface-MIT.txt). SHA-256 of the original XML 9376d30ac38db6bda2a68b88b3b76bbd7e6aa33af47f7f5c76bc88ca75f1ce30.
