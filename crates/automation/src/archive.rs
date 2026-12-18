use crate::{bounded, extension, io_error, md5, MAX_AUDIO, MAX_MAP};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use zip::ZipArchive;

const MAX_FILE: u64 = 256 << 20;
const MAX_ENTRIES: usize = 4096;
const MAX_DIRECTORY: u64 = 4 << 20;
const MAX_EXPANDED: u64 = 512 << 20;
const MAX_MAP_TOTAL: u64 = 32 << 20;

fn invalid() -> String {
    "Повреждённый или неподдерживаемый OSZ-архив (обычный ZIP без ZIP64).".into()
}

// Archive and AudioFilename use Windows-compatible names on every platform.
// Do not extract anything from archives or interpret drive/UNC/ADS paths.
pub(super) fn relative(name: &str) -> Result<PathBuf, String> {
    let candidate = name.replace('\\', "/");
    if candidate.len() > 1024
        || candidate.split('/').any(|part| {
            part.is_empty()
                || part == "."
                || part == ".."
                || part.ends_with(['.', ' '])
                || part
                    .chars()
                    .any(|c| c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        })
    {
        return Err("Недопустимый путь к элементу карты.".into());
    }
    Ok(PathBuf::from(candidate))
}

fn preflight(file: &mut File) -> Result<(usize, u64), String> {
    let len = file.metadata().map_err(io_error)?.len();
    if !(22..=MAX_FILE).contains(&len) {
        return Err(invalid());
    }
    let tail_len = len.min(65_535 + 22) as usize;
    file.seek(SeekFrom::End(-(tail_len as i64)))
        .map_err(io_error)?;
    let mut tail = vec![0; tail_len];
    file.read_exact(&mut tail).map_err(io_error)?;
    let end = (0..=tail_len - 22)
        .rev()
        .find(|&index| {
            let comment = u16::from_le_bytes([tail[index + 20], tail[index + 21]]) as usize;
            tail[index..].starts_with(b"PK\x05\x06") && index + 22 + comment == tail_len
        })
        .ok_or_else(invalid)?;
    let record = &tail[end..end + 22];
    let entries = u16::from_le_bytes(record[10..12].try_into().map_err(|_| invalid())?) as usize;
    let size = u64::from(u32::from_le_bytes(
        record[12..16].try_into().map_err(|_| invalid())?,
    ));
    let offset = u64::from(u32::from_le_bytes(
        record[16..20].try_into().map_err(|_| invalid())?,
    ));
    let eocd = len - tail_len as u64 + end as u64;
    if record[4..8] != [0; 4]
        || record[8..10] != record[10..12]
        || !(1..=MAX_ENTRIES).contains(&entries)
        || size > MAX_DIRECTORY
        || size < 46 * entries as u64
        || offset + size != eocd
    {
        return Err(invalid());
    }
    if eocd >= 20 {
        let mut signature = [0; 4];
        file.seek(SeekFrom::Start(eocd - 20)).map_err(io_error)?;
        file.read_exact(&mut signature).map_err(io_error)?;
        if signature == *b"PK\x06\x07" {
            return Err(invalid());
        }
    }
    file.rewind().map_err(io_error)?;
    Ok((entries, offset))
}

struct Archive {
    zip: ZipArchive<BufReader<File>>,
    // Key is a case-folded component path; value is original spelling and index.
    files: BTreeMap<String, (String, usize, u64)>,
}

impl Archive {
    fn open(path: &Path) -> Result<Self, String> {
        let mut f = File::open(path).map_err(io_error)?;
        let (count, central) = preflight(&mut f)?;
        let config = zip::read::Config {
            archive_offset: zip::read::ArchiveOffset::Known(0),
        };
        let mut zip = ZipArchive::with_config(config, BufReader::new(f)).map_err(|_| invalid())?;
        if zip.len() != count
            || zip.central_directory_start() != central
            || zip.has_duplicate_names()
        {
            return Err(invalid());
        }
        let mut files = BTreeMap::new();
        let mut expanded = 0u64;
        for i in 0..count {
            let item = zip.by_index_raw(i).map_err(|_| invalid())?;
            let supplied = item.name().map_err(|_| invalid())?;
            let name = supplied.trim_end_matches(['/', '\\']);
            relative(name)?;
            if item.is_symlink() || item.encrypted() || (!item.is_dir() && !item.is_file()) {
                return Err(invalid());
            }
            expanded = expanded
                .checked_add(item.size())
                .filter(|size| *size <= MAX_EXPANDED)
                .ok_or_else(invalid)?;
            let normalized = name.replace('\\', "/");
            if files
                .insert(normalized.to_lowercase(), (normalized, i, item.size()))
                .is_some()
            {
                return Err(invalid());
            }
        }
        Ok(Self { zip, files })
    }

    fn read(&mut self, index: usize, max: u64) -> Result<Vec<u8>, String> {
        let item = self.zip.by_index(index).map_err(|_| invalid())?;
        if !item.is_file() || item.size() > max {
            return Err(invalid());
        }
        let expected = item.size();
        let bytes = bounded(item, max)?;
        if bytes.len() as u64 != expected {
            return Err(invalid());
        }
        Ok(bytes)
    }

    fn read_name(&mut self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        relative(name)?;
        let &(_, index, _) = self.files.get(&name.to_lowercase()).ok_or_else(invalid)?;
        self.read(index, max)
    }
}

pub(super) fn index(
    path: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<(Option<String>, String)>, String> {
    let mut archive = Archive::open(path)?;
    let files: Vec<_> = archive
        .files
        .values()
        .filter(|(name, _, _)| extension(Path::new(name)) == "osu")
        .cloned()
        .collect();
    let mut size = 0u64;
    let mut result = Vec::new();
    for (name, index, len) in files {
        if cancelled() {
            return Err("Индексация отменена.".into());
        }
        size = size
            .checked_add(len)
            .filter(|total| *total <= MAX_MAP_TOTAL)
            .ok_or_else(invalid)?;
        result.push((Some(name), md5(&archive.read(index, MAX_MAP)?)));
    }
    Ok(result)
}

pub(super) fn asset(path: &Path, name: &str, max: u64) -> Result<Vec<u8>, String> {
    Archive::open(path)?.read_name(name, max)
}

pub(super) fn audio(
    path: &Path,
    entry: &str,
    hash: &str,
    filename: &str,
) -> Result<Vec<u8>, String> {
    let mut archive = Archive::open(path)?;
    let bytes = archive.read_name(entry, MAX_MAP)?;
    if !md5(&bytes).eq_ignore_ascii_case(hash) {
        return Err("Карта на диске не соответствует MD5 реплея.".into());
    }
    let name = super::audio_path(&bytes, filename)?;
    let full = Path::new(entry).parent().ok_or_else(invalid)?.join(name);
    archive.read_name(&full.to_string_lossy().replace('\\', "/"), MAX_AUDIO)
}
