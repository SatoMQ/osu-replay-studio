//! Bounded legacy osu! skin import. Archive paths are never used as filesystem paths.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{BufReader, Cursor, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use zip::ZipArchive;

const MAX_ARCHIVE: u64 = 128 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 4096;
const MAX_CENTRAL_DIRECTORY: u64 = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 384;
const MAX_PNG: u64 = 8 * 1024 * 1024;
const MAX_INI: u64 = 128 * 1024;
const MAX_MANIFEST: u64 = 512 * 1024;
const MAX_ARCHIVE_UNPACKED: u64 = 384 * 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PIXELS: u64 = 12 * 1024 * 1024;
const MAX_SIDE: u32 = 2048;

const TEXTURES: &[(&str, bool)] = &[
    ("hit0", true),
    ("hit50", true),
    ("hit100", true),
    ("hit300", true),
    ("hitcircle", false),
    ("hitcircleoverlay", true),
    ("approachcircle", false),
    ("cursor", false),
    ("cursormiddle", false),
    ("cursortrail", false),
    ("sliderstartcircle", false),
    ("sliderstartcircleoverlay", true),
    ("sliderendcircle", false),
    ("sliderendcircleoverlay", true),
    ("sliderb", true),
    ("sliderfollowcircle", true),
    ("reversearrow", false),
    ("sliderscorepoint", false),
    ("followpoint", true),
    ("spinner-circle", false),
    ("spinner-approachcircle", false),
    ("spinner-background", false),
    ("spinner-bottom", false),
    ("spinner-top", false),
    ("spinner-middle", false),
    ("spinner-middle2", false),
    ("spinner-glow", false),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinSettings {
    #[serde(default)]
    pub score_prefix: String,
    #[serde(default)]
    pub combo_prefix: String,
    #[serde(default)]
    pub score_overlap: f32,
    #[serde(default)]
    pub combo_overlap: f32,
    pub hit_circle_prefix: String,
    pub hit_circle_overlap: i16,
    pub combo_colours: Vec<u32>,
    pub animation_fps: Option<u8>,
    pub hit_circle_overlay_above_number: bool,
    pub cursor_centre: bool,
    #[serde(default)]
    pub layered_hit_sounds: Option<bool>,
    pub cursor_rotate: bool,
    pub cursor_trail_rotate: bool,
    pub slider_ball_flip: bool,
    pub allow_slider_ball_tint: bool,
    pub slider_track_override: Option<u32>,
    pub slider_border: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinInfo {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub asset_count: usize,
    pub skipped_assets: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
    /// Index into validated, app-owned PNG blobs; never an archive path.
    pub index: usize,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skin {
    pub info: SkinInfo,
    pub settings: SkinSettings,
    /// Keys look like `hitcircle@2x.png` or `digits/my-font-0.png`.
    pub assets: BTreeMap<String, Asset>,
}

fn fail(message: &str) -> String {
    message.into()
}
fn io_error(_: std::io::Error) -> String {
    fail("Не удалось прочитать или сохранить файлы скина.")
}
fn bounded(input: impl Read, max: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    input
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > max {
        return Err(fail("Файл скина превышает допустимый размер."));
    }
    Ok(bytes)
}

fn logical_name(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    if path.len() > 512 || path.chars().any(|c| c.is_control() || c == ':') {
        return None;
    }
    let parts: Vec<_> = path.split('/').filter(|part| *part != ".").collect();
    if parts.is_empty() || parts.iter().any(|part| part.is_empty() || *part == "..") {
        return None;
    }
    Some(parts.join("/").to_lowercase())
}

fn prefix(value: &str) -> Option<String> {
    let value = logical_name(value)?;
    if value.len() > 192 {
        None
    } else {
        Some(value)
    }
}

fn sound(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    let stem = stem.split_once('-').map_or(stem, |(_, s)| s);
    !name.contains('/')
        && matches!(ext, "wav" | "ogg" | "mp3")
        && matches!(
            stem,
            "hitnormal"
                | "hitwhistle"
                | "hitfinish"
                | "hitclap"
                | "slidertick"
                | "sliderslide"
                | "sliderwhistle"
                | "spinnerbonus"
        )
}

fn asset_candidate(name: &str, prefixes: &[&str]) -> bool {
    if sound(name) {
        return true;
    }
    let Some(stem) = name.strip_suffix(".png") else {
        return false;
    };
    let stem = stem.strip_suffix("@2x").unwrap_or(stem);
    if let Some((base, digit)) = stem.rsplit_once('-') {
        if (prefixes.contains(&base) || matches!(base, "default" | "score"))
            && ((digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit())
                || matches!(digit, "dot" | "comma" | "percent" | "x"))
        {
            return true;
        }
    }
    TEXTURES.iter().any(|(base, animated)| {
        if stem == *base {
            return true;
        }
        if !animated {
            return false;
        }
        let Some(frame) = stem.strip_prefix(base) else {
            return false;
        };
        let frame = if *base == "sliderb" {
            frame.strip_prefix('-').unwrap_or(frame)
        } else if let Some(frame) = frame.strip_prefix('-') {
            frame
        } else {
            return false;
        };
        frame.parse::<u8>().is_ok_and(|f| f < 48)
            && frame.len() <= 2
            && frame.as_bytes().iter().all(u8::is_ascii_digit)
    })
}

fn colour(value: &str) -> Option<u32> {
    let mut parts = value.split(',');
    let mut next = || parts.next()?.trim().parse::<u8>().ok().map(u32::from);
    Some(next()? << 16 | next()? << 8 | next()?)
}

fn clean_metadata(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn parse_ini(bytes: Option<&[u8]>, fallback_name: &str) -> (SkinInfo, SkinSettings) {
    let decoded = match bytes {
        Some(bytes) if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) => {
            let little_endian = bytes[0] == 0xFF;
            String::from_utf16_lossy(
                &bytes[2..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&p| {
                        if little_endian {
                            u16::from_le_bytes(p)
                        } else {
                            u16::from_be_bytes(p)
                        }
                    })
                    .collect::<Vec<_>>(),
            )
        }
        Some(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        None => String::new(),
    };
    let mut section = String::new();
    let mut fields = BTreeMap::new();
    for line in decoded.trim_start_matches('\u{feff}').lines() {
        let line = line.split_once("//").map_or(line, |(left, _)| left).trim();
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            section = name.to_ascii_lowercase();
        } else if let Some((key, value)) = line.split_once(':') {
            fields.insert(
                (section.clone(), key.trim().to_ascii_lowercase()),
                value.trim(),
            );
        }
    }
    let field =
        |section: &str, key: &str| fields.get(&(section.to_owned(), key.to_owned())).copied();
    let general = |key| field("general", key);
    let flag = |key, default| match general(key) {
        Some("0") => false,
        Some("1") => true,
        _ => default,
    };
    let metadata = |key, fallback: &str| {
        general(key)
            .map(clean_metadata)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| clean_metadata(fallback))
    };
    let info = SkinInfo {
        id: String::new(),
        name: metadata("name", fallback_name),
        author: metadata("author", ""),
        version: metadata("version", if bytes.is_some() { "1.0" } else { "latest" }),
        asset_count: 0,
        skipped_assets: 0,
    };
    let overlap = |key| {
        field("fonts", key)
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or_default()
            .clamp(-64., 96.)
    };
    let settings = SkinSettings {
        score_prefix: field("fonts", "scoreprefix")
            .and_then(prefix)
            .unwrap_or_else(|| "score".into()),
        combo_prefix: field("fonts", "comboprefix")
            .and_then(prefix)
            .unwrap_or_else(|| "score".into()),
        score_overlap: overlap("scoreoverlap"),
        combo_overlap: overlap("combooverlap"),
        hit_circle_prefix: field("fonts", "hitcircleprefix")
            .and_then(prefix)
            .unwrap_or_else(|| "default".into()),
        hit_circle_overlap: field("fonts", "hitcircleoverlap")
            .and_then(|s| s.parse::<i16>().ok())
            .unwrap_or(-2)
            .clamp(-64, 96),
        combo_colours: (1..=8)
            .filter_map(|n| field("colours", &format!("combo{n}")).and_then(colour))
            .collect(),
        animation_fps: general("animationframerate")
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|&n| (1..=120).contains(&n)),
        hit_circle_overlay_above_number: flag("hitcircleoverlayabovenumber", true),
        cursor_centre: flag("cursorcentre", true),
        layered_hit_sounds: general("layeredhitsounds").map(|_| flag("layeredhitsounds", true)),
        cursor_rotate: flag("cursorrotate", true),
        cursor_trail_rotate: flag("cursortrailrotate", true),
        slider_ball_flip: flag("sliderballflip", true),
        allow_slider_ball_tint: flag("allowsliderballtint", false),
        slider_track_override: field("colours", "slidertrackoverride").and_then(colour),
        slider_border: field("colours", "sliderborder").and_then(colour),
    };
    (info, settings)
}

/// Decode once with an allocation budget, then hand only validated static PNGs to the webview.
fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: 48 * 1024 * 1024,
        },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let info = decoder.read_header_info().ok()?;
    let (width, height) = (info.width, info.height);
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return None;
    }
    let mut reader = decoder.read_info().ok()?;
    if reader.info().animation_control.is_some() {
        return None;
    }
    let mut output = vec![0; reader.output_buffer_size()?];
    reader.next_frame(&mut output).ok()?;
    reader.finish().ok()?;
    Some((width, height))
}

