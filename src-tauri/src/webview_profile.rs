//! WebView2 profiles are separate from SQLite and other application data.
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MARKER: &str = ".settings-migration-v1";

#[cfg(windows)]
fn legacy_guard(legacy: &Path) -> io::Result<Option<fs::File>> {
    use std::os::windows::fs::OpenOptionsExt;
    if !legacy.try_exists()? {
        return Ok(None);
    }
    // Hold LevelDB's existing LOCK without sharing for the full copy. This
    // prevents Chromium or another migrator opening the database concurrently.
    let mut path = legacy.to_path_buf();
    for component in ["", "Default", "Local Storage", "leveldb", "LOCK"] {
        if !component.is_empty() {
            path.push(component);
        }
        reject_link(&fs::symlink_metadata(&path)?)?;
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .map_err(|e| io::Error::new(e.kind(), format!("legacy Local Storage lock: {e}")))?;
    Ok(Some(file))
}

#[cfg(not(windows))]
fn legacy_guard(_: &Path) -> io::Result<Option<fs::File>> {
    Ok(None)
}

fn reject_link(metadata: &fs::Metadata) -> io::Result<()> {
    let is_link = metadata.file_type().is_symlink();
    #[cfg(windows)]
    let is_link = {
        use std::os::windows::fs::MetadataExt;
        is_link || metadata.file_attributes() & 0x400 != 0 // reparse point
    };
    if is_link {
        return Err(io::Error::other("Profile contains a link or reparse point"));
    }
    Ok(())
}

fn copy_tree(source: &Path, dest: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    reject_link(&metadata)?;
    if !metadata.is_dir() {
        return Err(io::Error::other("Expected settings directory"));
    }
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let metadata = fs::symlink_metadata(entry.path())?;
        reject_link(&metadata)?;
        // LOCK is held exclusively by this process and Chromium recreates it.
        if source.file_name().is_some_and(|n| n == "leveldb") && entry.file_name() == "LOCK" {
            continue;
        }
        if metadata.is_dir() {
            copy_tree(&entry.path(), &dest.join(entry.file_name()))?;
        } else if metadata.is_file() {
            fs::copy(entry.path(), dest.join(entry.file_name()))?;
        } else {
            return Err(io::Error::other("Unsupported settings file"));
        }
    }
    Ok(())
}

