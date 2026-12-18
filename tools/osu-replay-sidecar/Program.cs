using osu.Framework.Configuration;
using System.Security.Cryptography;
using System.Diagnostics;
using System.Text.Json;
using System.Text.Json.Serialization;
using osu.Framework.IO;
using osu.Framework.Timing;
using osu.Framework.Platform;
using osu.Framework.Testing;
using osu.Framework.Extensions;
using osu.Framework.Screens;
using osu.Game.Audio;
using osu.Game.Beatmaps;
using osu.Game.Beatmaps.Formats;
using osu.Game.IO.Legacy;
using osu.Game.IO;
using osu.Game.Rulesets;
using osu.Game.Rulesets.Judgements;
using osu.Game.Rulesets.Mods;
using osu.Game.Rulesets.Objects;
using osu.Game.Rulesets.Objects.Legacy;
using osu.Game.Rulesets.Osu;
using osu.Game.Rulesets.Osu.Judgements;
using osu.Game.Rulesets.Osu.Mods;
using osu.Game.Rulesets.Osu.Objects;
using osu.Game.Rulesets.Osu.Replays;
using osu.Game.Rulesets.Osu.Objects.Drawables;
using osu.Game.Rulesets.Scoring;
using osu.Game.Scoring;
using osu.Game.Scoring.Legacy;
using osu.Game.Screens.Play;
using osu.Game.Tests.Visual;
using osu.Game.Tests;

namespace OsuReplaySidecar;

