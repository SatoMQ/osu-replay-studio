//! Native IPC for the local index. Browsable paths come only from the native picker.
use replay_automation::{Kind, Progress, Replay, Status, Store};
use serde::Serialize;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tauri::{
    ipc::{Channel, Response},
    AppHandle, State,
};

#[derive(Default)]
pub(crate) struct IndexJob(Arc<Mutex<Option<Arc<AtomicBool>>>>);

#[derive(Default)]
pub(crate) struct BatchJob(Arc<Mutex<Option<Arc<AtomicBool>>>>);

#[derive(Clone, Serialize)]
pub(crate) struct BatchProgress {
    total: usize,
    completed: usize,
    succeeded: usize,
    failed: usize,
    cancelled: bool,
    last_error: Option<String>,
}

fn run_batch(
    ids: &[String],
    cancel: &AtomicBool,
    mut process: impl FnMut(&str) -> Result<bool, String>,
    mut update: impl FnMut(BatchProgress),
) -> BatchProgress {
    let mut summary = BatchProgress {
        total: ids.len(),
        completed: 0,
        succeeded: 0,
        failed: 0,
        cancelled: false,
        last_error: None,
    };
    update(summary.clone());
    for id in ids {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match process(id) {
            Ok(true) => summary.succeeded += 1,
            Ok(false) => break,
            Err(_) if cancel.load(Ordering::Relaxed) => break,
            Err(error) => {
                summary.failed += 1;
                summary.last_error = Some(error);
            }
        }
        summary.completed += 1;
        update(summary.clone());
    }
    summary.cancelled = cancel.load(Ordering::Relaxed);
    update(summary.clone());
    summary
}

struct Running(Arc<Mutex<Option<Arc<AtomicBool>>>>);
impl Drop for Running {
    fn drop(&mut self) {
        if let Ok(mut active) = self.0.lock() {
            *active = None;
        }
    }
}

fn store(app: &AppHandle) -> Result<Store, String> {
    let dir = crate::app_data_dir(app)?;
    Ok(Store::new(dir.join("local-sources-v1.json")))
}

async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|_| "Не удалось выполнить локальную операцию.")?
}

#[tauri::command]
pub(crate) async fn automation_status(app: AppHandle) -> Result<Status, String> {
    let store = store(&app)?;
    blocking(move || store.status()).await
}

#[tauri::command]
pub(crate) async fn automation_choose_root(
    kind: Kind,
    app: AppHandle,
    job: State<'_, IndexJob>,
) -> Result<Status, String> {
    let store = store(&app)?;
    let gate = job.0.clone();
    blocking(move || {
        let title = match kind {
            Kind::Maps => "Выберите папку карт (Songs, экспорты или архивы)",
            Kind::Replays => "Выберите папку реплеев (.osr)",
        };
        if let Some(path) = rfd::FileDialog::new().set_title(title).pick_folder() {
            let active = gate.lock().map_err(|_| "Состояние индекса недоступно.")?;
            if active.is_some() {
                return Err("Дождитесь окончания индексации или отмените её.".into());
            }
            store.add_root(&path, kind)?;
        }
        store.status()
    })
    .await
}

#[tauri::command]
pub(crate) async fn automation_remove_root(
    id: String,
    app: AppHandle,
    job: State<'_, IndexJob>,
) -> Result<Status, String> {
    let store = store(&app)?;
    let gate = job.0.clone();
    blocking(move || {
        let active = gate.lock().map_err(|_| "Состояние индекса недоступно.")?;
        if active.is_some() {
            return Err("Дождитесь окончания индексации или отмените её.".into());
        }
        store.remove_root(&id)?;
        store.status()
    })
    .await
}