#[derive(Default)]
struct Candidates {
    files: BTreeMap<String, (Vec<u8>, u32, u32)>,
    bytes: u64,
    pixels: u64,
    skipped: usize,
}
impl Candidates {
    fn add(&mut self, name: String, data: Vec<u8>) -> Result<(), String> {
        if self.files.len() >= MAX_ENTRIES {
            return Err(fail("Слишком много поддерживаемых текстур."));
        }
        self.bytes += data.len() as u64;
        if self.bytes > MAX_ASSET_BYTES {
            return Err(fail("Суммарный размер текстур превышает лимит."));
        }
        let Some((width, height)) = (if sound(&name) {
            Some((0, 0))
        } else {
            png_dimensions(&data)
        }) else {
            self.skipped += 1;
            return Ok(());
        };
        self.pixels += u64::from(width) * u64::from(height);
        if self.pixels > MAX_PIXELS {
            return Err(fail("Суммарное разрешение текстур превышает лимит."));
        }
        if self.files.insert(name, (data, width, height)).is_some() {
            return Err(fail("Скин содержит повторяющиеся имена текстур."));
        }
        Ok(())
    }
}

fn ordinary(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // A junction or other reparse point is not necessarily a Rust symlink.
        meta.file_attributes() & 0x400 == 0
    }
    #[cfg(not(windows))]
    true
}

