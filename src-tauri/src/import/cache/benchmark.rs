//! Opt-in native backend benchmark. No UI, external model, or user DB.
use super::*;
use std::{path::Path, process::Command, time::Instant};

fn reopen(path: &Path, id: &str, cached: bool) {
    let library = Library::open(path).unwrap();
    let copies = library.copies(id).unwrap();
    let playback = if cached {
        let inputs = Inputs::new(&copies.replay, &copies.map).unwrap();
        assert_eq!(inputs.key.replay_id(), id);
        assert_eq!(inputs.key.map_digest(), copies.map_digest);
        inputs
            .resolve_with(Some(&library), |_, _| panic!("expected a cache hit"))
            .unwrap()
            .into_playback()
    } else {
        // Pre-cache path: same SQLite copies, same engine and evidence builder.
        let data = crate::import::import(&copies.replay, &copies.map).unwrap();
        assert!(library
            .has_analysis(id, crate::replay_library::ANALYSIS_VERSION)
            .unwrap());
        data
    };
    std::hint::black_box(playback.coach_evidence());
}

fn ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}
fn stats(mut times: Vec<f64>) -> [f64; 3] {
    times.sort_by(f64::total_cmp);
    [times[0], times[times.len() / 2], times[times.len() - 1]]
}

#[test]
#[ignore = "manual local benchmark, REPLAY_CACHE_BENCH_DIR with real-N.osr/.osu pairs"]
fn real_replays() {
    const DB: &str = "REPLAY_CACHE_BENCH_CHILD_DB";
    const ID: &str = "REPLAY_CACHE_BENCH_CHILD_ID";
    if let Some(path) = std::env::var_os(DB) {
        let time = Instant::now();
        reopen(Path::new(&path), &std::env::var(ID).unwrap(), true);
        println!("sample_ms={:.6}", ms(time));
        return;
    }
    let root =
        PathBuf::from(std::env::var_os("REPLAY_CACHE_BENCH_DIR").expect("set fixture directory"));
    const N: usize = 9;
    let mut datasets = 0;
    for number in 1.. {
        let replay_path = root.join(format!("real-{number}.osr"));
        if !replay_path.exists() {
            break;
        }
        datasets += 1;
        let replay = std::fs::read(replay_path).unwrap();
        let map = std::fs::read(root.join(format!("real-{number}.osu"))).unwrap();
        let mut analysis = Vec::new();
        let mut first_import = Vec::new();
        let mut without = Vec::new();
        let mut with = Vec::new();
        let mut restart = Vec::new();
        for i in 0..=N {
            // one unrecorded warmup
            let scratch = Scratch::new();
            let path = scratch.0.join("cached.sqlite3");
            let mut library = Library::open(&path).unwrap();
            let started = Instant::now();
            let inputs = Inputs::new(&replay, &map).unwrap();
            let result = inputs
                .resolve_with(Some(&library), |r, m| {
                    let time = Instant::now();
                    let playback = crate::import::import(r, m);
                    if i > 0 {
                        analysis.push(ms(time));
                    }
                    playback
                })
                .unwrap();
            let id = persist_import(&mut library, &inputs, &result).unwrap();
            let data = result.into_playback();
            std::hint::black_box(data.coach_evidence());
            if i > 0 {
                first_import.push(ms(started));
            }
            if i == 0 {
                let CacheLookup::Hit(blob) = library.cached_analysis(&inputs.key).unwrap() else {
                    panic!("fixture not cacheable");
                };
                let no_cache_path = scratch.0.join("uncached.sqlite3");
                let mut uncached = Library::open(&no_cache_path).unwrap();
                let (r, m) = inputs.bytes();
                let meta = replay_library::ReplayMetadata {
                    map_title: &data.map_title,
                    beatmap_hash: &data.beatmap_hash,
                    player: &data.player,
                    played_at_ms: data.played_at_ms,
                    mods: data.mods,
                    client: "lazer",
                    client_version: data.client_version,
                };
                uncached
                    .store(
                        r,
                        m,
                        meta,
                        crate::replay_library::ANALYSIS_VERSION,
                        &serde_json::to_string(&data.analytics).unwrap(),
                    )
                    .unwrap();
                drop(uncached);
                println!("real-{number} frames={} objects={} replay_bytes={} map_bytes={} payload_bytes={} db_added_bytes={}",
                    data.frames.len(), data.objects.len(), replay.len(), map.len(), blob.len(),
                    std::fs::metadata(&path).unwrap().len() - std::fs::metadata(&no_cache_path).unwrap().len());
                let restored = inputs.resolve(Some(&library)).unwrap().into_playback();
                assert_eq!(
                    codec().serialize(&data).unwrap(),
                    codec().serialize(&restored).unwrap()
                );
            }
            drop(data);
            drop(library);
            let mut sample = |cached| {
                let time = Instant::now();
                reopen(&path, &id, cached);
                let elapsed = ms(time);
                if i > 0 {
                    if cached {
                        with.push(elapsed);
                    } else {
                        without.push(elapsed);
                    }
                }
            };
            sample(i % 2 == 0);
            sample(i % 2 != 0);
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "import::cache::tests::benchmark::real_replays",
                    "--exact",
                    "--ignored",
                    "--nocapture",
                ])
                .env(DB, &path)
                .env(ID, &id)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let stdout = String::from_utf8(output.stdout).unwrap();
            let elapsed: f64 = stdout
                .lines()
                .find_map(|line| line.strip_prefix("sample_ms="))
                .unwrap()
                .parse()
                .unwrap();
            if i > 0 {
                restart.push(elapsed);
            }
        }
        println!("real-{number} n={N} min/median/max ms analysis={:?} first_import={:?} reopen_no_cache={:?} reopen_cached={:?} restarted_cached={:?}",
            stats(analysis), stats(first_import), stats(without), stats(with), stats(restart));
    }
    assert!(datasets >= 2, "benchmark needs multiple real pairs");
}
