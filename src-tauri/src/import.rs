use rosu_map::{
    section::{general::GameMode as MapMode, hit_objects::HitObjectKind},
    Beatmap,
};
use rosu_replay::{GameMode, Replay, ReplayEvent};
use serde::{Deserialize, Serialize};
use std::io::Read;

#[path = "import/analytics.rs"]
mod analytics;
#[path = "import/cache.rs"]
pub(crate) mod cache;
pub use analytics::evidence::{
    CoachContext, CoachEvidenceSource, CoachScope, MAX_COACH_CONTEXT_BYTES,
};
#[cfg(feature = "e2e-tests")]
pub(crate) use analytics::ANALYSIS_RUNS;

// The custom deserializers resolve only compile-time literals. Avoid serde's
// implicit borrowing of direct &'static str fields.
type StaticLabel = &'static str;

const MAX_REPLAY_BYTES: usize = 8 * 1024 * 1024;
const MAX_MAP_BYTES: usize = 4 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 16 * 1024;
const MAX_OBJECTS: usize = 100_000;

#[derive(Serialize, Deserialize)]
pub struct PlaybackData {
    contract_version: u8,
    pub(crate) player: String,
    pub(crate) map_title: String,
    pub(crate) beatmap_hash: String,
    pub(crate) mods: u32,
    pub(crate) played_at_ms: i64,
    pub(crate) client_version: u32,
    clock_rate: f64,
    circle_size: f32,
    approach_rate: f32,
    audio_filename: String,
    #[serde(deserialize_with = "cache::bounded::<_, _, { cache::MAX_FRAMES }>")]
    frames: Vec<Frame>,
    #[serde(deserialize_with = "cache::bounded::<_, _, { MAX_OBJECTS }>")]
    objects: Vec<Object>,
    duration_ms: f64,
    #[serde(deserialize_with = "cache::bounded::<_, _, { cache::MAX_FRAMES * 4 }>")]
    input_events: Vec<InputEventDto>,
    pub(crate) analytics: analytics::Report,
}
impl PlaybackData {
    pub fn coach_evidence(&self) -> CoachEvidenceSource {
        CoachEvidenceSource::from_analytics(
            &self.analytics,
            &self.objects,
            &self.frames,
            self.duration_ms,
            self.mods,
            analytics::evidence::CoachDifficulty {
                circle_size: self.circle_size,
                approach_rate: self.approach_rate,
            },
        )
    }
}

#[derive(Serialize, Deserialize)]
struct InputEventDto {
    frame_index: usize,
    time_ms: f64,
    #[serde(deserialize_with = "cache::input_key::one")]
    key: StaticLabel,
    #[serde(deserialize_with = "cache::input_edge::one")]
    edge: StaticLabel,
}
#[derive(Serialize, Deserialize)]
struct Frame {
    time_ms: i64,
    x: f32,
    y: f32,
    keys: u32,
}
#[derive(Serialize, Deserialize)]
struct Object {
    time_ms: f64,
    x: f32,
    y: f32,
    #[serde(deserialize_with = "cache::object_kind::one")]
    kind: StaticLabel,
    end_time_ms: Option<f64>,
    combo_number: u32,
    #[serde(deserialize_with = "cache::bounded::<_, _, { cache::MAX_PATH_POINTS }>")]
    path: Vec<Point>,
    spans: u32,
}
#[derive(Serialize, Deserialize)]
struct Point {
    x: f32,
    y: f32,
}

fn clock_rate(mods: u32) -> Result<f64, String> {
    // Reject mode-specific, unknown, and geometry-changing mods we cannot represent.
    const ALLOWED: u32 = (1 << 0)
        | (1 << 1)
        | (1 << 3)
        | (1 << 4)
        | (1 << 5)
        | (1 << 6)
        | (1 << 8)
        | (1 << 9)
        | (1 << 10)
        | (1 << 12)
        | (1 << 14)
        | (1 << 29);
    if mods & !ALLOWED != 0 {
        return Err("Unsupported replay mods".into());
    }
    if mods & (1 << 1) != 0 && mods & (1 << 4) != 0 {
        return Err("Conflicting difficulty mods".into());
    }
    let fast = mods & ((1 << 6) | (1 << 9)) != 0;
    let slow = mods & (1 << 8) != 0;
    if fast && slow {
        return Err("Conflicting replay speed mods".into());
    }
    Ok(if fast {
        1.5
    } else if slow {
        0.75
    } else {
        1.0
    })
}

