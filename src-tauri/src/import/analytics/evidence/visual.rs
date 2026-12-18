//! Versioned, question-local choices. Values and action coordinates stay in
//! the native findings and the active playback, never in a model response.
use super::*;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visual {
    Timing,
    Analogue,
    Miss,
    Slider,
    Accuracy,
}

#[derive(Clone, Debug, Serialize)]
pub struct Population {
    source: &'static str,
    unit: &'static str,
    eligible: usize,
    measured: usize,
    excluded: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Catalog {
    version: u8,
    findings: [&'static str; 1],
    visuals: Vec<Visual>,
    populations: Vec<Population>,
    retests: Vec<&'static str>,
}

impl Catalog {
    pub(super) fn for_context(context: &CoachContext) -> Option<Self> {
        if context.contract_version != 4 || !context.entries.iter().any(|e| e.id == "focus") {
            return None;
        }
        let focus = &context.findings["focus"];
        let mut result = Self {
            version: 1,
            findings: ["focus"],
            visuals: vec![],
            populations: vec![],
            retests: vec![],
        };
        let mut add = |kind, source, unit, eligible: usize, measured: usize| {
            if measured > 0 && measured <= eligible {
                result.visuals.push(kind);
                result.populations.push(Population {
                    source,
                    unit,
                    eligible,
                    measured,
                    excluded: eligible - measured,
                    reason: (eligible != measured).then_some(if kind == Visual::Slider {
                        "unresolved_or_capped"
                    } else {
                        "no_offset"
                    }),
                });
            }
        };
        if let Some(total) = context.findings["accuracy"]["possible"].as_u64() {
            result.findings = ["accuracy"];
            add(
                Visual::Accuracy,
                "lazer_nm",
                "base_points",
                total as usize,
                total as usize,
            );
        } else if let Some(values) = focus["offset_ms"].as_array() {
            let n = values.len();
            if !(2..=16).contains(&n) || focus["grades"].as_array()?.len() != n {
                return None;
            }
            let measured = values.iter().filter(|v| v.is_number()).count();
            add(Visual::Timing, "engine_roots", "real_ms", n, measured);
            let other = &focus["comparison"];
            if measured > 0
                && other["count_300"] == n
                && other["offset_ms"]
                    .as_array()
                    .is_some_and(|v| v.len() == n && v.iter().all(Value::is_number))
            {
                add(Visual::Analogue, "selected_300", "real_ms", n, n);
            }
            if measured == n
                && context.status == "gameplay"
                && focus["bpm"].is_number()
                && focus["entry_ms"].as_f64().is_some_and(|v| v > 0.)
                && focus["late_100_run"][0].as_u64().is_some_and(|v| v > 1)
            {
                result.retests.push("entry");
            }
        } else if focus["index"].is_number() {
            if focus["grade"] == "miss" {
                if let Some(n) = focus["samples"]["sample_count"].as_f64() {
                    add(
                        Visual::Miss,
                        "recorded_samples",
                        "radii",
                        n as usize,
                        n as usize,
                    );
                }
            }
            if let Some(parts) = focus["parts"].as_array() {
                add(
                    Visual::Slider,
                    "engine_components",
                    "map_ms",
                    focus["component_count"].as_u64()? as usize,
                    parts.len(),
                );
            }
        }
        (!result.visuals.is_empty()).then_some(result)
    }
}

impl CoachEvidenceSource {
    pub(super) fn projection_hash(&self, map: &[u8]) -> String {
        // Struct fields, ordered event vectors and fixed label order. No paths,
        // database IDs, or timestamps of analysis enter this projection.
        let data = (
            1,
            crate::replay_library::ANALYSIS_VERSION,
            replay_library::replay_id(map),
            self,
        );
        replay_library::replay_id(&serde_json::to_vec(&data).expect("serializable projection"))
    }
}