fn plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && ordinary(&meta))
}

fn plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && ordinary(&meta))
}

fn file_guard(path: &Path) -> Result<File, String> {
    if !plain_file(path) {
        return Err(fail("Ожидался обычный файл скина без файловой ссылки."));
    }
    File::open(path).map_err(io_error)
}

fn archive_preflight(file: &mut File) -> Result<(usize, u64), String> {
    let len = file.metadata().map_err(io_error)?.len();
    if !(22..=MAX_ARCHIVE).contains(&len) {
        return Err(fail("Недопустимый размер OSK-архива."));
    }
    let tail_len = len.min(65_535 + 22) as usize;
    file.seek(SeekFrom::End(-(tail_len as i64)))
        .map_err(io_error)?;
    let mut tail = vec![0; tail_len];
    file.read_exact(&mut tail).map_err(io_error)?;
    let invalid = || fail("Повреждённый или неподдерживаемый OSK-архив (обычный ZIP без ZIP64).");
    let eocd = (0..=tail_len - 22)
        .rev()
        .find(|&i| {
            let comment = u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize;
            tail[i..].starts_with(b"PK\x05\x06") && i + 22 + comment == tail_len
        })
        .ok_or_else(invalid)?;
    let record = &tail[eocd..eocd + 22];
    let entries = u16::from_le_bytes([record[10], record[11]]) as usize;
    let central_size = u64::from(u32::from_le_bytes(
        record[12..16].try_into().map_err(|_| invalid())?,
    ));
    let central_offset = u64::from(u32::from_le_bytes(
        record[16..20].try_into().map_err(|_| invalid())?,
    ));
    if record[4..8] != [0; 4]
        || record[8..10] != record[10..12]
        || entries == 0
        || entries > MAX_ARCHIVE_ENTRIES
        || central_size > MAX_CENTRAL_DIRECTORY
        || central_offset + central_size != len - tail_len as u64 + eocd as u64
    {
        return Err(invalid());
    }
    // Check even if an archive comment pushed the EOCD to the start of the tail buffer.
    let eocd_offset = len - tail_len as u64 + eocd as u64;
    if eocd_offset >= 20 {
        file.seek(SeekFrom::Start(eocd_offset - 20))
            .map_err(io_error)?;
        let mut signature = [0; 4];
        file.read_exact(&mut signature).map_err(io_error)?;
        if signature == *b"PK\x06\x07" {
            return Err(invalid());
        }
    }
    file.seek(SeekFrom::Start(0)).map_err(io_error)?;
    Ok((entries, central_offset))
}

