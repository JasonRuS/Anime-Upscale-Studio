//! Source streams for a finished video. The render intermediate supplies only the new video.
use crate::{engine, portable::PortablePaths, probe::MediaInfo, proc, settings::RenderSettings};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::{Path, PathBuf}, time::SystemTime};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TrackConversion {
    pub index: u32,
    pub kind: String,
    pub from: String,
    pub to: String,
    pub name: Option<String>,
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SourceStamp {
    size: u64,
    modified: SystemTime,
}

impl SourceStamp {
    fn read(path: &Path) -> Result<Self, String> {
        let file = std::fs::metadata(path).map_err(|e| e.to_string())?;
        Ok(Self { size: file.len(), modified: file.modified().map_err(|e| e.to_string())? })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PreparedTracks {
    stamp: SourceStamp,
    container: String,
    encoder: String,
    pixel_format: String,
    preset: String,
    pub changes: Vec<TrackConversion>,
}

impl PreparedTracks {
    pub(crate) fn matches_settings(&self, render: &RenderSettings) -> bool {
        self.container == render.container && self.encoder == render.encode.encoder
            && self.pixel_format == render.encode.pix_fmt && self.preset == render.encode.preset
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Manifest {
    streams: Vec<Stream>,
    #[serde(default)]
    chapters: Vec<Chapter>,
    #[serde(default)]
    format: Format,
    #[serde(skip)]
    first_video_pts: Option<f64>,
    #[serde(skip)]
    changes: Vec<TrackConversion>,
}

#[derive(Debug, Default, Deserialize)]
struct Format {
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct Stream {
    index: u32,
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    codec_name: String,
    #[serde(default)]
    disposition: BTreeMap<String, u8>,
    #[serde(default)]
    tags: BTreeMap<String, String>,
    start_time: Option<String>,
    #[serde(default)]
    extradata_hash: Option<String>,
    #[serde(default)]
    codec_tag_string: String,
    channels: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct Chapter {
    start_time: String,
    end_time: String,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

fn seconds(value: Option<&str>) -> Option<f64> {
    value?.parse::<f64>().ok().filter(|n| n.is_finite())
}

impl Stream {
    fn tag(&self, name: &str) -> Option<&str> {
        self.tags.iter().find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str()).filter(|value| !value.is_empty())
    }

    fn display_name(&self) -> Option<&str> {
        self.tag("title").or_else(|| self.tag("name"))
            .or_else(|| self.tag("handler_name").filter(|value| !default_handler(value)))
    }
    fn is_picture(&self) -> bool {
        self.disposition.get("attached_pic") == Some(&1)
    }

    fn start(&self) -> Option<f64> {
        seconds(self.start_time.as_deref())
    }

    fn flags(&self) -> Vec<&str> {
        self.disposition.iter().filter(|(_, enabled)| **enabled == 1)
            .map(|(name, _)| name.as_str()).collect()
    }

    fn label(&self) -> String {
        format!("#{} ({} {})", self.index, self.codec_type, self.codec_name)
    }

    // MOV/MP4 describe chapters with a text data track in addition to the logical chapter list.
    // FFmpeg rebuilds that helper from -map_chapters. Other timed data tracks are mapped normally.
    fn chapter_carrier(&self) -> bool {
        self.codec_type == "data" && self.codec_tag_string == "text"
            && self.tags.iter().any(|(key, value)| key.eq_ignore_ascii_case("handler_name") && value == "SubtitleHandler")
    }
}

impl Manifest {
    pub(crate) fn read(ffprobe: &Path, path: &Path) -> Result<Self, String> {
        let out = proc::std_command(ffprobe)
            .args(["-v", "error", "-of", "json", "-show_streams", "-show_chapters", "-show_format",
                "-show_data_hash", "sha256"])
            .arg(path).output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
        }
        let mut manifest: Self = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
        if let Some(video) = manifest.video() {
            // Reordered video in Matroska can report the container start as the stream start.
            let sample = proc::std_command(ffprobe)
                .args(["-v", "error", "-select_streams", &video.index.to_string(),
                    "-read_intervals", "%+#32", "-show_entries", "packet=pts_time", "-of", "csv=p=0"])
                .arg(path).output().map_err(|e| e.to_string())?;
            if !sample.status.success() {
                return Err(String::from_utf8_lossy(&sample.stderr).trim().to_owned());
            }
            manifest.first_video_pts = String::from_utf8_lossy(&sample.stdout).lines()
                .filter_map(|line| seconds(line.split(',').next())).min_by(f64::total_cmp);
        }
        Ok(manifest)
    }

    fn video(&self) -> Option<&Stream> {
        self.streams.iter().find(|stream| stream.codec_type == "video" && !stream.is_picture())
    }

    pub(crate) fn video_start(&self) -> f64 {
        self.first_video_pts.or_else(|| self.video().and_then(Stream::start)).unwrap_or_default()
    }

    fn copied(&self) -> impl Iterator<Item = &Stream> {
        let video = self.video().map(|stream| stream.index);
        self.streams.iter().filter(move |s| Some(s.index) != video
            && (self.chapters.is_empty() || !s.chapter_carrier()))
    }

    pub(crate) fn add_maps(&self, args: &mut Vec<String>, input: usize, container: &str) {
        for (i, stream) in self.copied().enumerate() {
            let output = i + 1;
            args.extend(["-map".into(), format!("{input}:{}", stream.index)]);
            let flags = stream.flags();
            args.extend([format!("-disposition:{output}"),
                if flags.is_empty() { "0".into() } else { flags.join("+") }]);
            if matches!(stream.codec_type.as_str(), "audio" | "subtitle") {
                if let Some(name) = stream.display_name() {
                    let key = if container == "mkv" { "title" } else { "handler_name" };
                    let mut value = name;
                    if matches!(container, "mp4" | "mov") {
                        // MOV muxer writes the track name from title. A distinct
                        // handler_name must survive the round trip as well.
                        if let Some(handler) = stream.tag("handler_name").filter(|h| !default_handler(h) && *h != name) {
                            args.extend([format!("-metadata:s:{output}"), format!("title={name}")]);
                            value = handler;
                        }
                    }
                    args.extend([format!("-metadata:s:{output}"), format!("{key}={value}")]);
                }
            }
        }
        args.extend(["-map_metadata".into(), input.to_string(), "-map_chapters".into(), input.to_string()]);
    }

    pub(crate) fn add_conversions(&self, args: &mut Vec<String>) {
        for (i, stream) in self.copied().enumerate() {
            if let Some(change) = self.changes.iter().find(|change| change.index == stream.index) {
                let output = i + 1;
                let encoder = if change.to == "subrip" { "srt" } else { &change.to };
                args.extend([format!("-c:{output}"), encoder.into()]);
                if encoder == "aac" {
                    let bitrate = stream.channels.unwrap_or(2).saturating_mul(96).clamp(128, 768);
                    args.extend([format!("-b:{output}"), format!("{bitrate}k")]);
                }
            }
        }
    }

    fn has_timed_tracks(&self) -> bool {
        !self.chapters.is_empty() || self.copied().any(|s| s.codec_type != "attachment" && !s.is_picture())
    }
}

pub(crate) fn is_video_export(r: &RenderSettings, media: &MediaInfo) -> bool {
    !media.is_image && !media.is_cbz && matches!(r.container.as_str(), "mkv" | "mp4" | "mov")
}

fn has_timed_tracks(media: &MediaInfo) -> bool {
    !media.audio.is_empty() || !media.subtitles.is_empty() || media.chapters > 0 || media.data_streams > 0
}

pub(crate) fn timeline_problem(r: &RenderSettings, media: &MediaInfo, timed: bool, en: bool) -> Option<String> {
    if !timed { return None; }
    let trim = r.trim_enabled && (r.trim_start_sec > 0.001 || r.trim_end_sec > 0.001
        || r.multi_trim_ranges.iter().any(|range| range.end_sec > range.start_sec));
    if trim || r.scene_cut_mode == "clips" {
        return Some(if en {
            "Trimming or exporting scene clips changes the video timeline. Turn it off to preserve the original audio, subtitles and chapter timing."
        } else {
            "Обрезка или экспорт сцен меняет временную шкалу. Отключите этот режим, чтобы сохранить синхронизацию исходного звука, субтитров и глав."
        }.into());
    }
    if media.video.as_ref().is_some_and(|v| v.vfr) && (!r.preserve_vfr
        || engine::rife_active_for_media(r, media).0 || r.deinterlace != "off"
        || r.chunked_resume) {
        return Some(if en {
            "The source has variable frame timing. Enable VFR preservation and turn off interpolation, deinterlacing and chunking before copying the timed tracks."
        } else {
            "У источника переменная частота кадров. Для сквозного переноса включите сохранение VFR и отключите интерполяцию, деинтерлейс и рендер сегментами."
        }.into());
    }
    None
}

pub(crate) fn plan_problems(r: &RenderSettings, media: &MediaInfo, en: bool) -> Vec<(engine::PlanTarget, String)> {
    if !is_video_export(r, media) { return Vec::new(); }
    let mut issues = Vec::new();
    if let Some(problem) = timeline_problem(r, media, has_timed_tracks(media), en) {
        issues.push((engine::PlanTarget::Trim, problem));
    }
    if r.container == "mp4" || r.container == "mov" {
        let container = r.container.to_uppercase();
        if media.attachments > 0 {
            issues.push((engine::PlanTarget::Container, if en {
                format!("{container} cannot keep the source attachments ({}). Check MKV in Export.", media.attachments)
            } else {
                format!("{container} не сохраняет вложения источника ({} шт.). Проверьте вариант MKV в настройках экспорта.", media.attachments)
            }));
        }
    }
    issues
}

fn default_handler(value: &str) -> bool {
    matches!(value, "SoundHandler" | "VideoHandler" | "SubtitleHandler")
}

fn track_name_tag(key: &str) -> bool {
    matches!(key.to_ascii_lowercase().as_str(), "name" | "title" | "handler_name")
}

fn same_creation_time(expected: &str, actual: &str) -> bool {
    // FFprobe can expose the same timestamp from both the MOV header and the mdta tag.
    let parsed = |value: &str| value.trim().parse::<jiff::Timestamp>().ok();
    let Some(time) = expected.split(';').next().and_then(parsed) else { return false };
    [expected, actual].iter().all(|value| {
        value.split(';').all(|entry| parsed(entry) == Some(time))
    })
}

fn tags_match(expected: &BTreeMap<String, String>, actual: &BTreeMap<String, String>, track_names: bool) -> Result<(), String> {
    for (key, value) in expected {
        let key_lower = key.to_ascii_lowercase();
        if matches!(key_lower.as_str(), "encoder" | "major_brand" | "minor_version" | "compatible_brands"
            | "duration" | "bps" | "number_of_frames" | "number_of_bytes" | "vendor_id")
            || key_lower.starts_with("_statistics_")
            || (key_lower == "language" && value == "und")
            || (key_lower == "handler_name" && default_handler(value))
        {
            continue;
        }
        if !actual.iter().any(|(k, v)| {
            ((k.eq_ignore_ascii_case(key) || (track_names && track_name_tag(key) && track_name_tag(k)))
                && v == value)
                || (key_lower == "creation_time" && k.eq_ignore_ascii_case(key) && same_creation_time(value, v))
        }) {
            return Err(key.clone());
        }
    }
    Ok(())
}

pub(crate) fn verify(source: &Manifest, actual: &Manifest, en: bool) -> Result<(), String> {
    let msg = |en_text: String, ru_text: String| if en { en_text } else { ru_text };
    let expected_streams: Vec<_> = source.copied().collect();
    let actual_streams: Vec<_> = actual.copied().collect();
    if expected_streams.len() != actual_streams.len() {
        return Err(msg(format!("Expected {} source streams, found {}.", expected_streams.len(), actual_streams.len()),
            format!("Ожидалось потоков источника: {}, найдено: {}.", expected_streams.len(), actual_streams.len())));
    }
    for (a, b) in expected_streams.into_iter().zip(actual_streams) {
        let label = a.label();
        let change = source.changes.iter().find(|change| change.index == a.index);
        let expected_codec = change.map_or(a.codec_name.as_str(), |change| &change.to);
        if a.codec_type != b.codec_type || expected_codec != b.codec_name {
            return Err(msg(format!("Stream {label} changed codec or position."), format!("Поток {label} изменил кодек или положение.")));
        }
        if a.flags() != b.flags() {
            return Err(msg(format!("Stream {label} changed its disposition flags ({} → {}).", a.flags().join("+"), b.flags().join("+")),
                format!("У потока {label} изменились флаги ({} → {}).", a.flags().join("+"), b.flags().join("+"))));
        }
        let has_track_name = matches!(a.codec_type.as_str(), "audio" | "subtitle");
        if let Err(tag) = tags_match(&a.tags, &b.tags, has_track_name) {
            return Err(msg(format!("Stream {label} cannot keep the metadata field {tag}."), format!("Поток {label} не сохранил поле метаданных {tag}.")));
        }
        if a.codec_type == "attachment" && a.extradata_hash != b.extradata_hash {
            return Err(msg(format!("Attachment {label} changed."), format!("Вложение {label} изменилось.")));
        }
        if change.is_some() && a.channels.is_some() && a.channels != b.channels {
            return Err(msg(format!("Stream {label} changed its channel count."), format!("Поток {label} изменил число аудиоканалов.")));
        }
        // Subtitle start_time can describe the container start instead of the first subtitle packet.
        if a.codec_type != "subtitle" && a.codec_type != "attachment" && !a.is_picture() {
            if let Some(start) = a.start() {
                if !b.start().is_some_and(|end| ((start - source.video_start()) - (end - actual.video_start())).abs() <= 0.003) {
                    return Err(msg(format!("Stream {label} changed its start offset relative to video."), format!("Поток {label} изменил смещение относительно видео.")));
                }
            }
        }
    }
    if source.chapters.len() != actual.chapters.len() {
        return Err(msg("Source chapters could not be preserved.".into(), "Не удалось сохранить главы источника.".into()));
    }
    for (index, (a, b)) in source.chapters.iter().zip(&actual.chapters).enumerate() {
        let same_time = |x: &str, y: &str| match (seconds(Some(x)), seconds(Some(y))) {
            (Some(x), Some(y)) => ((x - source.video_start()) - (y - actual.video_start())).abs() <= 0.003,
            _ => false,
        };
        if !same_time(&a.start_time, &b.start_time) || !same_time(&a.end_time, &b.end_time)
            || tags_match(&a.tags, &b.tags, false).is_err()
        {
            return Err(msg(format!("Chapter #{} changed timing or metadata.", index + 1), format!("Глава №{} изменила время или метаданные.", index + 1)));
        }
    }
    if let Err(tag) = tags_match(&source.format.tags, &actual.format.tags, false) {
        return Err(msg(format!("The container cannot keep the metadata field {tag}."), format!("Контейнер не сохранил поле метаданных {tag}.")));
    }
    Ok(())
}

pub(crate) fn container_args(container: &str, source: Option<&Manifest>) -> Vec<String> {
    let muxer = if container == "mkv" { "matroska" } else { container };
    let mut args = vec!["-avoid_negative_ts".into(), "disabled".into(), "-f".into(), muxer.into()];
    if container != "mkv" {
        let has_extra_tags = source.is_some_and(|source| source.format.tags.keys().any(|key| {
            !matches!(key.to_ascii_lowercase().as_str(), "creation_time" | "encoder"
                | "major_brand" | "minor_version" | "compatible_brands")
        }));
        let flags = if has_extra_tags { "+faststart+use_metadata_tags" } else { "+faststart" };
        args.extend(["-movflags".into(), flags.into(), "-write_tmcd".into(), "0".into()]);
    }
    args
}

fn conversion(container: &str, stream: &Stream) -> Option<TrackConversion> {
    let target = match stream.codec_type.as_str() {
        "audio" if container == "mkv" => "flac",
        // A nonzero start in MOV/MP4 can expose AAC encoder priming. ALAC keeps the offset.
        "audio" if stream.start().is_some_and(|start| start.abs() > 0.003) => "alac",
        "audio" => "aac",
        "subtitle" if matches!(stream.codec_name.as_str(),
            "ass" | "ssa" | "subrip" | "srt" | "webvtt" | "mov_text" | "text" | "microdvd"
            | "sami" | "jacosub" | "mpl2" | "pjs" | "realtext" | "subviewer" | "subviewer1" | "vplayer")
            => if container == "mkv" { "subrip" } else { "mov_text" },
        _ => return None,
    };
    (target != stream.codec_name).then(|| TrackConversion {
        index: stream.index,
        kind: stream.codec_type.clone(),
        from: stream.codec_name.clone(),
        to: target.into(),
        name: stream.display_name().map(str::to_owned),
        language: stream.tag("language").map(str::to_owned),
    })
}

fn incompatible_stream<'a>(error: &str, source: &'a Manifest) -> Option<&'a Stream> {
    for line in error.lines() {
        if line.contains("Could not find tag for codec") && line.contains("not currently supported in container") {
            let (_, tail) = line.rsplit_once("in stream #")?;
            let index: usize = tail.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
            return source.copied().nth(index.checked_sub(1)?);
        }
        if let Some((codec, _)) = line.split_once(" only supported in ") {
            let codec = codec.split_whitespace().last()?;
            return source.copied().find(|stream| stream.codec_name == codec
                && !source.changes.iter().any(|change| change.index == stream.index));
        }
    }
    None
}

fn read_source(paths: &PortablePaths, render: &RenderSettings, media: &MediaInfo, en: bool) -> Result<Manifest, String> {
    let source = Manifest::read(&paths.ffprobe_exe(), Path::new(&media.path))?;
    if let Some(problem) = timeline_problem(render, media, source.has_timed_tracks(), en) {
        return Err(problem);
    }
    Ok(source)
}

fn probe_error(paths: &PortablePaths, render: &RenderSettings, media: &MediaInfo, source: &mut Manifest, error: &str, en: bool) -> String {
    let chosen = render.container.to_uppercase();
    let mut message = if en { format!("{chosen} cannot preserve this source: {error}") }
        else { format!("{chosen} не сохраняет этот источник: {error}") };
    source.changes.clear();
    for container in ["mkv", "mp4", "mov"].into_iter().filter(|c| *c != render.container) {
        let mut alternative = render.clone();
        alternative.container = container.into();
        if engine::video_container_supported(container, &render.encode.encoder)
            && plan_problems(&alternative, media, en).is_empty()
            && trial_mux(paths, &alternative, Path::new(&media.path), source, en).is_ok()
        {
            let container = container.to_uppercase();
            message.push_str(&if en { format!(" Choose {container} in Export.") }
                else { format!(" Выберите {container} в настройках экспорта.") });
            break;
        }
    }
    message
}

pub(crate) fn prepare(paths: &PortablePaths, render: &RenderSettings, media: &MediaInfo, en: bool) -> Result<PreparedTracks, String> {
    let original = Path::new(&media.path);
    let stamp = SourceStamp::read(original)?;
    let mut source = read_source(paths, render, media, en)?;
    while let Err(error) = trial_mux(paths, render, original, &source, en) {
        let next = incompatible_stream(&error, &source).and_then(|stream| conversion(&render.container, stream));
        match next {
            Some(change) if !source.changes.iter().any(|known| known.index == change.index) => source.changes.push(change),
            _ => return Err(probe_error(paths, render, media, &mut source, &error, en)),
        }
    }
    if SourceStamp::read(original)? != stamp {
        return Err(source_changed(en));
    }
    source.changes.sort_by_key(|change| change.index);
    Ok(PreparedTracks { stamp, container: render.container.clone(), encoder: render.encode.encoder.clone(),
        pixel_format: render.encode.pix_fmt.clone(), preset: render.encode.preset.clone(), changes: source.changes })
}

fn source_changed(en: bool) -> String {
    if en { "The source or export format changed. Add the job again from the wizard to review the tracks." }
    else { "Исходник или формат экспорта изменился. Добавьте задание из мастера, чтобы заново проверить дорожки." }.into()
}

pub(crate) fn preflight(paths: &PortablePaths, render: &RenderSettings, media: &MediaInfo, prepared: Option<&PreparedTracks>, en: bool) -> Result<Manifest, String> {
    let original = Path::new(&media.path);
    let stamp = SourceStamp::read(original)?;
    let mut source = read_source(paths, render, media, en)?;
    if let Some(approval) = prepared {
        if approval.stamp == stamp && approval.container == render.container {
            for change in &approval.changes {
                let expected = source.copied().find(|stream| stream.index == change.index)
                    .and_then(|stream| conversion(&render.container, stream));
                if expected.as_ref() != Some(change) {
                    return Err(source_changed(en));
                }
            }
            source.changes.clone_from(&approval.changes);
            if approval.matches_settings(render) {
                return Ok(source);
            }
        } else if !approval.changes.is_empty() {
            return Err(source_changed(en));
        }
    }
    if let Err(error) = trial_mux(paths, render, original, &source, en) {
        let requires_approval = incompatible_stream(&error, &source)
            .and_then(|stream| conversion(&render.container, stream)).is_some();
        let mut message = probe_error(paths, render, media, &mut source, &error, en);
        if requires_approval {
            message.push_str(if en { " Use the render wizard to approve track conversion." }
                else { " Подтвердите конвертацию дорожек в мастере рендера." });
        }
        return Err(message);
    }
    Ok(source)
}

fn trial_mux(paths: &PortablePaths, render: &RenderSettings, original: &Path, source: &Manifest, en: bool) -> Result<(), String> {
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); }
    }
    let scratch = Scratch(paths.temp.join(format!("mux-check-{}.{}", uuid::Uuid::new_v4(), render.container)));
    let clip = "color=size=320x240:rate=24:duration=0.084".to_owned();
    let mut args = vec!["-v".into(), "error".into(), "-nostdin".into(), "-copyts".into(),
        "-itsoffset".into(), format!("{:.9}", source.video_start()), "-f".into(), "lavfi".into(),
        "-i".into(), clip, "-i".into(), original.to_string_lossy().into_owned(), "-map".into(), "0:v:0".into()];
    source.add_maps(&mut args, 1, &render.container);
    args.extend(["-c".into(), "copy".into(), "-c:v:0".into(), render.encode.encoder.clone(),
        "-pix_fmt:v:0".into(), video_pix_fmt(render).into(), "-fps_mode:v:0".into(), "passthrough".into(),
        "-enc_time_base:v:0".into(), "1:1000000".into()]);
    source.add_conversions(&mut args);
    if render.encode.encoder == "dnxhd" {
        args.extend(["-profile:v:0".into(), engine::dnxhr_profile(&render.encode.pix_fmt).into()]);
    }
    args.extend(container_args(&render.container, Some(source)));
    let result = proc::std_command(&paths.ffmpeg_exe()).args(&args).arg(&scratch.0)
        .output().map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).trim().to_owned());
    }
    let trial = Manifest::read(&paths.ffprobe_exe(), &scratch.0)?;
    verify(source, &trial, en)
}