// The upstream parser attempts to parse life-bar samples as integer timestamps,
// but stable replays may contain fractional timestamps. This field is not part of
// playback; omit it before parsing while retaining the rest of the wire data.
fn without_life_bar(bytes: &[u8]) -> Result<Vec<u8>, String> {
    fn skip_string(bytes: &[u8], offset: &mut usize) -> Result<(), String> {
        let marker = *bytes.get(*offset).ok_or("Truncated replay header")?;
        *offset += 1;
        if marker == 0 {
            return Ok(());
        }
        if marker != 0x0b {
            return Err("Invalid replay string".into());
        }
        let mut len = 0usize;
        let mut shift = 0;
        loop {
            let byte = *bytes.get(*offset).ok_or("Truncated replay string")?;
            *offset += 1;
            if shift >= usize::BITS || (byte as usize & 127) > (usize::MAX >> shift) {
                return Err("Invalid replay string length".into());
            }
            len |= (byte as usize & 127) << shift;
            if byte & 128 == 0 {
                break;
            }
            shift += 7;
        }
        *offset = offset
            .checked_add(len)
            .filter(|end| *end <= bytes.len())
            .ok_or("Truncated replay string")?;
        Ok(())
    }
    let mut offset = 5;
    for _ in 0..3 {
        skip_string(bytes, &mut offset)?;
    }
    offset = offset
        .checked_add(23)
        .filter(|end| *end <= bytes.len())
        .ok_or("Truncated replay header")?;
    let start = offset;
    skip_string(bytes, &mut offset)?;
    // Validate every compressed block with the same concatenation semantics as
    // rosu-replay before it creates an unlimited-memory decoder.
    let version = u32::from_le_bytes(bytes[1..5].try_into().unwrap());
    let mut block = offset.checked_add(8).ok_or("Truncated replay")?;
    fn validate_block(bytes: &[u8], offset: &mut usize, frames: bool) -> Result<(), String> {
        let len_end = offset.checked_add(4).ok_or("Truncated replay block")?;
        let len = u32::from_le_bytes(
            bytes
                .get(*offset..len_end)
                .ok_or("Truncated replay block")?
                .try_into()
                .unwrap(),
        ) as usize;
        let end = len_end
            .checked_add(len)
            .filter(|end| *end <= bytes.len())
            .ok_or("Truncated replay block")?;
        let stream = liblzma::stream::Stream::new_auto_decoder(
            64 * 1024 * 1024,
            liblzma::stream::CONCATENATED,
        )
        .map_err(|e| format!("Invalid replay compression: {e}"))?;
        let mut decoder = liblzma::read::XzDecoder::new_stream(&bytes[len_end..end], stream)
            .take(16 * 1024 * 1024 + 1);
        let mut output = Vec::new();
        decoder
            .read_to_end(&mut output)
            .map_err(|e| format!("Invalid or oversized replay compression: {e}"))?;
        if output.len() > 16 * 1024 * 1024 {
            return Err("Replay decoded data exceeds limit".into());
        }
        if frames {
            let data = std::str::from_utf8(&output).map_err(|_| "Invalid replay frame encoding")?;
            let data = data.trim_end_matches(',');
            if !data.is_empty() && data.split(',').any(|frame| frame.split('|').count() != 4) {
                return Err("Invalid replay frame record".into());
            }
        }
        *offset = end;
        Ok(())
    }
    validate_block(bytes, &mut block, true)?;
    if version >= 30000001 {
        block = block
            .checked_add(8)
            .filter(|end| *end <= bytes.len())
            .ok_or("Truncated replay ID")?;
        if block < bytes.len() {
            validate_block(bytes, &mut block, false)?;
        }
    }
    let mut result = Vec::with_capacity(bytes.len());
    result.extend_from_slice(&bytes[..start]);
    result.push(0);
    result.extend_from_slice(&bytes[offset..]);
    Ok(result)
}