fn unpack_archive(path: &Path) -> Result<(SkinInfo, SkinSettings, Candidates), String> {
    let mut file = file_guard(path)?;
    let (entry_count, central_offset) = archive_preflight(&mut file)?;
    let config = zip::read::Config {
        archive_offset: zip::read::ArchiveOffset::Known(0),
    };
    let mut archive = ZipArchive::with_config(config, BufReader::new(file))
        .map_err(|_| fail("Не удалось прочитать OSK-архив."))?;
    if archive.len() != entry_count
        || archive.central_directory_start() != central_offset
        || archive.has_duplicate_names()
    {
        return Err(fail("Каталог OSK-архива противоречив или содержит дубли."));
    }
    let mut entries = BTreeMap::new();
    let mut total_size = 0u64;
    let mut all_names = BTreeSet::new();
    for index in 0..entry_count {
        let entry = archive
            .by_index_raw(index)
            .map_err(|_| fail("Повреждённая запись OSK-архива."))?;
        let raw_name = entry
            .name()
            .map_err(|_| fail("Некорректное имя файла OSK."))?;
        let name = logical_name(raw_name.trim_end_matches(['/', '\\']))
            .ok_or_else(|| fail("У OSK-архива небезопасный путь."))?;
        if entry.is_symlink() || entry.encrypted() || !all_names.insert(name.clone()) {
            return Err(fail(
                "OSK-архив содержит ссылку, зашифрованную запись или дубликат.",
            ));
        }
        if entry.is_dir() {
            continue;
        }
        total_size = total_size
            .checked_add(entry.size())
            .ok_or_else(|| fail("OSK-архив слишком велик."))?;
        if total_size > MAX_ARCHIVE_UNPACKED {
            return Err(fail("OSK-архив слишком велик после распаковки."));
        }
        entries.insert(name, (index, entry.size()));
    }
    let nested: Vec<_> = entries
        .keys()
        .filter_map(|name| name.strip_suffix("/skin.ini"))
        .collect();
    let root = if entries.contains_key("skin.ini")
        || entries.keys().any(|name| asset_candidate(name, &[]))
    {
        String::new()
    } else if nested.len() == 1 {
        format!("{}/", nested[0])
    } else {
        String::new()
    };
    let read = |archive: &mut ZipArchive<BufReader<File>>, index, max| {
        let entry = archive
            .by_index(index)
            .map_err(|_| fail("Формат сжатия текстуры не поддерживается."))?;
        bounded(entry, max)
    };
    let ini = entries
        .get(&format!("{root}skin.ini"))
        .and_then(|&(index, size)| {
            if size > MAX_INI {
                None
            } else {
                read(&mut archive, index, size).ok()
            }
        });
    let (info, settings) = parse_ini(
        ini.as_deref(),
        path.file_stem().and_then(|s| s.to_str()).unwrap_or("Скин"),
    );
    let mut textures = Candidates::default();
    let mut nominated_bytes = 0u64;
    let mut nominated_count = 0;
    for (name, (index, size)) in entries {
        let Some(name) = name.strip_prefix(&root) else {
            continue;
        };
        if !asset_candidate(
            name,
            &[
                &settings.hit_circle_prefix,
                &settings.score_prefix,
                &settings.combo_prefix,
            ],
        ) {
            continue;
        }
        if size > MAX_PNG {
            return Err(fail("OSK-архив содержит слишком большой файл текстуры."));
        }
        nominated_bytes += size;
        nominated_count += 1;
        if nominated_bytes > MAX_ASSET_BYTES || nominated_count > MAX_ENTRIES {
            return Err(fail(
                "Архив содержит слишком много данных поддерживаемых текстур.",
            ));
        }
        match read(&mut archive, index, size) {
            Ok(bytes) => textures.add(name.into(), bytes)?,
            Err(_) => textures.skipped += 1,
        }
    }
    Ok((info, settings, textures))
}