#[tauri::command]
pub(crate) async fn automation_index(
    progress: Channel<Progress>,
    app: AppHandle,
    job: State<'_, IndexJob>,
) -> Result<Progress, String> {
    let store = store(&app)?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut active = job.0.lock().map_err(|_| "Состояние индекса недоступно.")?;
        if active.is_some() {
            return Err("Индексация уже выполняется.".into());
        }
        *active = Some(cancel.clone());
    }
    let running = Running(job.0.clone());
    blocking(move || {
        let scanned = store.scan(
            || cancel.load(Ordering::Relaxed),
            |value| {
                let _ = progress.send(value);
            },
        )?;
        // Synchronize the cancel-vs-commit decision. Cancellation is cooperative.
        let active = running
            .0
            .lock()
            .map_err(|_| "Состояние индекса недоступно.")?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Индексация отменена. Предыдущий индекс сохранён.".into());
        }
        let result = store.commit(scanned);
        drop(active);
        result
    })
    .await
}

#[tauri::command]
pub(crate) fn automation_cancel_index(job: State<'_, IndexJob>) -> Result<(), String> {
    if let Some(cancel) = &*job.0.lock().map_err(|_| "Состояние индекса недоступно.")?
    {
        cancel.store(true, Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn automation_replays(
    offset: Option<usize>,
    app: AppHandle,
) -> Result<Vec<Replay>, String> {
    let store = store(&app)?;
    blocking(move || store.replays(offset.unwrap_or_default())).await
}

#[tauri::command]
pub(crate) async fn automation_read_replay(id: String, app: AppHandle) -> Result<Response, String> {
    let store = store(&app)?;
    blocking(move || store.replay(&id).map(Response::new)).await
}

#[tauri::command]
pub(crate) async fn automation_read_map(hash: String, app: AppHandle) -> Result<Response, String> {
    let store = store(&app)?;
    blocking(move || store.map(&hash).map(Response::new)).await
}

#[tauri::command]
pub(crate) async fn automation_resolve_map(
    header: Vec<u8>,
    app: AppHandle,
) -> Result<Response, String> {
    if header.len() != 39 {
        return Err("Для поиска карты требуется заголовок .osr.".into());
    }
    let hash = replay_automation::replay_hash(&header)?;
    let store = store(&app)?;
    blocking(move || {
        store
            .map(&hash)
            .or_else(|error| crate::gameplay::lazer_file(&hash, None).ok_or(error))
            .map(Response::new)
    })
    .await
}

#[tauri::command]
pub(crate) async fn automation_audio(
    hash: String,
    filename: String,
    app: AppHandle,
) -> Result<Response, String> {
    let store = store(&app)?;
    blocking(move || {
        store
            .audio(&hash, &filename)
            .or_else(|error| crate::gameplay::lazer_file(&hash, Some(&filename)).ok_or(error))
            .map(Response::new)
    })
    .await
}

// Binary records: little-endian candidate index, byte length, encoded audio.
#[tauri::command]
pub(crate) async fn map_samples(
    hash: String,
    names: Vec<String>,
    app: AppHandle,
) -> Result<Response, String> {
    if names.len() > 256 || names.iter().any(|n| n.len() > 256) {
        return Err("Слишком много звуков".into());
    }
    let store = store(&app)?;
    blocking(move || {
        let mut bytes = Vec::new();
        let mut realm = None;
        for (i, name) in names.iter().enumerate() {
            let name = name.to_lowercase();
            if ![".wav", ".ogg", ".mp3"]
                .iter()
                .any(|ext| name.ends_with(ext))
            {
                continue;
            }
            let sample = store.sample(&hash, &name).or_else(|| {
                let files = realm
                    .get_or_insert_with(|| crate::gameplay::lazer_files(&hash))
                    .as_ref()?;
                replay_automation::lazer_sample(&hash, &files.map_path, files.samples.get(&name)?)
            });
            if let Some(audio) = sample {
                if bytes.len() + audio.len() > 16 * 1024 * 1024 {
                    break;
                }
                bytes.extend_from_slice(&(i as u32).to_le_bytes());
                bytes.extend_from_slice(&(audio.len() as u32).to_le_bytes());
                bytes.extend(audio);
            }
        }
        Ok(Response::new(bytes))
    })
    .await
}

// Background imports never touch SharedCoach or the active playback workspace.
#[tauri::command]
pub(crate) async fn automation_import_batch(
    ids: Vec<String>,
    progress: Channel<BatchProgress>,
    app: AppHandle,
    job: State<'_, BatchJob>,
) -> Result<BatchProgress, String> {
    use std::collections::HashSet;
    if ids.is_empty()
        || ids.len() > 16
        || ids
            .iter()
            .any(|id| id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()))
        || ids.iter().collect::<HashSet<_>>().len() != ids.len()
    {
        return Err("Выберите от 1 до 16 разных реплеев из индекса.".into());
    }
    let store = store(&app)?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut active = job.0.lock().map_err(|_| "Состояние импорта недоступно.")?;
        if active.is_some() {
            return Err("Пакетный импорт уже выполняется.".into());
        }
        *active = Some(cancel.clone());
    }
    let running = Running(job.0.clone());
    blocking(move || {
        let summary = run_batch(
            &ids,
            &cancel,
            |id| {
                let replay = store.replay(id)?;
                let hash = replay_automation::replay_hash(&replay)?;
                let map = store.map(&hash)?;
                let inputs = crate::import::cache::Inputs::new(&replay, &map)?;
                let mut library = crate::replay_library::open_library(&app)?;
                let resolution = inputs.gameplay(Some(&library), &cancel)?;
                // Also synchronize cancellation with the final commit decision.
                let active = running
                    .0
                    .lock()
                    .map_err(|_| "Состояние импорта недоступно.")?;
                if cancel.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                crate::replay_library::persist_import(&mut library, &inputs, &resolution)?;
                drop(active);
                Ok::<bool, String>(true)
            },
            |value| {
                let _ = progress.send(value);
            },
        );
        Ok(summary)
    })
    .await
}

#[tauri::command]
pub(crate) fn automation_cancel_batch(job: State<'_, BatchJob>) -> Result<(), String> {
    if let Some(cancel) = &*job.0.lock().map_err(|_| "Состояние импорта недоступно.")?
    {
        cancel.store(true, Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(test)]
mod batch_tests {
    use super::*;

    #[test]
    fn batch_continues_after_failure_and_reports_partial_success() {
        let cancel = AtomicBool::new(false);
        let ids = vec!["one".into(), "broken".into(), "three".into()];
        let mut visited = Vec::new();
        let mut updates = Vec::new();
        let summary = run_batch(
            &ids,
            &cancel,
            |id| {
                visited.push(id.to_owned());
                if id == "broken" {
                    Err("missing map".into())
                } else {
                    Ok(true)
                }
            },
            |progress| updates.push(progress.completed),
        );
        assert_eq!(visited, ids);
        assert_eq!(
            (summary.completed, summary.succeeded, summary.failed),
            (3, 2, 1)
        );
        assert_eq!(summary.last_error.as_deref(), Some("missing map"));
        assert!(!summary.cancelled);
        assert_eq!(updates, vec![0, 1, 2, 3, 3]);
    }

    #[test]
    fn cancellation_during_item_does_not_count_it_or_start_next() {
        let cancel = AtomicBool::new(false);
        let ids = vec!["one".into(), "two".into(), "three".into()];
        let mut visited = Vec::new();
        let summary = run_batch(
            &ids,
            &cancel,
            |id| {
                visited.push(id.to_owned());
                if id == "two" {
                    cancel.store(true, Ordering::Relaxed);
                    Ok(false) // Simulates cancellation before this item's commit.
                } else {
                    Ok(true)
                }
            },
            |_| {},
        );
        assert_eq!(visited, vec!["one", "two"]);
        assert_eq!(
            (summary.completed, summary.succeeded, summary.failed),
            (1, 1, 0)
        );
        assert!(summary.cancelled);
    }
}