pub fn import(replay_bytes: &[u8], map_bytes: &[u8]) -> Result<PlaybackData, String> {
    if replay_bytes.is_empty()
        || replay_bytes.len() > MAX_REPLAY_BYTES
        || map_bytes.is_empty()
        || map_bytes.len() > MAX_MAP_BYTES
    {
        return Err("Input is empty or exceeds the size limit".into());
    }
    // rosu-replay defaults unknown mode bytes to standard, so check the wire byte first.
    if replay_bytes[0] != 0 {
        return Err("Only osu!standard replays are supported".into());
    }
    let text = std::str::from_utf8(map_bytes).map_err(|_| "Beatmap must be UTF-8")?;
    if text.lines().any(|line| line.len() > MAX_LINE_BYTES) {
        return Err("Beatmap line exceeds the size limit".into());
    }
    // Limit expensive slider node allocations prior to parsing untrusted map data.
    let mut in_objects = false;
    let mut count = 0usize;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_objects = line == "[HitObjects]";
            continue;
        }
        if !in_objects || line.is_empty() || line.starts_with("//") {
            continue;
        }
        count += 1;
        if count > MAX_OBJECTS {
            return Err("Too many hit objects".into());
        }
        let fields: Vec<_> = line.split(',').take(8).collect();
        if fields.len() < 5 {
            return Err("Invalid hit object".into());
        }
        let kind: u32 = fields[3].parse().map_err(|_| "Invalid hit object type")?;
        if kind & 2 != 0 {
            let curve = fields.get(5).ok_or("Invalid slider")?;
            if !matches!(curve.split('|').next(), Some("L" | "B" | "P" | "C")) {
                return Err("Unsupported slider curve".into());
            }
            if curve.split('|').count() > 128 {
                return Err("Too many slider control points".into());
            }
            let length: f64 = fields
                .get(7)
                .ok_or("Invalid slider length")?
                .parse()
                .map_err(|_| "Invalid slider length")?;
            if !length.is_finite() || !(0.0..=100_000.0).contains(&length) {
                return Err("Slider length exceeds limit".into());
            }
            for point in curve.split('|').skip(1) {
                let (x, y) = point
                    .split_once(':')
                    .ok_or("Invalid slider control point")?;
                for coordinate in [x, y] {
                    let value: f32 = coordinate
                        .parse()
                        .map_err(|_| "Invalid slider control point")?;
                    if !value.is_finite() || value.abs() > 100_000.0 {
                        return Err("Slider control point exceeds limit".into());
                    }
                }
            }
            let spans: u32 = fields
                .get(6)
                .ok_or("Invalid slider")?
                .parse()
                .map_err(|_| "Invalid slider repeats")?;
            if spans == 0 || spans > 100 {
                return Err("Slider repeat count exceeds limit".into());
            }
        }
    }
    let sanitized_replay = without_life_bar(replay_bytes)?;
    let replay =
        Replay::from_bytes(&sanitized_replay).map_err(|e| format!("Invalid replay: {e}"))?;
    if replay.mode != GameMode::Std {
        return Err("Only osu!standard replays are supported".into());
    }
    let is_lazer = replay.is_lazer();
    let mods = if is_lazer {
        let score = replay
            .lazer_score_info
            .as_ref()
            .ok_or("Lazer replays require explicit score information")?;
        let bits = score.mods.checked_bits().ok_or("Unsupported lazer mods")?;
        for game_mod in score.mods.iter() {
            let config = serde_json::to_value(game_mod).map_err(|error| error.to_string())?;
            if config.get("settings").is_some() {
                return Err("Custom lazer mod settings are unsupported in playback".into());
            }
        }
        bits
    } else {
        replay.mods.0
    };
    let hash = format!("{:x}", md5::compute(map_bytes));
    if !replay.beatmap_hash.eq_ignore_ascii_case(&hash) {
        return Err("Replay beatmap hash does not match the selected map".into());
    }
    let rate = clock_rate(mods)?;
    let map = Beatmap::from_bytes(map_bytes).map_err(|e| format!("Invalid beatmap: {e}"))?;
    if map.mode != MapMode::Osu {
        return Err("Only osu!standard beatmaps are supported".into());
    }
    if map.audio_file.trim().is_empty()
        || map.title.trim().is_empty()
        || map.hit_objects.is_empty()
        || map.hit_objects.len() != count
    {
        return Err("Beatmap is missing required metadata or contains invalid hit objects".into());
    }
    let mut time = 0i64;
    let mut frames = Vec::with_capacity(replay.replay_data.len());
    for event in replay.replay_data {
        let ReplayEvent::Osu(frame) = event else {
            return Err("Unexpected replay frame mode".into());
        };
        if (is_lazer && frame.time_delta < 0 && !frames.is_empty())
            || !frame.x.is_finite()
            || !frame.y.is_finite()
        {
            return Err("Invalid replay frame".into());
        }
        time = time
            .checked_add(i64::from(frame.time_delta))
            .ok_or("Replay time overflow")?;
        frames.push(Frame {
            time_ms: time,
            x: frame.x,
            y: frame.y,
            keys: frame.keys.0,
        });
    }
    if !is_lazer {
        // Match timestamp cleanup in the pinned osu! LegacyScoreDecoder.
        // https://github.com/ppy/osu/blob/95df2fd0baece0fb5a51e7d7b95cdcf2f3d0ffbc/osu.Game/Scoring/Legacy/LegacyScoreDecoder.cs#L339-L375
        if frames.len() >= 2 && frames[1].time_ms < frames[0].time_ms {
            frames[1].time_ms = frames[0].time_ms;
            frames[0].time_ms = 0;
        }
        if frames.len() >= 3 && frames[0].time_ms > frames[2].time_ms {
            frames[0].time_ms = frames[2].time_ms;
            frames[1].time_ms = frames[2].time_ms;
        }
        let mut index = 0;
        let mut previous_time = i64::MIN;
        frames.retain(|frame| {
            let skip_marker = index < 2 && frame.x == 256.0 && frame.y == -500.0;
            index += 1;
            if skip_marker || frame.time_ms < previous_time {
                return false;
            }
            previous_time = frame.time_ms;
            true
        });
    }
    if frames.is_empty() {
        return Err("Replay contains no frames".into());
    }
    if !map.circle_size.is_finite() || !map.approach_rate.is_finite() {
        return Err("Invalid difficulty".into());
    }
    let difficulty_multiplier = if mods & (1 << 4) != 0 {
        1.4
    } else if mods & (1 << 1) != 0 {
        0.5
    } else {
        1.0
    };
    // Hard Rock applies a separate multiplier to circle size.
    let cs_multiplier = if mods & (1 << 4) != 0 {
        1.3
    } else {
        difficulty_multiplier
    };
    let circle_size = (map.circle_size * cs_multiplier).clamp(0.0, 10.0);
    let approach_rate = (map.approach_rate * difficulty_multiplier).clamp(0.0, 10.0);
    let analysis_context = analytics::Context {
        client_version: replay.game_version,
        is_lazer,
        no_mod: mods == 0,
        clock_rate: rate,
        effective_cs: circle_size,
        rules: replay_telemetry::lazer::NoMod {
            map_format: map.format_version,
            cs: map.circle_size,
            ar: map.approach_rate,
            od: map.overall_difficulty,
            stack_leniency: map.stack_leniency,
        },
    };
    let tempos: Vec<_> = map
        .control_points
        .timing_points
        .iter()
        .map(|t| replay_telemetry::patterns::TempoPoint {
            time_ms: t.time,
            beat_length_ms: t.beat_len,
        })
        .collect();
    let mut combo_number = 0u32;
    let mut total_path_points = 0usize;
    let mut objects = Vec::with_capacity(map.hit_objects.len());
    let mut duration_ms = frames.last().unwrap().time_ms as f64;
    for mut object in map.hit_objects {
        combo_number = if object.new_combo() || combo_number == 0 {
            1
        } else {
            combo_number + 1
        };
        let (kind, pos) = match &object.kind {
            HitObjectKind::Circle(o) => ("circle", o.pos),
            HitObjectKind::Slider(o) => ("slider", o.pos),
            HitObjectKind::Spinner(o) => ("spinner", o.pos),
            HitObjectKind::Hold(_) => return Err("Unsupported hold object".into()),
        };
        let end = if kind == "circle" {
            None
        } else {
            Some(object.end_time())
        };
        if !object.start_time.is_finite()
            || !pos.x.is_finite()
            || !pos.y.is_finite()
            || end.is_some_and(|end| !end.is_finite() || end < object.start_time)
        {
            return Err("Invalid hit object timing or position".into());
        }
        duration_ms = duration_ms.max(end.unwrap_or(object.start_time));
        // Hard Rock mirrors map geometry vertically; replay coordinates are already transformed.
        let y = if mods & (1 << 4) != 0 {
            384.0 - pos.y
        } else {
            pos.y
        };
        // rosu-map flattens curves and adjusts their lengths to the declared pixel length.
        let (path, spans) = if let HitObjectKind::Slider(slider) = &mut object.kind {
            let points = slider.path.curve().path();
            total_path_points = total_path_points
                .checked_add(points.len())
                .ok_or("Slider path limit exceeded")?;
            if points.is_empty() || total_path_points > cache::MAX_PATH_POINTS {
                return Err("Slider path limit exceeded".into());
            }
            let mut path = Vec::with_capacity(points.len());
            for point in points {
                let x = pos.x + point.x;
                let py = pos.y + point.y;
                let y = if mods & (1 << 4) != 0 { 384.0 - py } else { py };
                if !x.is_finite() || !y.is_finite() {
                    return Err("Invalid slider geometry".into());
                }
                path.push(Point { x, y });
            }
            (path, slider.span_count() as u32)
        } else {
            (Vec::new(), 1)
        };
        objects.push(Object {
            time_ms: object.start_time,
            x: pos.x,
            y,
            kind,
            end_time_ms: end,
            combo_number,
            path,
            spans,
        });
    }
    // Analyze original snapshots once, independent of render FPS and interpolation.
    let raw: Vec<_> = frames
        .iter()
        .map(|f| replay_telemetry::Frame {
            time_ms: f.time_ms as f64,
            x: f.x as f64,
            y: f.y as f64,
            keys: f.keys,
        })
        .collect();
    let input = replay_telemetry::analyze_input(&raw).ok_or("Invalid raw replay frames")?;
    let analysis_objects: Vec<_> = objects
        .iter()
        .map(|object| {
            use replay_telemetry::{lazer::Kind, Point};
            let kind = match object.kind {
                "circle" => Kind::Circle,
                "slider" => Kind::Slider,
                _ => Kind::Spinner,
            };
            let head = Point {
                x: f64::from(object.x),
                y: f64::from(object.y),
            };
            let tail = if kind == Kind::Slider && object.spans % 2 == 1 {
                object
                    .path
                    .last()
                    .map(|p| Point {
                        x: f64::from(p.x),
                        y: f64::from(p.y),
                    })
                    .expect("validated slider path must have an endpoint")
            } else {
                head
            };
            replay_telemetry::lazer::Object {
                kind,
                time_ms: object.time_ms,
                end_ms: object.end_time_ms.unwrap_or(object.time_ms),
                head,
                tail,
            }
        })
        .collect();
    let analytics = analytics::analyze(&raw, &analysis_objects, &tempos, &input, analysis_context);
    // Apply the same validated lazer stacking used by analytics to playback.
    // Unsupported formats and stable rules keep their original coordinates.
    if analysis_context.is_lazer && mods == 0 {
        if let Ok(geometry) = replay_telemetry::lazer::stack_geometry(&analysis_objects, analysis_context.rules) {
            for (object, stacked) in objects.iter_mut().zip(geometry) {
                let dx = stacked.center.x as f32 - object.x;
                let dy = stacked.center.y as f32 - object.y;
                object.x += dx;
                object.y += dy;
                for point in &mut object.path {
                    point.x += dx;
                    point.y += dy;
                }
            }
        }
    }
    let input_events = input
        .events
        .into_iter()
        .map(|e| InputEventDto {
            frame_index: e.frame_index,
            time_ms: e.time_ms,
            key: match e.key {
                replay_telemetry::Key::M1 => "M1",
                replay_telemetry::Key::M2 => "M2",
                replay_telemetry::Key::K1 => "K1",
                replay_telemetry::Key::K2 => "K2",
            },
            edge: match e.edge {
                replay_telemetry::Edge::Press => "press",
                replay_telemetry::Edge::Release => "release",
            },
        })
        .collect();
    Ok(PlaybackData {
        contract_version: 2,
        player: replay.username,
        map_title: map.title,
        beatmap_hash: hash,
        mods,
        played_at_ms: replay.timestamp.timestamp_millis(),
        client_version: replay.game_version,
        clock_rate: rate,
        circle_size,
        approach_rate,
        audio_filename: map.audio_file,
        frames,
        objects,
        duration_ms,
        input_events,
        analytics,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speed_mods_are_explicit() {
        assert_eq!(clock_rate(0).unwrap(), 1.0);
        assert_eq!(clock_rate(1 << 6).unwrap(), 1.5);
        assert_eq!(clock_rate((1 << 6) | (1 << 9)).unwrap(), 1.5);
        assert_eq!(clock_rate(1 << 8).unwrap(), 0.75);
        assert!(clock_rate((1 << 6) | (1 << 8)).is_err());
        assert!(clock_rate(1 << 30).is_err());
    }
    #[test]
    fn malformed_and_oversized_inputs_fail_closed() {
        assert!(import(&[], b"x").is_err());
        assert!(import(&[1], b"x").is_err());
        assert!(import(&[0], &vec![b'x'; MAX_MAP_BYTES + 1]).is_err());
        assert!(import(&[0], b"[HitObjects]\n1,2,3,2,0,L|2:2,999999,100\n").is_err());
    }
}

#[cfg(test)]
mod fixture_tests {
    use super::*;
    const MAP: &[u8] = include_bytes!("../tests/fixtures/synthetic.osu");
    const REPLAY: &[u8] = include_bytes!("../tests/fixtures/synthetic.osr");
    #[test]
    fn reference_mod_combinations_use_one_difficulty_and_clock_transform() {
        let fixtures: serde_json::Value = serde_json::from_str(include_str!("../../tests/reference/osu-standard.json")).unwrap();
        let vectors = fixtures["independentVectors"]["difficultyAndMods"].as_array().unwrap();
        let base = vectors.iter().find(|v| v["id"] == "base-od5").unwrap();
        let cs = base["input"]["cs"].as_f64().unwrap() as f32;
        let ar = base["input"]["ar"].as_f64().unwrap() as f32;
        let map = String::from_utf8(MAP.to_vec()).unwrap().replace("SliderMultiplier:", &format!("CircleSize:{cs}\nApproachRate:{ar}\nSliderMultiplier:"));
        for (mods, expected_cs, expected_ar, expected_rate) in [
            (0u32, 5.0, 8.0, 1.0), (1 << 4, 6.5, 10.0, 1.0),
            (1 << 1, 2.5, 4.0, 1.0), ((1 << 4) | (1 << 6), 6.5, 10.0, 1.5),
            ((1 << 1) | (1 << 8), 2.5, 4.0, 0.75), ((1 << 6) | (1 << 9), 5.0, 8.0, 1.5),
        ] {
            let mut replay = Replay::from_bytes(REPLAY).unwrap();
            replay.beatmap_hash = format!("{:x}", md5::compute(map.as_bytes()));
            replay.mods.0 = mods;
            let result = import(&replay.pack().unwrap(), map.as_bytes()).unwrap();
            assert!((result.circle_size - expected_cs).abs() < 0.0001);
            assert!((result.approach_rate - expected_ar).abs() < 0.0001);
            assert_eq!(result.clock_rate, expected_rate);
            assert_eq!(result.objects[0].time_ms, 1000.0);
        }
    }
    #[test]
    fn stable_normalizes_initial_negative_deltas() {
        let mut replay = Replay::from_bytes(REPLAY).unwrap();
        let ReplayEvent::Osu(first) = &mut replay.replay_data[0] else {
            panic!("expected osu")
        };
        first.time_delta = -100;
        let bytes = replay.pack().unwrap();
        let imported = import(&bytes, MAP).unwrap();
        assert_eq!(imported.frames[0].time_ms, -100);
        let ReplayEvent::Osu(second) = &mut replay.replay_data[1] else {
            panic!("expected osu")
        };
        second.time_delta = -1;
        let data = import(&replay.pack().unwrap(), MAP).unwrap();
        assert!(data.frames.windows(2).all(|w| w[0].time_ms <= w[1].time_ms));
    }

    #[test]
    fn speed_and_hard_rock_change_rate_and_geometry_not_frame_times() {
        let mut replay = REPLAY.to_vec();
        // Fixture has three short osu strings; mods follow six counts, score,
        // combo, and perfect flag.
        let mods_offset = 5 + (2 + 32) + (2 + 16) + (2 + 6) + 23 - 4;
        replay[mods_offset..mods_offset + 4]
            .copy_from_slice(&((1u32 << 6) | (1 << 4)).to_le_bytes());
        let data = import(&replay, MAP).unwrap();
        assert_eq!(data.clock_rate, 1.5);
        assert_eq!(data.circle_size, 6.5);
        assert_eq!(data.approach_rate, 7.0);
        assert_eq!(data.frames[1].time_ms, 125);
        assert_eq!(data.objects[1].time_ms, 2000.0);
        assert_eq!(data.objects[1].y, 256.0);
        assert_eq!(data.objects[1].path[0].y, 256.0);
        assert_eq!(data.objects[1].path.last().unwrap().x, 268.0);
    }

    #[test]
    fn rejects_lzma_dictionary_and_output_bombs_before_parser() {
        use std::io::Write;
        let mut oversized_dictionary = REPLAY.to_vec();
        oversized_dictionary[102..106].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(without_life_bar(&oversized_dictionary).is_err());

        let mut encoder = liblzma::write::XzEncoder::new(Vec::new(), 1);
        encoder
            .write_all(&vec![b'a'; 16 * 1024 * 1024 + 1])
            .unwrap();
        let compressed = encoder.finish().unwrap();
        let mut bomb = REPLAY[..97].to_vec();
        bomb.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        bomb.extend_from_slice(&compressed);
        bomb.extend_from_slice(&[0; 8]);
        assert!(without_life_bar(&bomb)
            .unwrap_err()
            .contains("exceeds limit"));
    }

    #[test]
    fn rejects_frame_records_upstream_would_skip() {
        use std::io::Write;
        let mut encoder = liblzma::write::XzEncoder::new(Vec::new(), 1);
        encoder.write_all(b"100|1|2|0,malformed,25|2|3|0,").unwrap();
        let compressed = encoder.finish().unwrap();
        let mut replay = REPLAY[..97].to_vec();
        replay.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        replay.extend_from_slice(&compressed);
        replay.extend_from_slice(&[0; 8]);
        assert!(without_life_bar(&replay)
            .unwrap_err()
            .contains("frame record"));
    }

    #[test]
    fn slider_repeats_and_length_correction_are_preserved() {
        let map = String::from_utf8(MAP.to_vec())
            .unwrap()
            .replace("L|268:128,1,140", "L|268:128,2,70");
        let mut replay = REPLAY.to_vec();
        replay[7..39].copy_from_slice(format!("{:x}", md5::compute(map.as_bytes())).as_bytes());
        let data = import(&replay, map.as_bytes()).unwrap();
        let slider = &data.objects[1];
        assert_eq!(slider.spans, 2);
        assert_eq!(slider.end_time_ms, Some(2500.0));
        assert_eq!(slider.path.last().unwrap().x, 198.0);
    }

    #[test]
    fn synthetic_replay_and_map_are_parsed_in_map_time() {
        let data = import(REPLAY, MAP).unwrap();
        assert_eq!(data.player, "Synthetic Player");
        assert_eq!(data.frames.len(), 2);
        assert_eq!(data.frames[0].time_ms, 100);
        assert_eq!(data.frames[1].time_ms, 125);
        assert_eq!(data.frames[1].keys, 5);
        assert_eq!(data.objects.len(), 3);
        assert_eq!(data.contract_version, 2);
        assert_eq!(data.objects[1].kind, "slider");
        assert_eq!(data.objects[1].spans, 1);
        assert_eq!(data.objects[1].combo_number, 2);
        assert_eq!(data.objects[1].path[0].x, 128.0);
        assert_eq!(data.objects[1].path.last().unwrap().x, 268.0);
        assert!(data.objects[0].path.is_empty());
        assert!((data.objects[1].end_time_ms.unwrap() - 2500.0).abs() < 0.001);
        assert_eq!(data.duration_ms, 4000.0);
        let mut changed = MAP.to_vec();
        changed.push(b' ');
        assert!(import(REPLAY, &changed).err().unwrap().contains("hash"));
    }
}