/// Publish a completed profile only after the settings copy succeeds. Unpublished
/// staging directories are never reused; a crash therefore cannot mark a partial
/// copy as migrated or overwrite an existing profile.
fn prepare(legacy: &Path, target: &Path, migrate: bool) -> io::Result<PathBuf> {
    if target.try_exists()? {
        if target.join(MARKER).is_file() {
            return Ok(target.to_path_buf());
        }
        return Err(io::Error::other("Profile exists without migration marker"));
    }
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("Invalid profile path"))?;
    fs::create_dir_all(parent)
        .map_err(|e| io::Error::new(e.kind(), format!("profile directory: {e}")))?;
    let _guard = if migrate { legacy_guard(legacy)? } else { None };
    // Re-check after acquiring the exclusive legacy lock.
    if target.try_exists()? {
        if target.join(MARKER).is_file() {
            return Ok(target.to_path_buf());
        }
        return Err(io::Error::other("Profile exists without migration marker"));
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let staging = parent.join(format!(".profile-staging-{}-{nonce}", std::process::id()));
    fs::create_dir(&staging)
        .map_err(|e| io::Error::new(e.kind(), format!("staging directory: {e}")))?;
    if migrate {
        let default = legacy.join("Default");
        if let Ok(metadata) = fs::symlink_metadata(&default) {
            reject_link(&metadata)?;
        }
        let settings = default.join("Local Storage");
        match fs::symlink_metadata(&settings) {
            Ok(_) => copy_tree(
                &settings,
                &staging
                    .join("EBWebView")
                    .join("Default")
                    .join("Local Storage"),
            )
            .map_err(|e| io::Error::new(e.kind(), format!("settings copy: {e}")))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    fs::write(staging.join(MARKER), b"WebView2 settings migration v1\n")
        .map_err(|e| io::Error::new(e.kind(), format!("migration marker: {e}")))?;
    fs::rename(&staging, target)
        .map_err(|e| io::Error::new(e.kind(), format!("profile publish: {e}")))?;
    Ok(target.to_path_buf())
}

#[cfg(windows)]
pub fn configure(app: &tauri::App) -> io::Result<PathBuf> {
    use tauri::Manager;
    let legacy_root = app.path().app_local_data_dir().map_err(io::Error::other)?;
    let legacy = legacy_root.join("EBWebView");
    #[cfg(feature = "e2e-tests")]
    if let Some(data) = std::env::var_os("REPLAY_STUDIO_E2E_DATA") {
        let data = PathBuf::from(data);
        if !data.is_absolute() {
            return Err(io::Error::other("E2E data path must be absolute"));
        }
        return prepare(&legacy, &data.join("webview-profile"), false);
    }
    let parent = legacy_root
        .parent()
        .ok_or_else(|| io::Error::other("Invalid application data path"))?;
    let flavor = if cfg!(debug_assertions) {
        "dev"
    } else {
        "production"
    };
    prepare(
        &legacy,
        &parent
            .join(format!("{}-webview-v1", app.config().identifier))
            .join(flavor),
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn root() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "osu-profile-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }
    #[test]
    fn copies_once_preserves_legacy_and_ignores_staging() {
        let root = root();
        let legacy = root.join("old");
        let src = legacy.join("Default/Local Storage/leveldb");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("data"), b"original").unwrap();
        fs::write(src.join("LOCK"), b"").unwrap();
        let target = root.join("profiles/dev");
        fs::create_dir_all(root.join("profiles/.profile-staging-interrupted")).unwrap();
        prepare(&legacy, &target, true).unwrap();
        fs::write(src.join("data"), b"changed").unwrap();
        prepare(&legacy, &target, true).unwrap();
        assert_eq!(
            fs::read(target.join("EBWebView/Default/Local Storage/leveldb/data")).unwrap(),
            b"original"
        );
        assert_eq!(fs::read(src.join("data")).unwrap(), b"changed");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn refuses_existing_unmarked_destination() {
        let root = root();
        let target = root.join("dev");
        fs::create_dir(&target).unwrap();
        assert!(prepare(&root.join("old"), &target, true).is_err());
        assert!(!target.join(MARKER).exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn failed_copy_does_not_publish_and_retry_succeeds() {
        let root = root();
        let legacy = root.join("old");
        let default = legacy.join("Default");
        fs::create_dir_all(&default).unwrap();
        let settings = default.join("Local Storage");
        fs::write(&settings, b"not a directory").unwrap();
        let target = root.join("dev");
        assert!(prepare(&legacy, &target, true).is_err());
        assert!(!target.exists());
        assert_eq!(fs::read(&settings).unwrap(), b"not a directory");
        fs::remove_file(&settings).unwrap();
        fs::create_dir(&settings).unwrap();
        fs::create_dir(settings.join("leveldb")).unwrap();
        fs::write(settings.join("leveldb/LOCK"), b"").unwrap();
        fs::write(settings.join("data"), b"kept").unwrap();
        prepare(&legacy, &target, true).unwrap();
        assert_eq!(
            fs::read(target.join("EBWebView/Default/Local Storage/data")).unwrap(),
            b"kept"
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn e2e_never_copies_legacy_settings() {
        let root = root();
        let src = root.join("old/Default/Local Storage");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("secret"), b"x").unwrap();
        let target = root.join("e2e");
        prepare(&root.join("old"), &target, false).unwrap();
        assert!(!target.join("EBWebView").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[ignore = "manual isolated profile verification"]
    fn migrate_isolated_fixture() {
        let source = PathBuf::from(std::env::var_os("PROFILE_TEST_SOURCE").expect("source"));
        let target = PathBuf::from(std::env::var_os("PROFILE_TEST_TARGET").expect("target"));
        assert!(
            source.is_absolute()
                && target.is_absolute()
                && source != target
                && !target.starts_with(&source)
                && !source.starts_with(&target)
        );
        assert!(!target.exists());
        prepare(&source, &target, true).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn refuses_locked_legacy_without_publishing() {
        let root = root();
        let legacy = root.join("old");
        fs::create_dir_all(legacy.join("Default/Local Storage/leveldb")).unwrap();
        fs::write(legacy.join("Default/Local Storage/leveldb/LOCK"), b"").unwrap();
        let guard = legacy_guard(&legacy).unwrap();
        let target = root.join("dev");
        assert!(prepare(&legacy, &target, true).is_err());
        assert!(!target.exists());
        drop(guard);
        prepare(&legacy, &target, true).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
