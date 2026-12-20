import { useI18n } from "../i18n";
import type { MediaInfo } from "../types";
import { OpticArt } from "./Optics";

type Conversion = { index: number; kind: string; from: string; to: string; name: string | null };

export function ExportTracks({ media, container, encoder, conversions }: {
  media?: MediaInfo;
  container: string;
  encoder?: string;
  conversions?: Conversion[];
}) {
  const { tr } = useI18n();
  const details = (media ? [
    ...media.audio.map((track) => ({ ...track, kind: "audio" })),
    ...media.subtitles.map((track) => ({ ...track, kind: "subtitle" })),
  ] : (conversions ?? []).map((track) => ({
    index: track.index, kind: track.kind, title: track.name, language: null, codec: track.from,
  }))).map((track) => {
    const change = conversions?.find((item) => item.index === track.index && item.kind === track.kind);
    const fallback = tr(track.kind === "audio" ? "Аудио" : "Субтитры", track.kind === "audio" ? "Audio" : "Subtitles");
    const label = change?.name || track.title || (track.language && track.language !== "und" ? `${fallback} · ${track.language}` : `${fallback} #${track.index}`);
    return {
      label, id: `${track.kind}:${track.index}`, kind: track.kind,
      codec: change ? `${change.from.toUpperCase()} → ${change.to.toUpperCase()}` : track.codec.toUpperCase(),
      state: change ? "convert" : conversions ? "copy" : "pending",
      status: change ? tr("Преобразование", "Conversion") : conversions ? tr("Копируется", "Copied") : tr("Будет проверено", "To be checked"),
    };
  });
  const tracks = [{ label: tr("Видео", "Video"), id: "video", codec: encoder ?? "",
    kind: "video", state: "video", status: tr("Рендер", "Render") }, ...details];
  const groupName = (kind: string) => kind === "video" ? tr("Видео", "Video") : kind === "audio" ? tr("Аудио", "Audio") : tr("Субтитры", "Subtitles");
  let height = 0;
  const rows = tracks.map((track, i) => {
    const heading = i === 0 || tracks[i - 1].kind !== track.kind;
    if (heading) height += 24;
    const centre = height + 26;
    height += 52;
    return { track, heading, centre };
  });
  const centre = height / 2;
  return <div className="optic-export" aria-label={tr("Дорожки результата", "Output tracks")}>
    <div className="optic-export-tracks">
      {rows.map(({ track, heading }) => <div key={track.id} className="optic-export-row">
        {heading && <h4>{groupName(track.kind)}</h4>}
        <div data-track-state={track.state} className="optic-track">
        <div><strong>{track.label}</strong>{track.codec && <small className="num">{track.codec}</small>}</div>
        <span className="tag">{track.status}</span>
        </div>
      </div>)}
    </div>
    <svg className="optic-track-lines" viewBox={`0 0 100 ${height}`} preserveAspectRatio="none" aria-hidden="true">
      {rows.map(({ track, centre: from }, i) => {
        const to = centre + (i - (tracks.length - 1) / 2) * Math.min(20, 84 / tracks.length);
        return <path key={track.id} data-track-state={track.state} d={`M0 ${from} C51 ${from} 49 ${to} 100 ${to}`} />;
      })}
    </svg>
    <div className="optic-format"><OpticArt name="container" /><strong className="num">{container.toUpperCase()}</strong></div>
  </div>;
}