internal static partial class Program
{
    private const int ProtocolVersion = 3;
    private const string EngineVersion = "2026.1204.0";
    private const string EngineRevision = "95df2fd0baece0fb5a51e7d7b95cdcf2f3d0ffbc";
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        DefaultIgnoreCondition = JsonIgnoreCondition.Never,
        NumberHandling = JsonNumberHandling.AllowNamedFloatingPointLiterals,
    };

    [STAThread]
    private static async Task<int> Main(string[] args)
    {
        Environment.SetEnvironmentVariable("OSU_TESTS_NO_TIMEOUT", "1");
        Environment.SetEnvironmentVariable("OSU_EXECUTION_MODE", "SingleThread");
        // Keep all engine/framework diagnostics off the protocol stream.
        var protocolOut = Console.Out;
        Console.SetOut(Console.Error);
        if (args is ["--resolve-map", var md5])
            return ResolveMap(protocolOut, md5);

        Request? request;
        try
        {
            request = args.Length == 4 && args[0] == "--replay" && args[2] == "--beatmap"
                ? new Request { ProtocolVersion = ProtocolVersion, Command = "analyze-replay", ReplayPath = args[1], BeatmapPath = args[3] }
                : JsonSerializer.Deserialize<Request>(await Console.In.ReadToEndAsync(), JsonOptions);
        }
        catch (Exception ex)
        {
            await WriteError(protocolOut, ex.Message);
            return 2;
        }

        if (request is null || request.ProtocolVersion != ProtocolVersion || request.Command != "analyze-replay"
            || string.IsNullOrWhiteSpace(request.ReplayPath) || string.IsNullOrWhiteSpace(request.BeatmapPath))
        {
            await WriteError(protocolOut, "Expected protocolVersion 3, command analyze-replay, replayPath, and beatmapPath.");
            return 2;
        }

        try
        {
            using var parent = request.ParentPid is int pid ? Process.GetProcessById(pid) : null;
            if (parent != null)
            {
                parent.Exited += (_, _) => Environment.Exit(3);
                parent.EnableRaisingEvents = true;
                if (parent.HasExited) return 3;
            }
            var result = await ReplayAnalysis.Run(request);
            await protocolOut.WriteLineAsync(JsonSerializer.Serialize(result, JsonOptions));
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex);
            await WriteError(protocolOut, ex.Message);
            return 1;
        }
    }

    private static async Task WriteError(TextWriter output, string message)
    {
        await output.WriteLineAsync(JsonSerializer.Serialize(new
        {
            protocolVersion = ProtocolVersion,
            engine = "ppy-osu",
            engineVersion = EngineVersion,
            engineRevision = EngineRevision,
            status = "error",
            error = message,
        }, JsonOptions));
    }

    private sealed class Request
    {
        public int ProtocolVersion { get; set; }
        public string Command { get; set; } = "";
        public string ReplayPath { get; set; } = "";
        public string BeatmapPath { get; set; } = "";
        public int? ParentPid { get; set; }
        public string? ClientHint { get; set; }
    }

    private static class ReplayAnalysis
    {
        public static async Task<object> Run(Request request)
        {
            var replayPath = Path.GetFullPath(request.ReplayPath);
            var beatmapPath = Path.GetFullPath(request.BeatmapPath);
            if (!File.Exists(replayPath)) throw new FileNotFoundException("Replay file was not found.", replayPath);
            if (!File.Exists(beatmapPath)) throw new FileNotFoundException("Beatmap file was not found.", beatmapPath);

            var replayBytes = await File.ReadAllBytesAsync(replayPath);
            var beatmapBytes = await File.ReadAllBytesAsync(beatmapPath);
            if (replayBytes.Length == 0 || beatmapBytes.Length == 0) throw new InvalidDataException("Replay and beatmap files must be non-empty.");

            var completion = new TaskCompletionSource<object>(TaskCreationOptions.RunContinuationsAsynchronously);
            var scene = new ReplayAnalysisScene(replayBytes, beatmapBytes, request.ClientHint, completion);
            using var host = new SilentHost();
            var runner = new OsuTestScene.OsuTestSceneTestRunner();
            var runTask = Task.Factory.StartNew(() => host.Run(runner), CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);

            try
            {
                var deadline = DateTime.UtcNow.AddSeconds(25);
                while (!runner.IsLoaded && !runTask.IsCompleted && DateTime.UtcNow < deadline)
                    await Task.Delay(10);

                if (!runner.IsLoaded)
                    throw new TimeoutException("The official osu! headless host did not finish loading.");

                var testTask = Task.Factory.StartNew(() => runner.RunTestBlocking(scene), CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);
                await testTask.WaitAsync(TimeSpan.FromSeconds(80));
                return await completion.Task.WaitAsync(TimeSpan.FromSeconds(5));
            }
            finally
            {
                host.Exit();
                await runTask.WaitAsync(TimeSpan.FromSeconds(10));
            }
        }
    }

    // HeadlessGameHost requests "No sound" by name, but BASS may fall back
    // to the default device. Silence the mixer before the test runner loads.
    private sealed class SilentHost() : CleanRunHeadlessGameHost(realtime: false, callingMethodName: "osu-replay-sidecar")
    {
        protected override void SetupConfig(IDictionary<FrameworkSetting, object> defaults)
        {
            defaults[FrameworkSetting.VolumeUniversal] = 0d;
            defaults[FrameworkSetting.VolumeMusic] = 0d;
            defaults[FrameworkSetting.VolumeEffect] = 0d;
            base.SetupConfig(defaults);
        }
    }

    private sealed partial class ReplayAnalysisScene : ScreenTestScene
    {
        private readonly byte[] replayBytes;
        private readonly byte[] beatmapBytes;
        private readonly string? clientHint;
        private readonly TaskCompletionSource<object> completion;
        private Beatmap beatmap = null!;
        private Score score = null!;
        private ScoreSnapshot scoreSnapshot = null!;
        private AccessibleReplayPlayer player = null!;
        private readonly List<object> playback = new();
        private readonly List<JudgementResult> results = new();
        private readonly Dictionary<HitObject, int> objectIndices = new(ReferenceEqualityComparer.Instance);
        private RawHeader rawHeader = null!;
        private readonly Stopwatch gameplayTimer = new();
        private object? report;

        public ReplayAnalysisScene(byte[] replayBytes, byte[] beatmapBytes, string? clientHint, TaskCompletionSource<object> completion)
        {
            this.replayBytes = replayBytes;
            this.beatmapBytes = beatmapBytes;
            this.clientHint = clientHint;
            this.completion = completion;

            AddStep("decode beatmap", decodeBeatmap);
            AddStep("prepare official replay decoder", prepareScore);
            AddStep("start official replay player", startPlayer);
            AddUntilStep("wait for player to become active", () => player?.IsCurrentScreen() == true);
            AddStep("start replay completion timer", () => gameplayTimer.Restart());
            AddUntilStep("wait for official replay completion", () => player?.GameplayState?.HasCompleted == true || gameplayTimer.Elapsed > TimeSpan.FromSeconds(70));
            AddStep("collect official results", collectResults);
        }

        protected override Ruleset CreateRuleset() => new OsuRuleset();

        private void decodeBeatmap()
        {
            Audio.Volume.Value = Audio.VolumeTrack.Value = Audio.VolumeSample.Value = 0;
            using var reader = new LineBufferedReader(new MemoryStream(beatmapBytes));
            beatmap = Decoder.GetDecoder<Beatmap>(reader).Decode(reader);
            beatmap.BeatmapInfo.MD5Hash = Convert.ToHexString(MD5.HashData(beatmapBytes)).ToLowerInvariant();
            Beatmap.Value = CreateWorkingBeatmap(beatmap);
            Ruleset.Value = new OsuRuleset().RulesetInfo;
        }

        private void prepareScore()
        {
            rawHeader = RawHeader.Read(replayBytes);
            using var stream = new MemoryStream(replayBytes, writable: false);
            score = new SidecarScoreDecoder(Beatmap.Value).Parse(stream);
            scoreSnapshot = new ScoreSnapshot(
                score.ScoreInfo.TotalScore,
                score.ScoreInfo.TotalScoreWithoutMods,
                score.ScoreInfo.Accuracy);
            var detectedClient = score.ScoreInfo.IsLegacyScore ? "stable" : "lazer";
            if (clientHint is not null && !string.Equals(clientHint, detectedClient, StringComparison.OrdinalIgnoreCase))
                throw new InvalidDataException($"Client hint '{clientHint}' disagrees with official replay format classification '{detectedClient}'.");
        }

        private void startPlayer()
        {
            SelectedMods.Value = score.ScoreInfo.Mods;
            bool alwaysPlayTail = score.ScoreInfo.Mods.OfType<OsuModClassic>().Any(m => m.AlwaysPlayTailSample.Value);
            var hitTails = new HashSet<int>();
            player = new AccessibleReplayPlayer(score);
            player.OnLoadComplete += _ =>
            {
                player.ScoreProcessor.NewJudgement += result =>
                {
                    results.Add(result);
                    if (!objectIndices.TryGetValue(result.HitObject, out var objectIndex)) return;
                    var obj = result.HitObject;
                    // DrawableSliderTail judges the last tick silently. DrawableSlider plays
                    // the final node's bank and additions at the actual end of the slider.
                    if (obj is SliderTailCircle && result.IsHit)
                        hitTails.Add(objectIndex);
                    IEnumerable<HitSampleInfo> samples = obj switch
                    {
                        _ when !result.IsHit => [],
                        SliderTailCircle => [],
                        Slider slider when alwaysPlayTail || hitTails.Contains(objectIndex) => slider.TailSamples,
                        Slider => [],
                        _ => obj.Samples,
                    };
                    var position = (obj as osu.Game.Rulesets.Osu.Objects.OsuHitObject)?.StackedEndPosition;
                    playback.Add(new
                    {
                        objectIndex,
                        time = result.TimeAbsolute,
                        x = position?.X,
                        y = position?.Y,
                        result = result.Type.ToString(),
                        combo = result.ComboAfterJudgement,
                        score = player.ScoreProcessor.TotalScore.Value,
                        classicScore = player.ScoreProcessor.GetDisplayScore(ScoringMode.Classic),
                        accuracy = player.ScoreProcessor.Accuracy.Value,
                        samples = samples.Select(describeSample).ToArray(),
                        loops = obj is Slider root && result is OsuSliderJudgementResult sliderResult
                            ? slidingLoops(root, sliderResult).ToArray() : []
                    });
                };
                var index = 0;
                if (!score.ScoreInfo.IsLegacyScore && !score.ScoreInfo.Mods.Any())
                    player.ScheduleTails(player.GameplayState.Beatmap.HitObjects.OfType<Slider>(), score.Replay.Frames);
                foreach (var hitObject in player.GameplayState.Beatmap.HitObjects)
                {
                    objectIndices[hitObject] = index;
                    indexNested(hitObject, index);
                    index++;
                }
            };
            LoadScreen(player);
        }

        private static object describeSample(HitSampleInfo s) => new
        {
            names = s.LookupNames.ToArray(),
            suffix = s.Suffix,
            universal = s.Name,
            useBeatmapSamples = s.UseBeatmapSamples,
            isLayered = s is ConvertHitObjectParser.LegacyHitSampleInfo { IsLayered: true },
            volume = s.Volume
        };

        private static IEnumerable<object> slidingLoops(Slider slider, OsuSliderJudgementResult result)
        {
            var samples = slider.CreateSlidingSamples().Select(describeSample).ToArray();
            if (samples.Length == 0) yield break;

            // TrackingHistory is a stack seeded with (-infinity, false). An early
            // press must not start audio before the slider, nor continue past it.
            double? active = null;
            foreach (var (time, tracking) in result.TrackingHistory.Reverse())
            {
                if (time >= slider.EndTime) break;
                if (tracking)
                    active = Math.Max(time, slider.StartTime);
                else
                {
                    if (active is double start && start < time)
                        yield return new { start, end = time, samples };
                    active = null;
                }
            }
            if (active is double last && last < slider.EndTime)
                yield return new { start = last, end = slider.EndTime, samples };
        }

        private void collectResults()
        {
            var sourceClient = score.ScoreInfo.IsLegacyScore ? "stable" : "lazer";
            var roots = player.GameplayState.Beatmap.HitObjects;
            var resultsByObject = results
                .Where(result => objectIndices.ContainsKey(result.HitObject))
                .GroupBy(result => objectIndices[result.HitObject])
                .ToDictionary(group => group.Key, group => group.ToArray());
            var counts = player.Score.ScoreInfo.Statistics
                .Where(pair => pair.Value != 0)
                .ToDictionary(pair => pair.Key.ToString(), pair => pair.Value);
            var hitErrors = player.ScoreProcessor.HitEvents
                .Where(HitEventExtensions.AffectsUnstableRate)
                .ToLookup(hit => objectIndices[hit.HitObject], hit => (double?)hit.TimeOffset);
            var objectResults = roots.Select((root, index) =>
            {
                var related = resultsByObject.GetValueOrDefault(index) ?? Array.Empty<JudgementResult>();
                var press = related.OfType<OsuHitCircleJudgementResult>()
                    .FirstOrDefault(hit => hit.IsHit && hit.CursorPositionAtHit.HasValue);
                var primary = related.FirstOrDefault(result => result.Type is HitResult.Great or HitResult.Ok or HitResult.Meh or HitResult.Miss);
                return (object)new
                {
                    objectIndex = index,
                    // Gameplay-space geometry exists even when there was no hit event.
                    target = root is HitCircle circle ? new
                    {
                        x = circle.StackedPosition.X,
                        y = circle.StackedPosition.Y,
                        radius = circle.Radius,
                        windowMapMs = circle.HitWindows.WindowFor(HitResult.Meh),
                        rate = primary?.GameplayRate
                    } : null,
                    hitX = press?.CursorPositionAtHit?.X,
                    hitY = press?.CursorPositionAtHit?.Y,
                    centerX = press?.HitCircle.StackedPosition.X,
                    centerY = press?.HitCircle.StackedPosition.Y,
                    hitTime = press?.TimeAbsolute,
                    startTime = root.StartTime,
                    objectType = root.GetType().Name,
                    result = primary?.Type.ToString(),
                    timeOffset = hitErrors[index].SingleOrDefault(),
                    judgements = related.Where(result => !ReferenceEquals(result.HitObject, root)).Select(result => new
                    {
                        type = result.HitObject.GetType().Name,
                        judgementType = result.Judgement.GetType().Name,
                        result = result.Type.ToString(),
                        timeOffset = result.TimeOffset,
                        gameplayRate = result.GameplayRate,
                        comboAfter = result.ComboAfterJudgement,
                        highestComboAfter = result.HighestComboAfterJudgement,
                    }).ToArray(),
                };
            }).ToArray();

            var recordedRawScore = (long?)rawHeader.Score;
            var hitEvents = player.ScoreProcessor.HitEvents;
            var ur = hitEvents.CalculateUnstableRate();

            var mean = hitEvents.CalculateAverageHitError();
            var mismatch = new
            {
                score = sourceClient == "lazer" ? (bool?)(rawHeader.Score != player.ScoreProcessor.TotalScore.Value) : null,
                accuracy = Math.Abs(scoreSnapshot.Accuracy - player.ScoreProcessor.Accuracy.Value) > 0.000001,
                maxCombo = (bool?)(rawHeader.MaxCombo != player.ScoreProcessor.HighestCombo.Value),
                finalCombo = (bool?)null,
                judgementCounts = (bool?)(!sameCounts(rawHeader.JudgementCounts, counts, new[] { "Great", "Ok", "Meh", "Miss" })),
            };
            var hasMismatch = mismatch.score == true || mismatch.accuracy || mismatch.maxCombo == true || mismatch.judgementCounts == true;

            report = new
            {
                protocolVersion = ProtocolVersion,
                engine = "ppy-osu",
                engineVersion = EngineVersion,
                engineRevision = EngineRevision,
                status = "ok",
                error = (string?)null,
                runtime = new { executionMode = "SingleThread", referenceStepMs = 16, completionTimeoutSeconds = 70 },
                source = new
                {
                    client = sourceClient,
                    replayFormatVersion = rawHeader.ReplayFormatVersion,
                    osuVersion = string.IsNullOrWhiteSpace(score.ScoreInfo.ClientVersion) && sourceClient == "stable"
                        ? rawHeader.ReplayFormatVersion.ToString()
                        : score.ScoreInfo.ClientVersion,
                    clientHint = clientHint,
                },
                recorded = new
                {
                    score = recordedRawScore,
                    headerScore = recordedRawScore,
                    scoreAfterScoreMigration = scoreSnapshot.TotalScore,
                    accuracy = scoreSnapshot.Accuracy,
                    maxCombo = rawHeader.MaxCombo,
                    finalCombo = (int?)null,
                    judgementCounts = rawHeader.JudgementCounts,
                    totalScoreWithoutMods = scoreSnapshot.TotalScoreWithoutMods,
                },
                reconstructed = new
                {
                    score = player.ScoreProcessor.TotalScore.Value,
                    scoreWithoutMods = player.ScoreProcessor.TotalScoreWithoutMods.Value,
                    scoreBasis = sourceClient == "stable"
                        ? "ppy-osu-scoreprocessor-with-classic-mod; not stable binary scoring"
                        : "ppy-osu-scoreprocessor-lazer",
                    accuracy = player.ScoreProcessor.Accuracy.Value,
                    maxCombo = player.ScoreProcessor.HighestCombo.Value,
                    finalCombo = player.ScoreProcessor.Combo.Value,
                    completed = player.GameplayState.HasCompleted,
                    completionStatus = player.GameplayState.HasCompleted ? "complete" : "incomplete",
                    mismatch = new { detected = hasMismatch, metrics = mismatch },
                    judgementCounts = counts,
                    objects = objectResults,
                    playback,
                    timing = new
                    {
                        count = hitErrors.Count,
                        meanMs = mean,
                        urMs = ur?.Result,
                        method = "osu.Game.Rulesets.Scoring.HitEventExtensions.CalculateUnstableRate",
                    },
                },
            };
            completion.TrySetResult(report);
        }

        private void indexNested(HitObject parent, int objectIndex)
        {
            foreach (var nested in parent.NestedHitObjects)
            {
                objectIndices[nested] = objectIndex;
                indexNested(nested, objectIndex);
            }
        }

        private static bool sameCounts(Dictionary<string, int> recorded, Dictionary<string, int> actual, IEnumerable<string> keys)
        {
            return keys.All(key => recorded.GetValueOrDefault(key) == actual.GetValueOrDefault(key));
        }
    }

    private sealed class RawHeader
    {
        public int ReplayFormatVersion { get; init; }
        public long Score { get; init; }
        public int MaxCombo { get; init; }
        public Dictionary<string, int> JudgementCounts { get; init; } = new();

        public static RawHeader Read(byte[] data)
        {
            using var stream = new MemoryStream(data, writable: false);
            using var reader = new SerializationReader(stream);
            var mode = reader.ReadByte();
            if (mode != 0) throw new InvalidDataException($"Expected osu!standard replay (mode 0), found mode {mode}.");
            var version = reader.ReadInt32();
            reader.ReadString(); // beatmap MD5
            reader.ReadString(); // player name
            reader.ReadString(); // replay MD5
            var count300 = reader.ReadUInt16();
            var count100 = reader.ReadUInt16();
            var count50 = reader.ReadUInt16();
            var countGeki = reader.ReadUInt16();
            var countKatu = reader.ReadUInt16();
            var countMiss = reader.ReadUInt16();
            var score = reader.ReadInt32();
            var maxCombo = reader.ReadUInt16();
            return new RawHeader
            {
                ReplayFormatVersion = version,
                Score = score,
                MaxCombo = maxCombo,
                JudgementCounts = new Dictionary<string, int>
                {
                    ["Great"] = count300,
                    ["Ok"] = count100,
                    ["Meh"] = count50,
                    ["Geki"] = countGeki,
                    ["Katu"] = countKatu,
                    ["Miss"] = countMiss,
                },
            };
        }
    }

    private sealed record ScoreSnapshot(long TotalScore, long TotalScoreWithoutMods, double Accuracy);

    private sealed class SidecarScoreDecoder(WorkingBeatmap beatmap) : LegacyScoreDecoder
    {
        protected override Ruleset GetRuleset(int rulesetId) => new OsuRuleset();
        protected override WorkingBeatmap GetBeatmap(string md5Hash)
        {
            if (!string.Equals(beatmap.BeatmapInfo.MD5Hash, md5Hash, StringComparison.OrdinalIgnoreCase))
                throw new InvalidDataException("Replay beatmap MD5 does not match the supplied .osu file.");
            return beatmap;
        }
    }

    private sealed partial class AccessibleReplayPlayer(Score score) : ReplayPlayer(score, new PlayerConfiguration { AllowPause = false, ShowResults = false })
    {
        public new ScoreProcessor ScoreProcessor => base.ScoreProcessor;
        private ReplayClock replayClock = null!;

        public void ScheduleTails(IEnumerable<Slider> sliders, List<osu.Game.Rulesets.Replays.ReplayFrame> frames)
        {
            // Only bridge a short release gap with spatial support on BOTH sides.
            // Sampling every tail also advances tracking on uncertain cursor paths.
            var checks = new List<double>();
            int i = 1;
            foreach (var s in sliders.OrderBy(s => s.EndTime))
            {
                double t = s.EndTime + SliderEventGenerator.TAIL_LENIENCY;
                while (i < frames.Count && frames[i].Time < t) i++;
                if (i >= frames.Count) break;
                if (frames[i - 1] is not OsuReplayFrame before || frames[i] is not OsuReplayFrame after
                    || after.Time <= t || after.Time - before.Time > 16 || before.Time < s.StartTime
                    || before.Actions.Count == 0 || after.Actions.Count != 0) continue;
                double radius = s.Radius * DrawableSliderBall.FOLLOW_AREA;
                if ((before.Position - s.StackedEndPosition).Length <= radius &&
                    (after.Position - s.StackedEndPosition).Length <= radius) checks.Add(t);
            }
            replayClock.TailChecks = checks.ToArray();
        }

        protected override GameplayClockContainer CreateGameplayClockContainer(WorkingBeatmap beatmap, double gameplayStart)
            => replayClock = new ReplayClock(beatmap, gameplayStart);
    }

    // FrameStabilityContainer consumes IGameplayClock. The default audio clock
    // interpolates by wall time even in a non-realtime host. Supply deterministic
    // reference samples and leave replay dispatch, rate and judgements to lazer.
    private sealed partial class ReplayClock(WorkingBeatmap beatmap, double start)
        : MasterGameplayClockContainer(beatmap, start), IGameplayClock
    {
        private double position;
        private double elapsed;
        private double nextGrid;
        private int nextTail;
        public double[] TailChecks { get; set; } = [];
        double IClock.CurrentTime => position;
        double IFrameBasedClock.ElapsedFrameTime => elapsed;

        public override void Seek(double time)
        {
            base.Seek(time);
            position = time;
            nextGrid = time;
            nextTail = 0;
            elapsed = 0;
        }

        protected override void Update()
        {
            base.Update();
            elapsed = 0;
            if (IsPaused.Value) return;
            // A release can occur between the opening of the tail window and
            // the next reference sample. Give lazer a chance to evaluate tracking
            // at the boundary, keeping the original grid and replay input intact.
            while (nextTail < TailChecks.Length && TailChecks[nextTail] <= position) nextTail++;
            if (nextGrid <= position) nextGrid = position + 16;
            double next = nextTail < TailChecks.Length ? Math.Min(nextGrid, TailChecks[nextTail]) : nextGrid;
            elapsed = next - position;
            position = next;
        }
    }
}
