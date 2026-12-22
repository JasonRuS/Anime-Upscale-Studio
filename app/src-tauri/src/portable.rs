//! Portable layout: everything lives next to the EXE in `data/`. If that
//! folder can't be written the app shows an explicit error and refuses to
//! run — it never silently falls back to AppData or any other location.

use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize)]
pub struct PortablePaths {
    pub root: PathBuf,
    pub data: PathBuf,
    pub components: PathBuf,
    pub engine: PathBuf,
    pub vsdrba: PathBuf,
    pub models: PathBuf,
    pub rife_models: PathBuf,
    pub runtime: PathBuf,
    pub cache: PathBuf,
    pub downloads: PathBuf,
    pub settings_dir: PathBuf,
    pub queue_dir: PathBuf,
    pub logs: PathBuf,
    pub previews: PathBuf,
    pub temp: PathBuf,
    pub webview: PathBuf,
    /// None when the layout is usable; otherwise a user-facing reason in Russian.
    pub error: Option<String>,
}

impl PortablePaths {
    pub fn lock_studio(&self) -> std::io::Result<fs::File> {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0)
            .open(self.data.join(".studio.lock"))
    }

    pub fn resolve() -> Self {
        let root = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        Self::resolve_at(root)
    }

    pub fn resolve_at(root: PathBuf) -> Self {
        let mut p = Self::from_root(root);
        p.error = p.prepare().err();
        p
    }

    fn from_root(root: PathBuf) -> Self {
        let data = root.join("data");
        let components = data.join("components");
        Self {
            engine: components.join("engine"),
            vsdrba: components.join("vsdrba"),
            components,
            models: data.join("models"),
            rife_models: data.join("models").join("rife"),
            runtime: data.join("runtime"),
            cache: data.join("cache"),
            downloads: data.join("downloads"),
            settings_dir: data.join("settings"),
            queue_dir: data.join("queue"),
            logs: data.join("logs"),
            previews: data.join("previews"),
            temp: data.join("temp"),
            webview: data.join("webview"),
            data,
            root,
            error: None,
        }
    }

    fn prepare(&self) -> Result<(), String> {
        let en = crate::settings::system_language() == "en";
        let dirs = [
            &self.components,
            &self.engine,
            &self.models,
            &self.rife_models,
            &self.runtime,
            &self.cache,
            &self.downloads,
            &self.settings_dir,
            &self.queue_dir,
            &self.logs,
            &self.previews,
            &self.temp,
            &self.webview,
        ];
        for d in dirs {
            fs::create_dir_all(d).map_err(|e| {
                if en {
                    format!(
                        "Portable data folder is not writable ({}): {e}. Move the AnimeUpscaleStudio folder to a user-writable drive or directory.",
                        d.display()
                    )
                } else {
                    format!(
                        "Папка портативных данных недоступна для записи ({}): {e}. Переместите папку AnimeUpscaleStudio на диск с правами записи.",
                        d.display()
                    )
                }
            })?;
        }
        let _ = fs::create_dir_all(self.models.join("custom"));
        for check_dir in [&self.data, &self.models, &self.rife_models, &self.webview] {
            let probe = check_dir.join(".write-test");
            fs::write(&probe, b"ok").map_err(|e| {
                if en {
                    format!(
                        "Folder {} is not writable: {e}. Move the application to a writable folder that does not require administrator privileges.",
                        check_dir.display()
                    )
                } else {
                    format!(
                        "Папка {} недоступна для записи: {e}. Переместите приложение в папку с правами записи (без прав администратора).",
                        check_dir.display()
                    )
                }
            })?;
            let _ = fs::remove_file(probe);
        }
        Ok(())
    }

    /// Clean leftover temporary/preview files from any unclean exit and prune expired logs.
    /// Preserves active `chunks_*` checkpoint directories in `temp` (up to 7 days)
    /// so interrupted `chunked_resume` movie jobs can resume cleanly on next launch.
    pub fn configured(&self) -> Self {
        self.with_effective_temp(&crate::settings::load(self).custom_temp_dir)
    }

    pub fn cleanup_startup(&self, keep_logs_days: u32) {
        let now = SystemTime::now();
        let chunk_ttl = Duration::from_secs(7 * 86_400);
        let temp = self.configured().temp;
        for dir in [&temp, &self.previews] {
            if let Ok(rd) = fs::read_dir(dir) {
                for e in rd.flatten() {
                    if e.file_name() == ".aus-owner" || !e.file_type().is_ok_and(|t| t.is_file() || t.is_dir()) { continue; }
                    let p = e.path();
                    if p.is_dir() {
                        let is_fresh_chunks = dir == &temp
                            && p.file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n.starts_with("chunks_"))
                            && e.metadata()
                                .ok()
                                .and_then(|m| m.modified().ok())
                                .and_then(|t| now.duration_since(t).ok())
                                .is_none_or(|age| age <= chunk_ttl);
                        if !is_fresh_chunks {
                            let _ = fs::remove_dir_all(&p);
                        }
                    } else {
                        let _ = fs::remove_file(&p);
                    }
                }
            }
        }
        // Only generated scene cache entries, never checkpoints or model engines.
        let scenes=self.cache.join("repeated-scenes");
        if scenes.symlink_metadata().is_ok_and(|m|m.file_type().is_dir()) {
            if let Ok(files)=fs::read_dir(scenes) {
                for entry in files.flatten() {
                    let p=entry.path();
                    if !p.file_stem().and_then(|s|s.to_str()).is_some_and(|s|
                        s.len()==64 && s.bytes().all(|b|b.is_ascii_hexdigit()))
                        || !matches!(p.extension().and_then(|s|s.to_str()),Some("mkv"|"sha256"))
                        || !entry.file_type().is_ok_and(|t|t.is_file()) {continue;}
                    if entry.metadata().and_then(|m|m.modified()).ok()
                        .and_then(|t|now.duration_since(t).ok()).is_some_and(|age|age.as_secs()>30*86400) {
                        let _=fs::remove_file(p);
                    }
                }
            }
        }
        if keep_logs_days > 0 {
            let max_age = Duration::from_secs(keep_logs_days as u64 * 86_400);
            let now = SystemTime::now();
            if let Ok(rd) = fs::read_dir(&self.logs) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.extension().and_then(|x| x.to_str()) == Some("log") {
                        if let Ok(meta) = e.metadata() {
                            if let Ok(modified) = meta.modified() {
                                if now.duration_since(modified).map(|age| age > max_age).unwrap_or(false) {
                                    let _ = fs::remove_file(&p);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn aji_exe(&self) -> PathBuf {
        self.engine.join("aji_encode.exe")
    }
    pub fn ffprobe_exe(&self) -> PathBuf {
        self.engine.join("ffprobe.exe")
    }
    pub fn ffmpeg_exe(&self) -> PathBuf {
        self.engine.join("ffmpeg.exe")
    }
    pub fn aji_runtime_json(&self) -> PathBuf {
        self.engine.join("aji-runtime.json")
    }
    /// One immutable snapshot per installation. Publish only after all copies succeed.
    pub fn backup_before_v2(&self) -> Result<(), String> {
        let target = self.data.join("backup-before-v2");
        if target.is_dir() {return Ok(());}
        let stage = self.data.join(format!(".backup-{}",uuid::Uuid::new_v4()));
        fs::create_dir(&stage).map_err(|e|e.to_string())?;
        for file in [self.settings_file(),self.profiles_file(),self.queue_file(),self.settings_dir.join("analytics.json")] {
            if file.try_exists().map_err(|e|e.to_string())? {
                let bytes=fs::read(&file).map_err(|e|e.to_string())?;
                atomic_write(&stage.join(file.file_name().unwrap()), &bytes)?;
            }
        }
        fs::rename(&stage,&target).map_err(|e|e.to_string())
    }

    pub fn settings_file(&self) -> PathBuf {
        self.settings_dir.join("settings.json")
    }
    pub fn profiles_file(&self) -> PathBuf {
        self.settings_dir.join("profiles.json")
    }
    pub fn queue_file(&self) -> PathBuf {
        self.queue_dir.join("queue.json")
    }
    pub fn pack_dir(&self, name: &str) -> PathBuf {
        self.runtime.join(name)
    }

    /// Resolves the active working temp directory: uses `custom_temp_dir` (e.g. a fast NVMe SSD)
    /// when non-empty and writable, otherwise falls back cleanly to portable `data/temp`.
    pub fn effective_temp(&self, custom_temp_dir: &str) -> PathBuf {
        let trimmed = custom_temp_dir.trim();
        if !trimmed.is_empty() {
            // Never enumerate the user's chosen directory for deletion. Only use
            // our own marked, per-installation child, never a pre-existing link.
            use sha2::{Digest, Sha256};
            let key = hex::encode(Sha256::digest(self.root.to_string_lossy().as_bytes()));
            let cand = PathBuf::from(trimmed).join(format!("AnimeUpscaleStudio-{}", &key[..16]));
            let marker = cand.join(".aus-owner");
            if fs::create_dir_all(trimmed).is_ok() && fs::create_dir(&cand).is_ok() {
                let _ = fs::write(&marker, &key);
            }
            if fs::symlink_metadata(&cand).is_ok_and(|m| m.is_dir() && !m.is_symlink())
                && fs::read_to_string(&marker).is_ok_and(|v| v == key) {
                let probe = cand.join(uuid::Uuid::new_v4().to_string());
                if fs::File::create_new(&probe).is_ok() {
                    let _ = fs::remove_file(probe);
                    return cand;
                }
            }
        }
        self.temp.clone()
    }

    /// Returns a clone of `PortablePaths` whose `temp` points to `effective_temp(custom_temp_dir)`.
    pub fn with_effective_temp(&self, custom_temp_dir: &str) -> Self {
        let mut out = self.clone();
        out.temp = self.effective_temp(custom_temp_dir);
        out
    }

    /// Bytes occupied by TensorRT compiled engines, previews, and temp files.
    pub fn cache_bytes(&self) -> u64 {
        let mut sum = dir_bytes(&self.cache) + dir_bytes(&self.previews) + dir_bytes(&self.configured().temp);
        for dir in [&self.models, &self.rife_models, &self.models.join("custom")] {
            if let Ok(rd) = fs::read_dir(dir) {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().to_lowercase();
                    if is_engine_cache_file(&name) {
                        sum += e.metadata().map(|m| m.len()).unwrap_or(0);
                    }
                }
            }
        }
        sum
    }

    /// Remove GPU-compiled TensorRT engines, previews, and leftover temp files.
    pub fn clear_caches(&self) -> Result<u64, String> {
        let mut freed = 0u64;
        for dir in [&self.cache, &self.previews, &self.configured().temp] {
            if let Ok(rd) = fs::read_dir(dir) {
                for e in rd.flatten() {
                    if e.file_name() == ".aus-owner" || !e.file_type().is_ok_and(|t| t.is_file() || t.is_dir()) { continue; }
                    let p = e.path();
                    if p.is_file() {
                        let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                        if fs::remove_file(&p).is_ok() {
                            freed += len;
                        }
                    } else if p.is_dir() {
                        let len = dir_bytes(&p);
                        if fs::remove_dir_all(&p).is_ok() {
                            freed += len;
                        }
                    }
                }
            }
        }
        for dir in [&self.models, &self.rife_models, &self.models.join("custom")] {
            if let Ok(rd) = fs::read_dir(dir) {
                for e in rd.flatten() {
                    let p = e.path();
                    let name = e.file_name().to_string_lossy().to_lowercase();
                    if p.is_file() && is_engine_cache_file(&name) {
                        let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                        if fs::remove_file(&p).is_ok() {
                            freed += len;
                        }
                    }
                }
            }
        }
        Ok(freed)
    }
}

// Warm only files belonging to this model. The inference runtime still owns
// compatibility checks and building the engine for this adapter.
pub(crate) fn warm_engine(models:&Path, file:&str) {
    use std::io::Read;
    let onnx=models.join(format!("{file}.onnx"));
    let Some(dir)=onnx.parent() else{return};
    let Some(stem)=onnx.file_stem().and_then(|s|s.to_str()) else{return};
    let mut list=Vec::new();
    if let Ok(entries)=std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|t|t.is_file()){continue}
            let name=entry.file_name().to_string_lossy().to_lowercase();
            if name.starts_with(&stem.to_lowercase())&&is_engine_cache_file(&name){
                list.push(entry.path());
            }
        }
    }
    list.sort_by_key(|p|std::cmp::Reverse(p.metadata().ok().and_then(|m|m.modified().ok())));
    list.push(onnx);
    let mut budget=128*1024*1024u64;
    for path in list {
        if let Ok(f)=std::fs::File::open(path) {
            let read=std::io::copy(&mut f.take(budget),&mut std::io::sink()).unwrap_or_default();
            budget=budget.saturating_sub(read);
            if budget==0{break}
        }
    }
}