pub(crate) fn video_pix_fmt(r: &RenderSettings) -> &'static str {
    match (r.encode.encoder.as_str(), r.encode.pix_fmt.as_str()) {
        ("dnxhd" | "prores_ks", "yuv444p" | "yuv444p10") => "yuv444p10le",
        ("prores_ks", _) | ("dnxhd", "yuv420p10" | "yuv422p10") => "yuv422p10le",
        ("dnxhd", _) => "yuv422p",
        (_, "yuv444p10") => "yuv444p10le",
        (_, "yuv444p") => "yuv444p",
        (_, "yuv420p10") => "yuv420p10le",
        _ => "yuv420p",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mov_creation_time_compares_instants_and_rejects_conflicting_copies() {
        let date = "2026-11-19T12:22:23.000000Z";
        assert!(same_creation_time(date, &format!("{date};{date}")));
        assert!(same_creation_time(date, "2026-11-19T15:22:23+03:00"));
        assert!(!same_creation_time(date, &format!("{date};2026-11-19T12:22:24Z")));
        assert!(!same_creation_time(date, ""));
    }

    #[test]
    fn maps_only_the_processed_video_and_ordered_original_streams() {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "streams": [
                {"index": 0, "codec_type": "video"},
                {"index": 1, "codec_type": "audio"},
                {"index": 3, "codec_type": "subtitle", "disposition": {"forced": 1}},
                {"index": 4, "codec_type": "audio", "disposition": {"default": 1, "comment": 1}},
                {"index": 5, "codec_type": "attachment"}
            ],
        })).unwrap();
        let mut args = vec!["-map".into(), "0:v:0".into()];
        manifest.add_maps(&mut args, 1, "mkv");
        let mapping: Vec<_> = args.windows(2).filter(|pair| pair[0] == "-map").map(|pair| pair[1].as_str()).collect();
        assert_eq!(mapping, ["0:v:0", "1:1", "1:3", "1:4", "1:5"]);
        assert!(args.windows(2).any(|pair| pair == ["-disposition:1", "0"]));
        assert!(args.windows(2).any(|pair| pair == ["-disposition:2", "forced"]));
        assert!(args.windows(2).any(|pair| pair == ["-disposition:3", "comment+default"]));
        assert!(args.windows(2).any(|pair| pair == ["-map_chapters", "1"]));
    }

    #[test]
    fn mp4_track_name_and_handler_are_independent() {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({"streams":[
            {"index":0,"codec_type":"video"},
            {"index":1,"codec_type":"audio","tags":{"handler_name":"Studio","name":"Track 2"}}
        ]})).unwrap();
        for container in ["mp4","mov"] {
            let mut args = Vec::new();
            manifest.add_maps(&mut args,1,container);
            assert!(args.windows(2).any(|p| p == ["-metadata:s:1","title=Track 2"]));
            assert!(args.windows(2).any(|p| p == ["-metadata:s:1","handler_name=Studio"]));
        }
    }

    #[test]
    fn timeline_changes_only_block_timed_video_exports() {
        let mut settings = RenderSettings {
            trim_enabled: true, trim_start_sec: 1.0, ..Default::default()
        };
        let media = MediaInfo { chapters: 1, ..Default::default() };
        assert!(!plan_problems(&settings, &media, true).is_empty());
        assert!(plan_problems(&settings, &MediaInfo::default(), true).is_empty());
        settings.container = "seq_webp".into();
        assert!(plan_problems(&settings, &media, true).is_empty());
    }

    #[test]
    fn old_stream_controls_are_ignored_and_container_survives() {
        let settings: RenderSettings = serde_json::from_value(serde_json::json!({
            "container": "mp4", "encode": {"encoder": "libx264"},
            "streams": {"audio_mode": "none", "audio_codec": "aac", "subs_mode": "none",
                "hardsub": true, "auto_mux_external": true, "chapters": false},
            "episode_overrides": {"a": {"enabled": true, "audio_delay_ms": 200, "subs_delay_ms": 500}}
        })).unwrap();
        assert_eq!(settings.container, "mp4");
        assert_eq!(settings.encode.encoder, "libx264");
        let serialized = serde_json::to_value(settings).unwrap();
        assert!(serialized.get("streams").is_none());
        assert!(serialized["episode_overrides"]["a"].get("audio_delay_ms").is_none());
    }
}
