//! Local-only addresses and a single, explicitly selected later play.
use super::{blocking, directories, store, AppHandle, SharedCoach, State};
use crate::import::{cache::Inputs, CoachScope, MAX_COACH_CONTEXT_BYTES};
use replay_library::Library;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

const STALE: &str = "Попытка изменилась. Откройте разбор заново.";
const UNAVAILABLE: &str = "Сравнение требует двух согласованных отчётов lazer без модов.";

#[tauri::command]
pub(crate) async fn attempts(
    app: AppHandle,
    state: State<'_, SharedCoach>,
    original: String,
) -> Result<Vec<store::Candidate>, String> {
    super::still_active(&state, &original)?;
    let (_, path) = directories(&app)?;
    blocking(move || store::next_attempts(&path, &original)).await
}

// A library preview does not load a replay into Coach or run the comparison engine.
#[tauri::command]
pub(crate) async fn library_attempts(
    app: AppHandle,
    original: String,
) -> Result<Vec<store::Candidate>, String> {
    if original.len() != 64 || !original.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(STALE.to_owned());
    }
    let (_, path) = directories(&app)?;
    blocking(move || store::next_attempts(&path, &original)).await
}


#[tauri::command]
pub(crate) fn cancel_comparison(
    state: State<'_, SharedCoach>,
    token: String,
) -> Result<(), String> {
    let mut s = state.lock().map_err(|_| STALE)?;
    if let Some((_, cancel)) = s.comparison.take_if(|(key, _)| *key == token) {
        cancel.store(true, Ordering::Release);
    }
    Ok(())
}

#[derive(serde::Deserialize)]
pub(crate) struct Request {
    original: String,
    fingerprint: String,
    other: String,
    indices: [usize; 2],
    token: String,
}

impl Request {
    fn current(&self, s: &crate::CoachState) -> bool {
        s.replay_id.as_ref() == Some(&self.original)
            && s.source
                .as_ref()
                .is_some_and(|a| a.fingerprint == self.fingerprint)
    }

    fn read(&self, path: &std::path::Path, cancel: &AtomicBool) -> Result<Value, String> {
        let candidate = || {
            store::next_attempts(path, &self.original)?
                .into_iter()
                .find(|b| b.id == self.other)
                .ok_or_else(|| STALE.to_owned())
        };
        let b = candidate()?;
        let library = Library::reader(path).map_err(|_| STALE)?;
        let read = |id: &str| {
            let copies = library.copies(id).map_err(|_| STALE)?;
            let inputs = Inputs::new(&copies.replay, &copies.map)?;
            if inputs.key.replay_id() != id
                || inputs.key.map_digest() != b.digest
                || copies.map_digest != b.digest
            {
                return Err(STALE.to_owned());
            }
            let build = inputs.comparison_build()?;
            Ok((copies, build))
        };
        let (_, build) = read(&self.original)?;
        let (copies, other_build) = read(&self.other)?;
        if build != other_build {
            return Err("Версии клиента lazer отличаются.".into());
        }
        let inputs = Inputs::new(&copies.replay, &copies.map)?;
        let data = inputs.gameplay(Some(&library), cancel)?.into_playback();
        let other = data.coach_evidence().with_timing_points(&copies.map);
        let [first_index, last_index] = self.indices;
        let context = other.context_for_question(
            CoachScope::Pattern {
                first_index,
                last_index,
            },
            "стрим",
            MAX_COACH_CONTEXT_BYTES,
        )?;
        if context.status != "gameplay"
            || context.provenance.mods != 0
            || context.provenance.clock_rate != 1.0
            || context.provenance.client != "lazer"
            || data.played_at_ms != b.played_at_ms
        {
            return Err(UNAVAILABLE.into());
        }
        let series = &context.findings["focus"];
        if series["indices"] != json!(self.indices)
            || !series["offset_ms"].is_array()
            || candidate()? != b
        {
            return Err(STALE.into());
        }
        Ok(
            json!({"candidate":b,"original":self.original,"fingerprint":self.fingerprint,"otherFingerprint":other.fingerprint,"build":build,
            "series":{"indices":self.indices,"offset_ms":series["offset_ms"],"grades":series["grades"],"start_ms":series["start_ms"],"end_ms":series["end_ms"]}}),
        )
    }
}

#[tauri::command]
pub(crate) async fn compare_attempt(
    app: AppHandle,
    state: State<'_, SharedCoach>,
    request: Request,
) -> Result<Value, String> {
    let (_, path) = directories(&app)?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut s = state.lock().map_err(|_| STALE)?;
        if !request.current(&s) {
            return Err(STALE.into());
        }
        let [first, last] = request.indices;
        if !s
            .source
            .as_ref()
            .is_some_and(|a| a.can_compare_stream(first, last))
        {
            return Err(UNAVAILABLE.into());
        }
        if let Some((_, old)) = s
            .comparison
            .replace((request.token.clone(), cancel.clone()))
        {
            old.store(true, Ordering::Release)
        }
    }
    let worker = cancel.clone();
    let (request, result) = blocking(move || {
        let result = request.read(&path, &worker);
        Ok((request, result))
    })
    .await?;
    let mut s = state.lock().map_err(|_| STALE)?;
    if cancel.load(Ordering::Acquire)
        || !request.current(&s)
        || !s
            .comparison
            .as_ref()
            .is_some_and(|(_, current)| Arc::ptr_eq(current, &cancel))
    {
        return Err(STALE.into());
    }
    s.comparison = None;
    result
}