fn is_engine_cache_file(name: &str) -> bool {
    name.ends_with(".engine")
        || name.ends_with(".rtxengine")
        || name.ends_with(".jitcache")
        || name.ends_with(".cache")
        || name.ends_with(".timing")
}

pub fn dir_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else {
                total += m.len();
            }
        }
    }
    total
}

/// Write `contents` atomically using a unique temp file in the same folder so
/// concurrent writes never collide on a shared `.tmp` path.
pub fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), String> {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let tmp = path.with_file_name(format!(".{fname}.{pid}.{seq}.tmp"));
    fs::write(&tmp, contents).map_err(|e| format!("Write {}: {e}", tmp.display()))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Rename {}: {e}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_preserves_first_version() {
        let root=std::env::temp_dir().join(format!("aus-backup-{}",uuid::Uuid::new_v4()));
        let paths=PortablePaths::resolve_at(root.clone());
        fs::write(paths.settings_file(),b"old").unwrap();
        paths.backup_before_v2().unwrap();
        fs::write(paths.settings_file(),b"new").unwrap();
        paths.backup_before_v2().unwrap();
        assert_eq!(fs::read(paths.data.join("backup-before-v2/settings.json")).unwrap(),b"old");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn studio_lock_excludes_another_window_for_the_same_folder() {
        let root = std::env::temp_dir().join(format!("aus-studio-lock-{}", uuid::Uuid::new_v4()));
        let paths = PortablePaths::resolve_at(root.clone());
        let lock = paths.lock_studio().unwrap();
        assert_eq!(paths.lock_studio().unwrap_err().raw_os_error(), Some(32));
        drop(lock);
        assert!(paths.lock_studio().is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_atomic_write_and_startup_cleanup() {
        let root = std::env::temp_dir().join(format!("aus-port-test-{}", uuid::Uuid::new_v4()));
        let paths = PortablePaths::resolve_at(root.clone());
        assert!(paths.error.is_none());

        let target = paths.settings_file();
        let mut handles = Vec::new();
        for i in 0..8 {
            let p = target.clone();
            handles.push(std::thread::spawn(move || {
                for k in 0..10 {
                    atomic_write(&p, format!("{{\"n\":{}}}", i * 100 + k).as_bytes()).unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert!(target.is_file());

        // Populate temp/previews and verify cleanup_startup removes them while keeping settings
        fs::write(paths.temp.join("orphan.aji.mkv"), b"123").unwrap();
        fs::write(paths.previews.join("orphan_live.jpg"), b"123").unwrap();
        fs::write(paths.logs.join("recent.log"), b"ok").unwrap();
        paths.cleanup_startup(30);
        assert!(!paths.temp.join("orphan.aji.mkv").exists());
        assert!(!paths.previews.join("orphan_live.jpg").exists());
        assert!(paths.logs.join("recent.log").is_file());
        assert!(target.is_file());

        let _ = fs::remove_dir_all(&root);
    }
}

#[test]
fn custom_temp_preserves_other_files() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let p=PortablePaths::resolve_at(dir.clone());
    let user=dir.join("shared");
    fs::create_dir_all(&user).unwrap();
    let mut cfg=crate::settings::AppSettings::default();
    cfg.custom_temp_dir=user.to_string_lossy().to_string();
    crate::settings::save(&p,&cfg).unwrap();
    fs::write(user.join("mine.mkv"),b"keep").unwrap();
    let own=p.configured().temp.join("probe.mkv");
    assert!(own.starts_with(&user));
    fs::write(&own,b"tmp").unwrap();
    p.cleanup_startup(7);
    assert!(!own.exists());
    fs::write(&own,b"tmp").unwrap();
    p.clear_caches().unwrap();
    assert!(!own.exists());
    assert_eq!(fs::read(user.join("mine.mkv")).unwrap(), b"keep");
    let _=fs::remove_dir_all(dir);
}
