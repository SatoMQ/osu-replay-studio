using Realms;
using System.Text.Json;

namespace OsuReplaySidecar;

internal static partial class Program
{
    // Same MD5 -> BeatmapSet.Files lookup as BeatmapDecoder.GetOsuLazerBeatmap,
    // Read the installed schema: the engine's newer BeatmapSet adds OnlineOffset.
    private static int ResolveMap(TextWriter output, string md5)
    {
        if (md5.Length != 32 || !md5.All(Uri.IsHexDigit)) return 2;
        md5 = md5.ToLowerInvariant();
        try
        {
            var root = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "osu");
            var database = Path.Combine(root, "client.realm");
            if (!File.Exists(database)) return 4;
            using var realm = Realm.GetInstance(new RealmConfiguration(database)
            {
                IsReadOnly = true,
                IsDynamic = true
            });
            dynamic? map = realm.DynamicApi.All("Beatmap").Filter("MD5Hash == $0", md5).FirstOrDefault();
            if (map?.BeatmapSet == null) return 4;
            var samples = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            string? audioHash = null;
            string? audioName = map.Metadata?.AudioFile;
            foreach (dynamic file in map.BeatmapSet.Files)
            {
                string? name = file.Filename;
                if (name != null && samples.Count < 4096 &&
                    Path.GetExtension(name).ToLowerInvariant() is ".wav" or ".ogg" or ".mp3" &&
                    Blob((string?)file.File?.Hash) is string path)
                    samples[name.Replace('\\', '/').ToLowerInvariant()] = path;
                if (!string.IsNullOrEmpty(audioName) && string.Equals((string?)file.Filename, audioName, StringComparison.OrdinalIgnoreCase))
                {
                    audioHash = file.File?.Hash;
                }
            }

            string? Blob(string? hash)
            {
                if (hash?.Length != 64 || !hash.All(Uri.IsHexDigit)) return null;
                var path = Path.Combine(root, "files", hash[..1], hash[..2], hash);
                return File.Exists(path) ? path : null;
            }

            var mapPath = Blob((string?)map.Hash);
            if (mapPath == null) return 4;
            output.WriteLine(JsonSerializer.Serialize(new { samples, mapPath, audioPath = Blob(audioHash) }));
            return 0;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(error.Message);
            return 1;
        }
    }
}
