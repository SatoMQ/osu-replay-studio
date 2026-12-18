//! Offline index of explicitly selected folders. Does not read client databases.
mod archive;

use rosu_map::section::general::General;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File, Metadata};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

const MAX_ROOTS: usize = 16;
const MAX_ENTRIES: usize = 120_000;
const MAX_RESULTS: usize = 32_000;
const MAX_DEPTH: usize = 16;
const MAX_INDEX: u64 = 32 * 1024 * 1024;
const MAX_MAP: u64 = 4 * 1024 * 1024;
const MAX_REPLAY: u64 = 8 * 1024 * 1024;
const MAX_AUDIO: u64 = 32 * 1024 * 1024;
const INDEX_VERSION: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Maps,
    Replays,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Root {
    id: String,
    path: PathBuf,
    kind: Kind,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Location {
    root: String,
    path: PathBuf,
    entry: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct ReplayEntry {
    id: String,
    hash: String,
    location: Location,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct Progress {
    pub visited: usize,
    pub maps: usize,
    pub replays: usize,
    pub skipped: usize,
}

#[derive(Serialize, Deserialize)]
struct Index {
    version: u8,
    roots: Vec<Root>,
    maps: BTreeMap<String, Vec<Location>>,
    replays: Vec<ReplayEntry>,
    progress: Progress,
}

impl Default for Index {
    fn default() -> Self {
        Self {
            version: INDEX_VERSION,
            roots: Vec::new(),
            maps: BTreeMap::new(),
            replays: Vec::new(),
            progress: Progress::default(),
        }
    }
}

#[derive(Serialize)]
pub struct Status {
    roots: Vec<RootStatus>,
    progress: Progress,
}

#[derive(Serialize)]
struct RootStatus {
    id: String,
    kind: Kind,
    path: PathBuf,
    available: bool,
}

#[derive(Serialize)]
pub struct Replay {
    id: String,
    name: String,
    hash: String,
    map_indexed: bool,
}

pub struct Store(PathBuf);

pub struct Scan(Index);

fn io_error(_: std::io::Error) -> String {
    "Не удалось прочитать или сохранить локальные файлы.".into()
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn reparse(metadata: &Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions and other reparse points are not traversed.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    false
}

fn root_live(root: &Path) -> bool {
    fs::symlink_metadata(root).is_ok_and(|m| m.is_dir() && !reparse(&m))
        && root.canonicalize().is_ok_and(|p| p == root)
}

// Rebuild a canonical path from the registered root, rejecting symbolic links
// and junctions in every component and refusing absolute/traversal paths.
fn rooted_file(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    if !root_live(root) {
        return Err("Исходная папка недоступна.".into());
    }
    let mut path = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err("Небезопасный путь к локальному файлу.".into());
        };
        path.push(name);
        let metadata = fs::symlink_metadata(&path).map_err(io_error)?;
        if reparse(&metadata) {
            return Err("Ссылки на локальные файлы не поддерживаются.".into());
        }
    }
    let path = path.canonicalize().map_err(io_error)?;
    if !path.starts_with(root) || !path.is_file() {
        return Err("Файл вне выбранной папки или недоступен.".into());
    }
    Ok(path)
}

fn bounded(read: impl Read, max: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    read.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > max {
        return Err("Файл превышает лимит размера.".into());
    }
    Ok(bytes)
}

fn file(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let f = File::open(path).map_err(io_error)?;
    if f.metadata().map_err(io_error)?.len() > max {
        return Err("Файл превышает лимит размера.".into());
    }
    bounded(f, max)
}

fn md5(bytes: &[u8]) -> String {
    format!("{:x}", md5::compute(bytes))
}

pub fn replay_hash(header: &[u8]) -> Result<String, String> {
    let invalid = || "Некорректный заголовок .osr или неподдерживаемый режим.".to_owned();
    // Legacy format: mode byte, four-byte version, 0x0b, 32-byte MD5 length, MD5.
    let bytes = header.get(7..39).ok_or_else(invalid)?;
    if header[0] != 0 || header[5..7] != [11, 32] || !bytes.iter().all(u8::is_ascii_hexdigit) {
        return Err(invalid());
    }
    Ok(String::from_utf8_lossy(bytes).to_ascii_lowercase())
}

fn read_hash(path: &Path) -> Result<String, String> {
    let mut header = [0; 39];
    let mut file = File::open(path).map_err(io_error)?;
    if file.metadata().map_err(io_error)?.len() > MAX_REPLAY {
        return Err("Локальный реплей превышает лимит размера.".into());
    }
    file.read_exact(&mut header).map_err(io_error)?;
    replay_hash(&header)
}

fn audio_path(map_bytes: &[u8], expected: &str) -> Result<PathBuf, String> {
    let general = rosu_map::from_bytes::<General>(map_bytes)
        .map_err(|_| "Не удалось прочитать сведения об аудио карты.")?;
    let normalize = |value: &str| value.replace('\\', "/");
    let name = normalize(&general.audio_file);
    if name != normalize(expected) {
        return Err("Имя аудио не совпадает с указанным картой.".into());
    }
    let audio = archive::relative(&name)?;
    if !matches!(
        extension(&audio).as_str(),
        "mp3" | "ogg" | "wav" | "m4a" | "flac" | "opus"
    ) {
        return Err("Неподдерживаемый формат аудио.".into());
    }
    Ok(audio)
}

/// Paths come exclusively from the trusted sidecar, never from IPC arguments.
pub fn lazer_asset(
    hash: &str,
    map: &Path,
    audio: Option<&Path>,
    expected: Option<&str>,
) -> Option<Vec<u8>> {
    lazer_read(hash, map, audio, expected, false)
}
pub fn lazer_sample(hash: &str, map: &Path, sample: &Path) -> Option<Vec<u8>> {
    lazer_read(hash, map, Some(sample), None, true)
}
fn lazer_read(
    hash: &str,
    map: &Path,
    audio: Option<&Path>,
    expected: Option<&str>,
    sample: bool,
) -> Option<Vec<u8>> {
    let root = map.ancestors().nth(3)?;
    let canonical = root.canonicalize().ok()?;
    let read = |path: &Path, limit| {
        let digest = path.file_name()?.to_str()?;
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let relative = Path::new(&digest[..1]).join(&digest[..2]).join(digest);
        if root.join(&relative) != path {
            return None;
        }
        file(&rooted_file(&canonical, &relative).ok()?, limit).ok()
    };
    let bytes = read(map, MAX_MAP)?;
    if !hash.eq_ignore_ascii_case(&md5(&bytes)) {
        return None;
    }
    if sample {
        return read(audio?, 2 * 1024 * 1024);
    }
    if let Some(name) = expected {
        audio_path(&bytes, name).ok()?;
        return read(audio?, MAX_AUDIO);
    }
    Some(bytes)
}

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    fn load(&self) -> Result<Index, String> {
        let file = match File::open(&self.0) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Index::default())
            }
            Err(error) => return Err(io_error(error)),
        };
        if file.metadata().map_err(io_error)?.len() > MAX_INDEX {
            return Err("Локальный индекс слишком велик.".into());
        }
        let index: Index = serde_json::from_reader(BufReader::new(file).take(MAX_INDEX + 1))
            .map_err(|_| "Локальный индекс повреждён.")?;
        if index.version != INDEX_VERSION {
            return Err("Неизвестная версия локального индекса.".into());
        }
        Ok(index)
    }

    fn save(&self, index: &Index) -> Result<(), String> {
        let directory = self.0.parent().ok_or("Недоступен каталог индекса.")?;
        fs::create_dir_all(directory).map_err(io_error)?;
        let mut f = tempfile::NamedTempFile::new_in(directory).map_err(io_error)?;
        {
            let mut writer = BufWriter::new(f.as_file_mut());
            serde_json::to_writer(&mut writer, index)
                .map_err(|_| "Не удалось сохранить индекс.")?;
            writer.flush().map_err(io_error)?;
        }
        if f.as_file().metadata().map_err(io_error)?.len() > MAX_INDEX {
            return Err("Локальный индекс слишком велик.".into());
        }
        f.as_file().sync_all().map_err(io_error)?;
        f.persist(&self.0)
            .map_err(|_| "Не удалось обновить локальный индекс.")?;
        Ok(())
    }

    pub fn add_root(&self, path: &Path, kind: Kind) -> Result<(), String> {
        let mut index = self.load()?;
        let path = path.canonicalize().map_err(io_error)?;
        if !root_live(&path) || path.parent().is_none() {
            return Err("Выберите отдельную доступную папку, а не корень диска.".into());
        }
        if index.roots.iter().any(|r| r.path == path && r.kind == kind) {
            return Ok(());
        }
        if index.roots.len() >= MAX_ROOTS {
            return Err("Достигнут лимит выбранных папок.".into());
        }
        let kind_id = if kind == Kind::Maps {
            "maps"
        } else {
            "replays"
        };
        let id = md5(format!("{kind_id}:{}", path.display()).as_bytes());
        index.roots.push(Root { id, path, kind });
        self.save(&index)
    }

    pub fn remove_root(&self, id: &str) -> Result<(), String> {
        let mut index = self.load()?;
        index.roots.retain(|r| r.id != id);
        index.maps.retain(|_, locations| {
            locations.retain(|l| l.root != id);
            !locations.is_empty()
        });
        index.replays.retain(|e| e.location.root != id);
        index.progress.maps = index.maps.len();
        index.progress.replays = index.replays.len();
        self.save(&index)
    }

    pub fn status(&self) -> Result<Status, String> {
        let index = self.load()?;
        Ok(Status {
            progress: index.progress,
            roots: index
                .roots
                .into_iter()
                .map(|root| RootStatus {
                    available: root_live(&root.path),
                    id: root.id,
                    path: root.path,
                    kind: root.kind,
                })
                .collect(),
        })
    }

    pub fn scan(
        &self,
        cancelled: impl Fn() -> bool,
        mut update: impl FnMut(Progress),
    ) -> Result<Scan, String> {
        let previous = self.load()?;
        let mut index = Index {
            roots: previous.roots.clone(),
            ..Index::default()
        };
        let mut total_maps = 0;
        for root in &index.roots {
            if !root_live(&root.path) {
                // A disconnected drive is not evidence that its files disappeared.
                // Keep its last known links so reconnecting it works without a scan.
                for (hash, locations) in &previous.maps {
                    let retained = locations.iter().filter(|loc| loc.root == root.id);
                    for location in retained {
                        total_maps += 1;
                        index
                            .maps
                            .entry(hash.clone())
                            .or_default()
                            .push(location.clone());
                    }
                }
                index.replays.extend(
                    previous
                        .replays
                        .iter()
                        .filter(|row| row.location.root == root.id)
                        .cloned(),
                );
                if total_maps + index.replays.len() > MAX_RESULTS {
                    return Err("Достигнут лимит индекса. Выберите более узкие папки.".into());
                }
                index.progress.maps = index.maps.len();
                index.progress.replays = index.replays.len();
                index.progress.skipped += 1;
                continue;
            }
            let mut stack = vec![(root.path.clone(), 0)];
            while let Some((directory, depth)) = stack.pop() {
                let Ok(entries) = fs::read_dir(directory) else {
                    index.progress.skipped += 1;
                    continue;
                };
                for entry in entries {
                    if cancelled() {
                        return Err("Индексация отменена. Предыдущий индекс сохранён.".into());
                    }
                    index.progress.visited += 1;
                    if index.progress.visited > MAX_ENTRIES
                        || total_maps + index.replays.len() >= MAX_RESULTS
                    {
                        return Err("Достигнут лимит индекса. Выберите более узкие папки.".into());
                    }
                    if index.progress.visited.is_multiple_of(128) {
                        update(index.progress);
                    }
                    let Ok(entry) = entry else {
                        index.progress.skipped += 1;
                        continue;
                    };
                    let path = entry.path();
                    let Ok(metadata) = fs::symlink_metadata(&path) else {
                        index.progress.skipped += 1;
                        continue;
                    };
                    if reparse(&metadata) {
                        continue;
                    }
                    if metadata.is_dir() && depth < MAX_DEPTH {
                        stack.push((path, depth + 1));
                    } else if metadata.is_file() {
                        let Ok(relative) = path.strip_prefix(&root.path) else {
                            continue;
                        };
                        let mut location = Location {
                            root: root.id.clone(),
                            path: relative.to_owned(),
                            entry: None,
                        };
                        let ext = extension(&path);
                        if root.kind == Kind::Maps && matches!(ext.as_str(), "osu" | "osz") {
                            let loaded = rooted_file(&root.path, relative).and_then(|real| {
                                if ext == "osu" {
                                    Ok(vec![(None, md5(&file(&real, MAX_MAP)?))])
                                } else {
                                    archive::index(&real, &cancelled)
                                }
                            });
                            match loaded {
                                Ok(maps) => {
                                    for (entry, hash) in maps {
                                        location.entry = entry;
                                        total_maps += 1;
                                        if total_maps + index.replays.len() > MAX_RESULTS {
                                            return Err("Достигнут лимит индекса. Выберите более узкие папки.".into());
                                        }
                                        index.maps.entry(hash).or_default().push(location.clone());
                                    }
                                }
                                Err(_) => index.progress.skipped += 1,
                            }
                            index.progress.maps = index.maps.len();
                        } else if root.kind == Kind::Replays && ext == "osr" {
                            match rooted_file(&root.path, relative)
                                .and_then(|real| read_hash(&real))
                            {
                                Ok(hash) => {
                                    let id =
                                        md5(format!("{}:{}", root.id, relative.display())
                                            .as_bytes());
                                    index.replays.push(ReplayEntry { id, hash, location });
                                    index.progress.replays = index.replays.len();
                                }
                                Err(_) => index.progress.skipped += 1,
                            }
                        }
                    }
                }
            }
        }
        if cancelled() {
            return Err("Индексация отменена. Предыдущий индекс сохранён.".into());
        }
        for maps in index.maps.values_mut() {
            // Prefer loose files, then resolve ties consistently.
            maps.sort_by(|a, b| {
                (&a.entry.is_some(), &a.root, &a.path, &a.entry).cmp(&(
                    &b.entry.is_some(),
                    &b.root,
                    &b.path,
                    &b.entry,
                ))
            });
        }
        index.replays.sort_by(|a, b| {
            (a.location.path.file_name(), &a.id).cmp(&(b.location.path.file_name(), &b.id))
        });
        update(index.progress);
        Ok(Scan(index))
    }

    pub fn commit(&self, scan: Scan) -> Result<Progress, String> {
        if scan.0.roots != self.load()?.roots {
            return Err("Список папок изменился. Обновите индекс ещё раз.".into());
        }
        self.save(&scan.0)?;
        Ok(scan.0.progress)
    }

    pub fn replays(&self, offset: usize) -> Result<Vec<Replay>, String> {
        let index = self.load()?;
        Ok(index
            .replays
            .iter()
            .skip(offset)
            .take(100)
            .map(|row| Replay {
                id: row.id.clone(),
                name: row
                    .location
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
                hash: row.hash.clone(),
                map_indexed: index.maps.contains_key(&row.hash),
            })
            .collect())
    }

    pub fn replay(&self, id: &str) -> Result<Vec<u8>, String> {
        let index = self.load()?;
        let row = index
            .replays
            .iter()
            .find(|r| r.id == id)
            .ok_or("Реплей не найден в индексе.")?;
        let root = root_for(&index, &row.location, Kind::Replays)?;
        if extension(&row.location.path) != "osr" || row.location.entry.is_some() {
            return Err("Некорректный тип файла реплея.".into());
        }
        let bytes = file(&rooted_file(root, &row.location.path)?, MAX_REPLAY)?;
        if replay_hash(&bytes)? != row.hash {
            return Err("Реплей изменился. Обновите индекс.".into());
        }
        Ok(bytes)
    }

    pub fn map(&self, hash: &str) -> Result<Vec<u8>, String> {
        let index = self.load()?;
        map_candidates(&index, hash)?
            .iter()
            .find_map(|loc| checked_map(&index, hash, loc).ok().map(|(_, bytes)| bytes))
            .ok_or_else(|| {
                "Карта перемещена или изменена. Обновите индекс либо выберите .osu вручную.".into()
            })
    }

    pub fn sample(&self, hash: &str, name: &str) -> Option<Vec<u8>> {
        let index = self.load().ok()?;
        let relative = archive::relative(name).ok()?;
        if !matches!(extension(&relative).as_str(), "wav" | "ogg" | "mp3") {
            return None;
        }
        map_candidates(&index, hash).ok()?.iter().find_map(|loc| {
            checked_map(&index, hash, loc).ok()?;
            let root = root_for(&index, loc, Kind::Maps).ok()?;
            if let Some(entry) = &loc.entry {
                let path = rooted_file(root, &loc.path).ok()?;
                let full = Path::new(entry).parent()?.join(&relative);
                archive::asset(
                    &path,
                    &full.to_string_lossy().replace('\\', "/"),
                    2 * 1024 * 1024,
                )
                .ok()
            } else {
                let full = loc.path.parent()?.join(&relative);
                file(&rooted_file(root, &full).ok()?, 2 * 1024 * 1024).ok()
            }
        })
    }

    pub fn audio(&self, hash: &str, filename: &str) -> Result<Vec<u8>, String> {
        let index = self.load()?;
        map_candidates(&index, hash)?
            .iter()
            .find_map(|loc| {
                let root = root_for(&index, loc, Kind::Maps).ok()?;
                if let Some(entry) = &loc.entry {
                    let path = rooted_file(root, &loc.path).ok()?;
                    if extension(&path) != "osz" || extension(Path::new(entry)) != "osu" {
                        return None;
                    }
                    archive::audio(&path, entry, hash, filename).ok()
                } else {
                    let (_, bytes) = checked_map(&index, hash, loc).ok()?;
                    let audio = audio_path(&bytes, filename).ok()?;
                    let relative = loc.path.parent()?.join(audio);
                    file(&rooted_file(root, &relative).ok()?, MAX_AUDIO).ok()
                }
            })
            .ok_or_else(|| "Аудио не найдено рядом с проверенной картой.".into())
    }
}