fn folder_files(
    dir: &Path,
    depth: usize,
    relative: &str,
    visited: &mut usize,
    entries: &mut BTreeMap<String, PathBuf>,
) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        *visited += 1;
        if *visited > MAX_ARCHIVE_ENTRIES {
            return Err(fail("Слишком много файлов в папке скина."));
        }
        let component = entry.file_name();
        let Some(component) = component.to_str() else {
            continue;
        };
        let Some(name) = logical_name(&format!("{relative}{component}")) else {
            continue;
        };
        let path = entry.path();
        if plain_dir(&path) && depth < 4 {
            folder_files(&path, depth + 1, &format!("{name}/"), visited, entries)?;
        } else if plain_file(&path) && entries.insert(name, path).is_some() {
            return Err(fail("В папке скина есть дублирующиеся имена файлов."));
        }
    }
    Ok(())
}

pub struct Store {
    root: PathBuf,
}
impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn import_archive(&self, path: &Path) -> Result<SkinInfo, String> {
        let (info, settings, textures) = unpack_archive(path)?;
        self.save(info, settings, textures)
    }

    pub fn import_folder(&self, path: &Path) -> Result<SkinInfo, String> {
        if !plain_dir(path) {
            return Err(fail("Требуется папка скина без файловой ссылки."));
        }
        let mut files = BTreeMap::new();
        folder_files(path, 0, "", &mut 0, &mut files)?;
        let ini = files
            .get("skin.ini")
            .and_then(|p| bounded(file_guard(p).ok()?, MAX_INI).ok());
        let (info, settings) = parse_ini(
            ini.as_deref(),
            path.file_name().and_then(|s| s.to_str()).unwrap_or("Скин"),
        );
        let mut textures = Candidates::default();
        for (name, path) in files {
            if asset_candidate(
                &name,
                &[
                    &settings.hit_circle_prefix,
                    &settings.score_prefix,
                    &settings.combo_prefix,
                ],
            ) {
                textures.add(name, bounded(file_guard(&path)?, MAX_PNG)?)?;
            }
        }
        self.save(info, settings, textures)
    }

    fn save(
        &self,
        mut info: SkinInfo,
        settings: SkinSettings,
        textures: Candidates,
    ) -> Result<SkinInfo, String> {
        if textures.files.is_empty() {
            return Err(fail(
                "Не найдено ни одной поддерживаемой PNG-текстуры osu!standard.",
            ));
        }
        fs::create_dir_all(&self.root).map_err(io_error)?;
        if !plain_dir(&self.root) {
            return Err(fail("Хранилище скинов недоступно."));
        }
        let staging = tempfile::Builder::new()
            .prefix(".import-")
            .tempdir_in(&self.root)
            .map_err(io_error)?;
        info.asset_count = textures.files.len();
        info.skipped_assets = textures.skipped;
        let mut digest = Sha256::new();
        digest.update(
            serde_json::to_vec(&(&info, &settings))
                .map_err(|_| fail("Не удалось описать скин."))?,
        );
        let mut assets = BTreeMap::new();
        for (index, (name, (bytes, width, height))) in textures.files.into_iter().enumerate() {
            digest.update((name.len() as u64).to_le_bytes());
            digest.update(name.as_bytes());
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(&bytes);
            let ext = if sound(&name) { "audio" } else { "png" };
            fs::write(staging.path().join(format!("{index}.{ext}")), bytes).map_err(io_error)?;
            assets.insert(
                name,
                Asset {
                    index,
                    width,
                    height,
                },
            );
        }
        info.id = format!("{:x}", digest.finalize());
        let target = self.root.join(&info.id);
        let skin = Skin {
            info: info.clone(),
            settings,
            assets,
        };
        let manifest = serde_json::to_vec(&skin).map_err(|_| fail("Не удалось описать скин."))?;
        fs::write(staging.path().join("skin.json"), manifest).map_err(io_error)?;
        if !target.exists() && fs::rename(staging.path(), &target).is_ok() {
            return Ok(info);
        }
        self.load(&info.id).map(|existing| existing.info)
    }

    fn directory(&self, id: &str) -> Result<PathBuf, String> {
        if id.len() != 64
            || !id
                .as_bytes()
                .iter()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
        {
            return Err(fail("Недопустимый идентификатор скина."));
        }
        let dir = self.root.join(id);
        if !plain_dir(&self.root) || !plain_dir(&dir) {
            return Err(fail("Скин не найден."));
        }
        Ok(dir)
    }

    pub fn load(&self, id: &str) -> Result<Skin, String> {
        let dir = self.directory(id)?;
        let bytes = bounded(file_guard(&dir.join("skin.json"))?, MAX_MANIFEST)?;
        let skin: Skin =
            serde_json::from_slice(&bytes).map_err(|_| fail("Данные скина повреждены."))?;
        if skin.info.id != id || skin.assets.len() > MAX_ENTRIES {
            return Err(fail("Данные скина повреждены."));
        }
        Ok(skin)
    }

    pub fn list(&self) -> Result<Vec<SkinInfo>, String> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        if !plain_dir(&self.root) {
            return Err(fail("Хранилище скинов недоступно."));
        }
        let mut skins = Vec::new();
        for entry in fs::read_dir(&self.root).map_err(io_error)? {
            if let Some(id) = entry.map_err(io_error)?.file_name().to_str() {
                if let Ok(skin) = self.load(id) {
                    skins.push(skin.info);
                }
            }
        }
        skins.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.id.cmp(&b.id))
        });
        Ok(skins)
    }

    pub fn sample(&self, id: &str, index: usize) -> Result<Vec<u8>, String> {
        let dir = self.directory(id)?;
        bounded(
            file_guard(&dir.join(format!("{index}.audio")))?,
            2 * 1024 * 1024,
        )
    }

    pub fn asset(&self, id: &str, index: usize) -> Result<Vec<u8>, String> {
        if index >= MAX_ENTRIES {
            return Err(fail("Недопустимый индекс текстуры."));
        }
        let dir = self.directory(id)?;
        let bytes = bounded(file_guard(&dir.join(format!("{index}.png")))?, MAX_PNG)?;
        // PNG metadata is also checked after decoding in the frontend.
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(fail("Данные текстуры повреждены."));
        }
        Ok(bytes)
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let dir = self.directory(id)?;
        fs::remove_dir_all(dir).map_err(io_error)
    }
}
