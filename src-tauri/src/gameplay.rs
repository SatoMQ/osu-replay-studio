use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::PathBuf,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

pub const PROTOCOL: u64 = 3;
const SIDECAR_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_REPORT_BYTES: usize = 64 * 1024 * 1024;

const SIDECAR_ENV: &str = "OSU_REPLAY_GAMEPLAY_SIDECAR";

fn sidecar_path() -> Result<PathBuf, String> {
    let path = if let Some(path) = env::var_os(SIDECAR_ENV) {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err(format!("Укажите абсолютный путь в {SIDECAR_ENV}."));
        }
        path
    } else {
        let executable = env::current_exe().map_err(|error| error.to_string())?;
        let name = format!("osu-replay-sidecar{}", env::consts::EXE_SUFFIX);
        executable.with_file_name("gameplay").join(name)
    };
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!(
            "Движок osu! не найден. Соберите osu-replay-sidecar и укажите путь к нему в {SIDECAR_ENV}."
        ))
    }
}

fn wait(child: &mut Child, cancel: &AtomicBool) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + SIDECAR_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::other("Импорт отменён"));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "превышено время анализа реплея",
            ));
        }
        thread::sleep(Duration::from_millis(25));
    }
}

fn read_report(stdout: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stdout
        .take((MAX_REPORT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_REPORT_BYTES {
        return Err(io::Error::other("отчёт движка превысил 64 МБ"));
    }
    Ok(bytes)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LazerFiles {
    pub map_path: PathBuf,
    audio_path: Option<PathBuf>,
    #[serde(default)]
    pub samples: std::collections::HashMap<String, PathBuf>,
}

pub(crate) fn lazer_file(hash: &str, audio: Option<&str>) -> Option<Vec<u8>> {
    let files = lazer_files(hash)?;
    replay_automation::lazer_asset(hash, &files.map_path, files.audio_path.as_deref(), audio)
}

pub(crate) fn lazer_files(hash: &str) -> Option<LazerFiles> {
    if hash.len() != 32 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let workspace = tempfile::tempdir().ok()?;
    let result = run_sidecar(
        sidecar_path().ok()?,
        workspace.path(),
        &["--resolve-map", hash],
        None,
        &AtomicBool::new(false),
    )
    .ok()?;
    serde_json::from_slice(&result).ok()
}

pub(crate) fn analyze(
    replay: &[u8],
    beatmap: &[u8],
    cancel: &AtomicBool,
) -> Result<Gameplay, String> {
    let sidecar = sidecar_path()?;
    if cancel.load(Ordering::Acquire) {
        return Err("Импорт отменён".into());
    }
    let run = || -> io::Result<Gameplay> {
        let workspace = tempfile::Builder::new()
            .prefix("replay-gameplay-")
            .tempdir()?;
        let replay_path = workspace.path().join("input.osr");
        let beatmap_path = workspace.path().join("input.osu");
        fs::write(&replay_path, replay)?;
        fs::write(&beatmap_path, beatmap)?;

        let request = json!({
            "protocolVersion": PROTOCOL,
            "command": "analyze-replay",
            "parentPid": std::process::id(),
            "replayPath": replay_path,
            "beatmapPath": beatmap_path
        });
        let report = run_sidecar(sidecar, workspace.path(), &[], Some(request), cancel)?;
        serde_json::from_slice(&report).map_err(|_| io::ErrorKind::InvalidData.into())
    };
    run().map_err(gameplay_error)
}

fn run_sidecar(
    sidecar: PathBuf,
    directory: &std::path::Path,
    args: &[&str],
    request: Option<serde_json::Value>,
    cancel: &AtomicBool,
) -> io::Result<Vec<u8>> {
    let mut command = Command::new(sidecar);
    command
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn()?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let (status, report) = thread::scope(|scope| {
        let report = scope.spawn(move || read_report(stdout));
        let request = request.map_or(Ok(()), |value| writeln!(stdin, "{value}"));
        drop(stdin);
        let status = request.and_then(|()| wait(&mut child, cancel));
        if status.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        (
            status,
            report.join().map_err(|_| io::Error::other("stdout")),
        )
    });
    if !status?.success() {
        return Err(io::Error::other("sidecar"));
    }
    report?
}

fn gameplay_error(error: io::Error) -> String {
    // Never forward untrusted diagnostics, paths or replay metadata to the UI.
    match error.kind() {
        io::ErrorKind::TimedOut => "Превышено время ожидания osu!lazer",
        io::ErrorKind::InvalidData => "Некорректный отчёт osu!lazer",
        io::ErrorKind::PermissionDenied => "Доступ к движку или временным файлам запрещён",
        _ => "Не удалось выполнить реконструкцию osu!lazer",
    }
    .to_owned()
}

pub const VERSION: &str = "2026.1204.0";
pub const REVISION: &str = "95df2fd0baece0fb5a51e7d7b95cdcf2f3d0ffbc";
type Counts = std::collections::BTreeMap<String, u32>;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gameplay {
    pub protocol_version: u64,
    pub engine: String,
    pub engine_version: String,
    pub engine_revision: String,
    pub status: String,
    pub runtime: Runtime,
    pub source: Source,
    pub recorded: Summary,
    pub reconstructed: Run,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Runtime {
    pub execution_mode: String,
    pub reference_step_ms: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub client: String,
    pub replay_format_version: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub score: i64,
    pub accuracy: f64,
    pub max_combo: u32,
    pub judgement_counts: Counts,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub score: i64,
    pub accuracy: f64,
    pub max_combo: u32,
    pub final_combo: u32,
    pub completed: bool,
    pub judgement_counts: Counts,
    pub mismatch: Mismatch,
    pub timing: Timing,
    pub objects: Vec<Event>,
    #[serde(default)]
    pub playback: Vec<PlaybackEvent>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackEvent {
    pub classic_score: i64,
    pub object_index: usize,
    pub time: f64,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub result: String,
    pub combo: u32,
    pub score: i64,
    pub accuracy: f64,
    pub samples: Vec<Sample>,
    #[serde(default)]
    pub loops: Vec<SampleLoop>,
}

#[derive(Serialize, Deserialize)]
pub struct SampleLoop {
    pub start: f64,
    pub end: f64,
    pub samples: Vec<Sample>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub suffix: Option<String>,
    pub universal: String,
    pub use_beatmap_samples: bool,
    #[serde(default)]
    pub is_layered: bool,
    pub names: Vec<String>,
    pub volume: i32,
}

#[derive(Serialize, Deserialize)]
pub struct Mismatch {
    pub detected: bool,
    pub metrics: std::collections::BTreeMap<String, Option<bool>>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timing {
    pub count: usize,
    pub mean_ms: Option<f64>,
    pub ur_ms: Option<f64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    pub window_map_ms: f64,
    pub rate: Option<f64>,
}

impl Target {
    pub fn valid(&self, rate: f64, cs: f32) -> bool {
        self.x.is_finite() && self.y.is_finite()
            && (99.5..=199.5).contains(&self.window_map_ms)
            && self.window_map_ms.fract() == 0.5
            && self.rate == Some(rate) && matches!(rate, 0.75 | 1.0 | 1.5)
            && (self.radius - (54.4 - 4.48 * f64::from(cs)) * 1.00041).abs() < 0.001
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub target: Option<Target>,
    pub hit_x: Option<f64>,
    pub hit_y: Option<f64>,
    pub center_x: Option<f64>,
    pub center_y: Option<f64>,
    pub hit_time: Option<f64>,
    pub object_index: usize,
    pub start_time: f64,
    pub object_type: String,
    pub result: String,
    pub time_offset: Option<f64>,
    pub judgements: Vec<Part>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    #[serde(rename = "type")]
    pub kind: String,
    pub result: String,
    pub time_offset: f64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        import::{
            cache::{Inputs, Resolution},
            CoachScope,
        },
        replay_library::persist_import,
    };
    use replay_library::Library;

    #[test]
    fn cancelled_before_start_does_not_import() {
        let inputs = Inputs::new(
            include_bytes!("../tests/fixtures/synthetic.osr"),
            include_bytes!("../tests/fixtures/synthetic.osu"),
        )
        .unwrap();
        assert!(inputs.gameplay(None, &AtomicBool::new(true)).is_err());
    }

    #[test]
    #[ignore = "requires published sidecar and matching fixtures"]
    fn gameplay_sidecar_round_trip() {
        let replay = fs::read(env::var_os("GAMEPLAY_TEST_REPLAY").unwrap()).unwrap();
        let beatmap = fs::read(env::var_os("GAMEPLAY_TEST_BEATMAP").unwrap()).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("library.sqlite3");
        let mut library = Library::open(&path).unwrap();
        let inputs = Inputs::new(&replay, &beatmap).unwrap();
        let cancel = AtomicBool::new(false);
        let fresh = inputs.gameplay(None, &cancel).unwrap();
        persist_import(&mut library, &inputs, &fresh).unwrap();
        let data = fresh.into_playback();
        assert!(
            data.analytics.gameplay.is_some(),
            "{:?}",
            data.analytics.gameplay_error
        );
        drop(library);
        let library = Library::open(&path).unwrap();
        let restored = inputs.gameplay(Some(&library), &cancel).unwrap();
        assert!(matches!(restored, Resolution::Restored(_)));
        let data = restored.into_playback();
        let context = data.coach_evidence().context(CoachScope::Map {}).unwrap();
        assert!(context.entries.iter().any(|e| e.id == "gameplay"));
        let question_context = data
            .coach_evidence()
            .context_for_question(
                CoachScope::Map {},
                "Разбери всю карту и предложи проверяемый приоритет.",
                crate::import::MAX_COACH_CONTEXT_BYTES,
            )
            .unwrap();
        assert!(question_context.entries.iter().any(|e| e.id == "gameplay"));
        assert!(question_context.entries.iter().any(|e| e.id.starts_with("section-")));
        assert!(serde_json::to_vec(&question_context).unwrap().len()
            <= crate::import::MAX_COACH_CONTEXT_BYTES);
        let report = data.analytics.gameplay.unwrap();
        assert_eq!(
            report.source.client,
            env::var("GAMEPLAY_TEST_CLIENT").unwrap()
        );
        println!("{}", serde_json::to_string(&report).unwrap());
    }
}