fn root_for<'a>(index: &'a Index, loc: &Location, kind: Kind) -> Result<&'a Path, String> {
    index
        .roots
        .iter()
        .find(|root| root.id == loc.root && root.kind == kind)
        .map(|r| r.path.as_path())
        .ok_or_else(|| "Папка источника больше не зарегистрирована.".into())
}

fn map_candidates<'a>(index: &'a Index, hash: &str) -> Result<&'a [Location], String> {
    if hash.len() != 32 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("Некорректный MD5 карты.".into());
    }
    index
        .maps
        .get(&hash.to_ascii_lowercase())
        .map(Vec::as_slice)
        .ok_or_else(|| {
            "Карта не найдена. Добавьте папку карт, обновите индекс или выберите .osu вручную."
                .into()
        })
}

fn checked_map(index: &Index, hash: &str, loc: &Location) -> Result<(PathBuf, Vec<u8>), String> {
    let root = root_for(index, loc, Kind::Maps)?;
    let path = rooted_file(root, &loc.path)?;
    let bytes = match (extension(&path).as_str(), &loc.entry) {
        ("osz", Some(entry)) if extension(Path::new(entry)) == "osu" => {
            archive::asset(&path, entry, MAX_MAP)?
        }
        ("osu", None) => file(&path, MAX_MAP)?,
        _ => return Err("Недопустимый источник карты.".into()),
    };
    if !md5(&bytes).eq_ignore_ascii_case(hash) {
        return Err("Карта на диске не соответствует MD5 реплея.".into());
    }
    Ok((path, bytes))
}
