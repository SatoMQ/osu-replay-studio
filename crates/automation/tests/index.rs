use replay_automation::{replay_hash, Kind, Store};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use tempfile::tempdir;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

fn map(audio: &str) -> Vec<u8> {
    format!("osu file format v14\n\n[General]\nAudioFilename: {audio}\n").into_bytes()
}

fn replay(content: &[u8]) -> (String, Vec<u8>) {
    let hash = format!("{:x}", md5::compute(content));
    let mut bytes = vec![0, 0, 0, 0, 0, 11, 32];
    bytes.extend(hash.as_bytes());
    (hash, bytes)
}

fn scan(store: &Store) {
    let scan = store.scan(|| false, |_| ()).expect("scan");
    store.commit(scan).expect("commit");
}

fn zip(path: &Path, contents: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    for (name, data) in contents {
        zip.start_file(
            *name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn metadata_lookup_reads_only_legacy_md5() {
    let (hash, bytes) = replay(b"beatmap");
    assert_eq!(replay_hash(&bytes), Ok(hash));
    assert!(replay_hash(&bytes[..38]).is_err());
    let mut wrong = bytes.clone();
    wrong[0] = 3;
    assert!(replay_hash(&wrong).is_err());
    wrong[0] = 0;
    wrong[6] = 0;
    assert!(replay_hash(&wrong).is_err());
}

#[test]
fn persistent_loose_links_validate_content_and_recover_after_move() {
    let tmp = tempdir().unwrap();
    let songs = tmp.path().join("Songs");
    let exports = tmp.path().join("Exports");
    let index = tmp.path().join("app").join("local.json");
    fs::create_dir_all(songs.join("track")).unwrap();
    fs::create_dir_all(&exports).unwrap();
    let song = songs.join("track");
    let beatmap = map("track.mp3");
    let (hash, bytes) = replay(&beatmap);
    fs::write(song.join("track.osu"), &beatmap).unwrap();
    fs::write(song.join("track.mp3"), b"original audio").unwrap();
    fs::write(song.join("soft-hitnormal2.wav"), b"map sample").unwrap();
    fs::write(exports.join("Run.OSR"), &bytes).unwrap();
    let store = Store::new(index.clone());
    store.add_root(&songs, Kind::Maps).unwrap();
    store.add_root(&exports, Kind::Replays).unwrap();
    assert!(store.map(&hash).is_err()); // Planning sources does not index them.
    scan(&store);

    let after_restart = Store::new(index);
    assert_eq!(after_restart.map(&hash), Ok(beatmap.clone()));
    assert_eq!(
        after_restart.audio(&hash, "track.mp3"),
        Ok(b"original audio".to_vec())
    );
    assert_eq!(
        after_restart.sample(&hash, "soft-hitnormal2.wav").unwrap(),
        b"map sample"
    );
    assert!(after_restart.sample(&hash, "../track/track.mp3").is_none());
    assert!(after_restart.sample(&hash, "track.osu").is_none());
    assert!(after_restart.audio(&hash, "custom.mp3").is_err());
    let rows = serde_json::to_value(after_restart.replays(0).unwrap()).unwrap();
    assert_eq!(rows[0]["map_indexed"], true);
    assert_eq!(
        after_restart.replay(rows[0]["id"].as_str().unwrap()),
        Ok(bytes)
    );
    fs::rename(song.clone(), songs.join("moved")).unwrap();
    assert!(after_restart.map(&hash).is_err());
    assert!(after_restart.audio(&hash, "track.mp3").is_err());
    scan(&after_restart);
    assert_eq!(
        after_restart.audio(&hash, "track.mp3"),
        Ok(b"original audio".to_vec())
    );
    fs::write(songs.join("moved/track.osu"), b"hash drift").unwrap();
    assert!(after_restart.map(&hash).is_err());
    assert!(after_restart.audio(&hash, "track.mp3").is_err());
}

#[test]
fn scan_preserves_links_for_temporarily_unavailable_roots() {
    let tmp = tempdir().unwrap();
    let songs = tmp.path().join("Songs");
    let detached = tmp.path().join("Detached");
    fs::create_dir(&songs).unwrap();
    let beatmap = map("track.mp3");
    let (hash, _) = replay(&beatmap);
    fs::write(songs.join("track.osu"), &beatmap).unwrap();
    fs::write(songs.join("track.mp3"), b"audio").unwrap();
    let store = Store::new(tmp.path().join("local.json"));
    store.add_root(&songs, Kind::Maps).unwrap();
    scan(&store);
    fs::rename(&songs, &detached).unwrap();
    scan(&store);
    assert!(store.map(&hash).is_err());
    fs::rename(&detached, &songs).unwrap();
    assert_eq!(store.map(&hash), Ok(beatmap));
    assert_eq!(store.audio(&hash, "track.mp3"), Ok(b"audio".to_vec()));
}

#[test]
fn osz_audio_resolves_in_memory_and_outer_hash_is_rechecked() {
    let tmp = tempdir().unwrap();
    let songs = tmp.path().join("Songs");
    fs::create_dir(&songs).unwrap();
    let index = tmp.path().join("local.json");
    let file = songs.join("bundle.osz");
    let beatmap = map("sound/track.ogg");
    let (hash, _) = replay(&beatmap);
    zip(
        &file,
        &[
            ("set/chart.osu", &beatmap),
            ("set/sound/track.ogg", b"archive audio"),
        ],
    );
    let store = Store::new(index);
    store.add_root(&songs, Kind::Maps).unwrap();
    scan(&store);
    assert_eq!(store.map(&hash), Ok(beatmap));
    assert_eq!(
        store.audio(&hash, "sound\\track.ogg"),
        Ok(b"archive audio".to_vec())
    );
    zip(
        &file,
        &[
            ("set/chart.osu", b"changed"),
            ("set/sound/track.ogg", b"different"),
        ],
    );
    assert!(store.audio(&hash, "sound/track.ogg").is_err());
    assert!(store.map(&hash).is_err());
}

#[test]
fn rejects_archive_traversal_and_oversized_map_payload() {
    let tmp = tempdir().unwrap();
    let songs = tmp.path().join("Songs");
    fs::create_dir(&songs).unwrap();
    let beatmap = map("track.mp3");
    let (hash, _) = replay(&beatmap);
    zip(
        &songs.join("dirty.osz"),
        &[("../unwanted", b"?"), ("chart.osu", &beatmap)],
    );
    zip(
        &songs.join("bomb.osz"),
        &[("chart.osu", &vec![b'a'; (4 << 20) + 1])],
    );
    let store = Store::new(tmp.path().join("local.json"));
    store.add_root(&songs, Kind::Maps).unwrap();
    let progress = store.commit(store.scan(|| false, |_| ()).unwrap()).unwrap();
    assert_eq!(progress.skipped, 2);
    assert!(store.map(&hash).is_err());
    assert!(!tmp.path().join("unwanted").exists());
}

#[test]
fn ignores_audio_parent_path_and_preserves_index_on_cancel() {
    let tmp = tempdir().unwrap();
    let songs = tmp.path().join("Songs");
    let set = songs.join("Set");
    fs::create_dir_all(&set).unwrap();
    fs::write(songs.join("track.mp3"), b"not this map's file").unwrap();
    let beatmap = map("../track.mp3");
    let (hash, _) = replay(&beatmap);
    fs::write(set.join("chart.osu"), &beatmap).unwrap();
    let store = Store::new(tmp.path().join("local.json"));
    store.add_root(&songs, Kind::Maps).unwrap();
    scan(&store);
    assert!(store.audio(&hash, "../track.mp3").is_err());
    assert!(store.scan(|| true, |_| ()).is_err());
    assert_eq!(store.map(&hash), Ok(beatmap));
}

#[cfg(unix)]
#[test]
fn rejects_audio_symlink_targeting_outside_root() {
    let tmp = tempdir().unwrap();
    let songs = tmp.path().join("Songs");
    fs::create_dir(&songs).unwrap();
    let beatmap = map("song.mp3");
    let (hash, _) = replay(&beatmap);
    fs::write(songs.join("chart.osu"), &beatmap).unwrap();
    let external = tmp.path().join("secret.mp3");
    fs::write(&external, b"private").unwrap();
    std::os::unix::fs::symlink(external, songs.join("song.mp3")).unwrap();
    let store = Store::new(tmp.path().join("local.json"));
    store.add_root(&songs, Kind::Maps).unwrap();
    scan(&store);
    assert!(store.audio(&hash, "song.mp3").is_err());
}
