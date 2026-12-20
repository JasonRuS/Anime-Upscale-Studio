import { invoke } from "@tauri-apps/api/core";
import type { FilmstripThumb, MediaInfo } from "../types";

const timelines = new Map<string, { media: MediaInfo; frames: Promise<FilmstripThumb[]> }>();
const positions = new Map<string, number>();

export function loadFilmstrip(media: MediaInfo): Promise<FilmstripThumb[]> {
  const cached = timelines.get(media.path);
  if (cached?.media === media) {
    timelines.delete(media.path);
    timelines.set(media.path, cached);
    return cached.frames;
  }
  const frames = invoke<FilmstripThumb[]>("get_filmstrip", { mediaPath: media.path, durationMs: media.duration_ms, count: 8 });
  const entry = { media, frames };
  timelines.set(media.path, entry);
  if (timelines.size > 8) timelines.delete(timelines.keys().next().value!);
  void frames.then((result) => {
    if (!result.length && timelines.get(media.path) === entry) timelines.delete(media.path);
  }, () => {
    if (timelines.get(media.path) === entry) timelines.delete(media.path);
  });
  return frames;
}

export function savePreviewPosition(path: string, sec: number) {
  positions.delete(path);
  positions.set(path, sec);
  if (positions.size > 32) positions.delete(positions.keys().next().value!);
}

export function initialPreviewPosition(media: MediaInfo | null) {
  if (!media || media.is_image || !media.duration_ms) return 0;
  return Math.min(media.duration_ms / 1000, positions.get(media.path) ?? Math.min(10, Math.round(media.duration_ms * 0.00015)));
}

export function previewTimecode(sec: number) {
  const ms = Math.max(0, Math.round(sec * 1000));
  const pad = (value: number, width = 2) => String(value).padStart(width, "0");
  return `${pad(Math.floor(ms / 3600000))}:${pad(Math.floor(ms / 60000) % 60)}:${pad(Math.floor(ms / 1000) % 60)}.${pad(ms % 1000, 3)}`;
}
