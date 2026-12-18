use crate::import::{
    self,
    cache::{Inputs, Resolution},
};
use ::replay_library::{Library, ReplayMetadata};

// Bump for every change to stored analysis semantics, not just DTO shape.
pub(crate) const ANALYSIS_VERSION: &str = "analytics-2.1.0-ppy-2026.1204.0-v3";

pub(crate) fn report_json(playback: &import::PlaybackData) -> Result<String, String> {
    serde_json::to_string(&playback.analytics).map_err(|_| "Не удалось сохранить анализ.".into())
}

pub(crate) fn persist_import(
    library: &mut Library,
    inputs: &Inputs<'_>,
    resolution: &Resolution,
) -> Result<String, String> {
    let Resolution::Computed(playback) = resolution else {
        return Ok(inputs.key.replay_id().to_owned());
    };
    let client_version = playback.client_version;
    let metadata = ReplayMetadata {
        map_title: &playback.map_title,
        beatmap_hash: &playback.beatmap_hash,
        player: &playback.player,
        played_at_ms: playback.played_at_ms,
        mods: playback.mods,
        client_version,
        client: if client_version >= rosu_replay::Replay::FIRST_LAZER_VERSION {
            "lazer"
        } else {
            "stable"
        },
    };
    let (replay, map) = inputs.bytes();
    let id = library
        .store(
            replay,
            map,
            metadata,
            ANALYSIS_VERSION,
            &report_json(playback)?,
        )
        .map_err(|error| error.to_string())?;
    inputs.save(library, playback);
    Ok(id)
}
