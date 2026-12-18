use replay_skin::Store;
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};
use tempfile::tempdir;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&vec![255; width as usize * height as usize * 4])
        .unwrap();
    writer.finish().unwrap();
    bytes
}

fn archive(path: &Path, entries: &[(&str, &[u8])]) {
    let mut writer = ZipWriter::new(fs::File::create(path).unwrap());
    for (name, bytes) in entries {
        writer
            .start_file(
                *name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn sound_assets_have_separate_storage() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("pack.osk");
    archive(
        &input,
        &[("Soft-HitClap.WAV", b"sample"), ("track.mp3", b"ignore")],
    );
    let store = Store::new(dir.path().join("store"));
    let skin = store.import_archive(&input).unwrap();
    let assets = store.load(&skin.id).unwrap().assets;
    assert_eq!(assets.len(), 1);
    let sample = assets["soft-hitclap.wav"].index;
    assert_eq!(store.sample(&skin.id, sample).unwrap(), b"sample");
    assert!(store.asset(&skin.id, sample).is_err());
}

#[test]
fn imports_zip32_and_recovers_metadata_and_textures_after_restart() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("pack.osk");
    let base = png(128, 128);
    let hd = png(256, 256);
    let ini = b"\xef\xbb\xbf[General]\nName: Studio // comment\nAuthor: Tester\nVersion: 2.7\nAnimationFramerate: 30\nCursorCentre: 0\n[Colours]\nCombo3: 7, 8, 9\nCombo1: 1, 2, 3\n[Fonts]\nHitCirclePrefix: Digits/My-Number\nHitCircleOverlap: -3";
    archive(
        &input,
        &[
            ("Package/Skin.INI", ini),
            ("Package/HitCircle.PNG", &base),
            ("Package/hitcircle@2x.png", &hd),
            ("Package/digits/my-number-0.png", &base),
            ("Package/hitcircleoverlay.png", b"invalid PNG"),
            ("Package/ignored.exe", b"not materialized"),
        ],
    );
    let root = temp.path().join("skins");
    let skin = Store::new(&root).import_archive(&input).unwrap();
    assert_eq!(
        (&*skin.name, &*skin.author, &*skin.version),
        ("Studio", "Tester", "2.7")
    );
    assert_eq!((skin.asset_count, skin.skipped_assets), (3, 1));
    let after_restart = Store::new(&root);
    assert_eq!(after_restart.list().unwrap()[0].id, skin.id);
    assert_eq!(after_restart.import_archive(&input).unwrap().id, skin.id);
    assert_eq!(after_restart.list().unwrap().len(), 1);
    let manifest = after_restart.load(&skin.id).unwrap();
    assert_eq!(manifest.settings.hit_circle_overlap, -3);
    assert_eq!(manifest.settings.hit_circle_prefix, "digits/my-number");
    assert_eq!(manifest.settings.combo_colours, [0x010203, 0x070809]);
    assert!(manifest.assets.contains_key("digits/my-number-0.png"));
    assert_eq!(manifest.settings.animation_fps, Some(30));
    assert!(!manifest.settings.cursor_centre);
    let selected = &manifest.assets["hitcircle@2x.png"];
    assert_eq!(selected.width, 256);
    assert_eq!(after_restart.asset(&skin.id, selected.index).unwrap(), hd);
    assert_eq!(fs::read_dir(root.join(&skin.id)).unwrap().count(), 4);
    after_restart.delete(&skin.id).unwrap();
    assert!(after_restart.list().unwrap().is_empty());
    assert!(input.exists());
}

#[test]
fn rejects_archive_traversal_and_case_folded_collisions() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("pack.osk");
    let texture = png(8, 8);
    let root = temp.path().join("library");
    let store = Store::new(&root);
    for invalid in [
        "../escape.exe",
        "C:\\escape.png",
        "/escape.png",
        "prefix/../../escape.png",
        "HITCIRCLE.PNG",
    ] {
        archive(&input, &[("hitcircle.png", &texture), (invalid, &texture)]);
        assert!(store.import_archive(&input).is_err(), "{invalid}");
        assert!(!root.exists());
    }
}

#[test]
fn rejects_corrupt_and_excessively_expanding_archives_without_installing() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("pack.osk");
    let store = Store::new(temp.path().join("library"));
    fs::write(&input, b"wrong zip data").unwrap();
    assert!(store.import_archive(&input).is_err());
    let expanding = vec![0; 9 * 1024 * 1024];
    archive(&input, &[("hitcircle.png", &expanding)]);
    assert!(fs::metadata(&input).unwrap().len() < 12_000);
    assert!(store.import_archive(&input).is_err());
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn archive_entry_count_is_bounded_before_parsing() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("pack.osk");
    let names = (0..4097)
        .map(|id| format!("dir/{id}.txt"))
        .collect::<Vec<_>>();
    let entries = names
        .iter()
        .map(|name| (name.as_str(), &[][..]))
        .collect::<Vec<_>>();
    archive(&input, &entries);
    let store = Store::new(temp.path().join("library"));
    assert!(store.import_archive(&input).unwrap_err().contains("ZIP64"));
}

