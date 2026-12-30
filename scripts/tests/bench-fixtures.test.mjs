import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { extname, join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

if (process.argv.length !== 3) {
    console.error("Usage: node scripts/tests/bench-fixtures.test.mjs <fixture directory>");
    process.exit(1);
}

const destination = resolve(process.argv[2]);
const media = join(destination, "media");
const manifestPath = join(destination, "manifest.json");
const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
const tracks = new Map(manifest.tracks.map(row => [row.path, row]));
const tones = new Map();
const rates = [8000, 11025, 12000, 16000, 22050, 24000, 32000];
for (const [index, rate] of rates.entries()) {
    const number = String(index + 1).padStart(2, "0");
    tones.set(`BENCH/${number}A.MP3`, [rate, 1, 6]);
    tones.set(`BENCH/${number}B.MP3`, [rate, 2, 6]);
}
for (const [path, spec] of [
    ["BENCH/08.MP3", [44100, 2, 45]],
    ["BENCH/09.WAV", [48000, 2, 45]],
    ["BENCH/10.FLA", [96000, 2, 45]],
    ["ALBUM/01.WAV", [48000, 2, 2]],
    ["ALBUM/02.MP3", [24000, 1, 2]],
    ["ALBUM/03.FLA", [48000, 2, 2]],
    ["ALBUM/04.MP3", [44100, 2, 2]],
]) {
    tones.set(path, spec);
}
const badHeaders = new Map([
    ["BENCH/11.MP3", Buffer.from("ID3\xff", "latin1")],
    ["BENCH/12.WAV", Buffer.from("RIFF", "latin1")],
    ["BENCH/13.FLA", Buffer.from("fLaC\xff", "latin1")],
]);
const codecs = { ".MP3": "mp3", ".WAV": "pcm_s16le", ".FLA": "flac" };

function decodeArgs(path) {
    return ["-nostdin", "-v", "error", "-xerror", "-i", path, "-f", "s16le", "-"];
}

test("fixture layout and manifest", () => {
    assert.deepEqual(readdirSync(destination).sort(), ["manifest.json", "media"]);
    const folders = readdirSync(media).sort();
    assert.deepEqual(folders, ["ALBUM", "BENCH"]);
    const files = new Set(folders.flatMap(folder =>
        readdirSync(join(media, folder)).map(name => `${folder}/${name}`),
    ));
    assert.deepEqual(files, new Set([...tones.keys(), ...badHeaders.keys()]));
    assert.equal(manifest.tracks.length, files.size);
    assert.deepEqual(new Set(tracks.keys()), files);
    for (const folder of folders) {
        const order = manifest.tracks.map(row => row.path).filter(path => path.startsWith(`${folder}/`));
        assert.deepEqual(order, [...order].sort());
    }
    assert.equal(manifest.media_root, "media");
});

test("decode and frame counts", async context => {
    for (const [relative, [rate, channels, seconds]] of tones) {
        await context.test(relative, () => {
            const path = join(media, relative);
            const row = tracks.get(relative);
            const probe = execFileSync("ffprobe", [
                "-v", "error", "-select_streams", "a:0", "-show_entries",
                "stream=codec_name,sample_rate,channels", "-of", "json", path,
            ], { encoding: "utf8" });
            const codec = codecs[extname(path)];
            assert.deepEqual(JSON.parse(probe).streams, [
                { codec_name: codec, sample_rate: String(rate), channels },
            ]);
            assert.equal(row.expected_result, "play");
            assert.deepEqual([row.source_hz, row.source_channels, row.tone_seconds], [rate, channels, seconds]);
            assert.equal(row.source_frames, rate * seconds);
            if (codec === "mp3") {
                assert.equal(row.start_trim_frames, 1105);
                assert.ok(row.end_trim_frames >= 0);
                assert.equal(row.encoded_audio_frames % (rate >= 32000 ? 1152 : 576), 0);
                assert.equal(row.encoded_audio_frames - row.start_trim_frames - row.end_trim_frames, row.source_frames);
            }
            const outputRate = codec === "mp3" && rate < 44100 ? 48000 : rate;
            assert.deepEqual([row.output_hz, row.output_frames], [outputRate, outputRate * seconds]);

            const pcm = execFileSync("ffmpeg", decodeArgs(path), { maxBuffer: 32 * 1024 * 1024 });
            const bytesPerSample = 2;
            const bytesPerFrame = bytesPerSample * channels;
            assert.equal(pcm.length, row.source_frames * bytesPerFrame);
            // Keep both peaks audible and well below full scale.
            for (let channel = 0; channel < channels; channel++) {
                let positivePeak = 0;
                let negativePeak = 0;
                for (let offset = channel * bytesPerSample; offset < pcm.length; offset += bytesPerFrame) {
                    const sample = pcm.readInt16LE(offset);
                    positivePeak = Math.max(positivePeak, sample);
                    negativePeak = Math.max(negativePeak, -sample);
                }
                for (const peak of [positivePeak, negativePeak]) {
                    assert.ok(peak >= 150 && peak < 500, `channel ${channel + 1} peak ${peak} outside [150, 500)`);
                }
            }
        });
    }
});

test("bad headers", async context => {
    for (const [relative, header] of badHeaders) {
        await context.test(relative, () => {
            const path = join(media, relative);
            assert.deepEqual(readFileSync(path), header);
            assert.deepEqual(tracks.get(relative), {
                path: relative, expected_result: "reject", source_frames: 0, output_frames: 0,
            });
            const result = spawnSync("ffmpeg", decodeArgs(path));
            assert.ifError(result.error);
            assert.ok(Number.isInteger(result.status) && result.status !== 0);
            assert.equal(result.stdout.length, 0);
        });
    }
});

test("existing destination is refused", () => {
    const before = readFileSync(manifestPath);
    const generator = fileURLToPath(new URL("../bench-fixtures.mjs", import.meta.url));
    const result = spawnSync(process.execPath, [generator, destination]);
    assert.ifError(result.error);
    assert.ok(Number.isInteger(result.status) && result.status !== 0);
    assert.deepEqual(readFileSync(manifestPath), before);
});