#[test]
fn folder_ignores_executables_and_invalid_or_overdimension_pngs() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("My Skin");
    fs::create_dir(&input).unwrap();
    fs::write(input.join("hitcircle.png"), png(64, 64)).unwrap();
    fs::write(input.join("cursor.png"), png(2049, 1)).unwrap();
    fs::write(input.join("reversearrow.png"), b"broken png").unwrap();
    fs::write(input.join("unrelated.png"), png(64, 64)).unwrap();
    fs::write(input.join("setup.exe"), b"ignored").unwrap();
    let store = Store::new(temp.path().join("library"));
    let skin = store.import_folder(&input).unwrap();
    assert_eq!((skin.asset_count, skin.skipped_assets), (1, 2));
    assert_eq!(skin.name, "My Skin");
    assert_eq!(skin.version, "latest");
    let asset = &store.load(&skin.id).unwrap().assets["hitcircle.png"];
    let bytes = store.asset(&skin.id, asset.index).unwrap();
    assert!(png::Decoder::new(Cursor::new(bytes)).read_info().is_ok());
    assert!(store.asset("..", asset.index).is_err());
    assert!(store.asset(&skin.id, usize::MAX).is_err());
    assert!(store.asset(&skin.id, asset.index + 1).is_err());
}

#[test]
fn folder_utf16_and_invalid_prefix() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("skin");
    fs::create_dir(&input).unwrap();
    fs::write(input.join("default-0.png"), png(5, 5)).unwrap();
    let mut ini = vec![0xff, 0xfe];
    ini.extend(
        "[General]\r\nName: Имя\r\n[Fonts]\r\nHitCirclePrefix: ../elsewhere\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    fs::write(input.join("skin.ini"), ini).unwrap();
    let store = Store::new(temp.path().join("library"));
    let info = store.import_folder(&input).unwrap();
    assert_eq!((&*info.name, &*info.version), ("Имя", "1.0"));
    assert_eq!(
        store.load(&info.id).unwrap().settings.hit_circle_prefix,
        "default"
    );
}

#[cfg(unix)]
#[test]
fn ignores_links_from_selected_folder_and_rejects_archive_symlinks() {
    use std::os::unix::fs::symlink;
    let temp = tempdir().unwrap();
    let input = temp.path().join("skin");
    fs::create_dir(&input).unwrap();
    fs::write(input.join("hitcircle.png"), png(64, 64)).unwrap();
    let outside = temp.path().join("external.png");
    fs::write(&outside, png(16, 16)).unwrap();
    symlink(outside, input.join("cursor.png")).unwrap();
    let store = Store::new(temp.path().join("library"));
    let info = store.import_folder(&input).unwrap();
    assert_eq!(info.asset_count, 1);
    let input = temp.path().join("archive.osk");
    let mut writer = ZipWriter::new(fs::File::create(&input).unwrap());
    writer
        .add_symlink("cursor.png", "../outside", SimpleFileOptions::default())
        .unwrap();
    writer.finish().unwrap();
    assert!(store.import_archive(&input).unwrap_err().contains("ссылку"));
}

#[test]
#[ignore = "set OSU_SKIN_TEST_FOLDER to a local, user-owned legacy skin"]
fn imports_local_legacy_skin() {
    let input = std::env::var_os("OSU_SKIN_TEST_FOLDER").unwrap();
    let temp = tempdir().unwrap();
    let store = Store::new(temp.path().join("library"));
    let info = store.import_folder(Path::new(&input)).unwrap();
    let skin = store.load(&info.id).unwrap();
    assert!(
        skin.assets.contains_key("hitcircle.png") || skin.assets.contains_key("hitcircle@2x.png")
    );
    assert!(skin.assets.contains_key("cursor.png") || skin.assets.contains_key("cursor@2x.png"));
    println!(
        "{}: {} valid assets, {} damaged",
        info.name, info.asset_count, info.skipped_assets
    );
}

#[test]
fn hud_fonts_and_animated_judgements() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("hud.osk");
    let image = png(12, 24);
    archive(&input, &[
        ("skin.ini", b"[Fonts]\nScorePrefix: Fonts/Gold\nComboPrefix: Combo\nScoreOverlap: 1.5\nComboOverlap: -3"),
        ("fonts/gold-percent@2x.png", &image),
        ("fonts/gold-dot.png", &image),
        ("fonts/gold-7.png", &image),
        ("combo-x.png", &image),
        ("hit300-0@2x.png", &image),
        ("hit0.png", &image),
    ]);
    let store = Store::new(dir.path().join("store"));
    let skin = store
        .load(&store.import_archive(&input).unwrap().id)
        .unwrap();
    assert_eq!(skin.settings.score_overlap, 1.5);
    assert_eq!(skin.settings.combo_overlap, -3.);
    assert_eq!(skin.assets.len(), 6);
}

#[test]
fn silent_loops_and_layering_survive_skin_import() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("pack.osk");
    archive(
        &input,
        &[
            ("skin.ini", b"[General]\nLayeredHitSounds: 0"),
            ("normal-sliderslide.wav", b""),
            ("drum-sliderwhistle.ogg", b"silent"),
            ("soft-slidertick.wav", b""),
        ],
    );
    let store = Store::new(dir.path().join("store"));
    let skin = store.import_archive(&input).unwrap();
    let saved = store.load(&skin.id).unwrap();
    assert_eq!(saved.settings.layered_hit_sounds, Some(false));
    assert_eq!(saved.assets.len(), 3);
    for name in ["normal-sliderslide.wav", "soft-slidertick.wav"] {
        assert!(store
            .sample(&skin.id, saved.assets[name].index)
            .unwrap()
            .is_empty());
    }
}
