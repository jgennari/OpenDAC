#!/usr/bin/env node
import { spawn } from "node:child_process";
import { mkdirSync, openSync, readSync, closeSync, rmSync, writeFileSync } from "node:fs";
import { extname, join, resolve } from "node:path";
import { parseArgs } from "node:util";

function mp3Counts(path, rate, channels) {
    // With ID3 and CRC disabled, the first bytes are the MPEG header.
    // Firmware skips the Xing/Info frame.
    const prefix = Buffer.alloc(182);
    const audio = openSync(path, "r");
    let bytesRead;
    try {
        bytesRead = readSync(audio, prefix);
    } finally {
        closeSync(audio);
    }

    const mpeg1 = rate >= 32000;
    const samples = mpeg1 ? 1152 : 576;
    const side = channels === 1 ? (mpeg1 ? 17 : 9) : (mpeg1 ? 32 : 17);
    const tag = prefix.subarray(4 + side, bytesRead);
    if (!["Xing", "Info"].includes(tag.toString("ascii", 0, 4))) {
        throw new Error(`${path}: missing MP3 frame count tag`);
    }
    if (tag.length < 12) {
        throw new Error(`${path}: incomplete MP3 frame count tag`);
    }
    const flags = tag.readUInt32BE(4);
    const count = tag.readUInt32BE(8);
    if (!(flags & 1) || !count) {
        throw new Error(`${path}: missing MP3 frame count`);
    }
    const offset = 12 + (flags & 2 ? 4 : 0) + (flags & 4 ? 100 : 0) + (flags & 8 ? 4 : 0);
    const encoder = tag.subarray(offset, offset + 24);
    let delay = 0;
    let padding = 0;
    if (encoder.length === 24 && ["LAME", "Lavc", "Lavf"].includes(encoder.toString("ascii", 0, 4))) {
        delay = (encoder[21] << 4) | (encoder[22] >> 4);
        padding = ((encoder[22] & 15) << 8) | encoder[23];
    }

    // Firmware applies its 529-frame decoder compensation only when
    // the encoded end padding can cover it.
    const startTrim = padding >= 529 ? delay + 529 : 0;
    const endTrim = padding >= 529 ? padding - 529 : 0;
    const encodedFrames = count * samples;
    return {
        encoded_audio_frames: encodedFrames,
        start_trim_frames: startTrim,
        end_trim_frames: endTrim,
        source_frames: encodedFrames - startTrim - endTrim,
    };
}

const codecs = {
    ".MP3": ["-c:a", "libmp3lame", "-q:a", "4", "-write_xing", "1", "-id3v2_version", "0"],
    ".WAV": ["-c:a", "pcm_s16le"],
    ".FLA": ["-c:a", "flac", "-sample_fmt", "s16", "-f", "flac"],
};

function encode(args, signal) {
    signal.throwIfAborted();
    return new Promise((resolve, reject) => {
        const child = spawn("ffmpeg", args, { stdio: "inherit", signal });
        let failure;
        child.on("error", error => { failure = error; });
        // Wait for FFmpeg to close before the caller removes partial output.
        child.once("close", (status, terminationSignal) => {
            if (failure) {
                reject(failure);
            } else if (status === 0) {
                resolve();
            } else {
                reject(new Error(`ffmpeg failed (${terminationSignal ?? `exit ${status}`})`));
            }
        });
    });
}

async function generateTone(media, relative, rate, channels, seconds, signal) {
    const path = join(media, relative);
    const extension = extname(path);
    let tone = "0.01*sin(2*PI*440*t)";
    if (channels === 2) {
        tone += "|0.008*sin(2*PI*660*t)";
    }
    await encode([
        "-nostdin", "-v", "error", "-n", "-f", "lavfi",
        "-i", `aevalsrc=${tone}:s=${rate}:d=${seconds}`, ...codecs[extension], path,
    ], signal);

    const isMp3 = extension === ".MP3";
    const counts = isMp3 ? mp3Counts(path, rate, channels) : { source_frames: rate * seconds };
    const outputRate = isMp3 && rate < 44100 ? 48000 : rate;
    return {
        path: relative,
        expected_result: "play",
        source_hz: rate,
        source_channels: channels,
        tone_seconds: seconds,
        ...counts,
        output_hz: outputRate,
        output_frames: Math.ceil(counts.source_frames * outputRate / rate),
    };
}

async function generate(destination, signal) {
    mkdirSync(destination);
    try {
        const media = join(destination, "media");
        mkdirSync(join(media, "BENCH"), { recursive: true });
        mkdirSync(join(media, "ALBUM"));
        const tracks = [];
        const rates = [8000, 11025, 12000, 16000, 22050, 24000, 32000];
        for (const [index, rate] of rates.entries()) {
            const number = String(index + 1).padStart(2, "0");
            for (const [suffix, channels] of [["A", 1], ["B", 2]]) {
                tracks.push(await generateTone(media, `BENCH/${number}${suffix}.MP3`, rate, channels, 6, signal));
            }
        }

        for (const [name, rate] of [["08.MP3", 44100], ["09.WAV", 48000], ["10.FLA", 96000]]) {
            tracks.push(await generateTone(media, `BENCH/${name}`, rate, 2, 45, signal));
        }

        for (const [name, header] of [["11.MP3", "ID3\xff"], ["12.WAV", "RIFF"], ["13.FLA", "fLaC\xff"]]) {
            const relative = `BENCH/${name}`;
            writeFileSync(join(media, relative), Buffer.from(header, "latin1"));
            tracks.push({ path: relative, expected_result: "reject", source_frames: 0, output_frames: 0 });
        }

        for (const [name, rate, channels] of [
            ["01.WAV", 48000, 2], ["02.MP3", 24000, 1], ["03.FLA", 48000, 2], ["04.MP3", 44100, 2],
        ]) {
            tracks.push(await generateTone(media, `ALBUM/${name}`, rate, channels, 2, signal));
        }

        signal.throwIfAborted();
        const manifest = { media_root: "media", tracks };
        writeFileSync(join(destination, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n");
    } catch (error) {
        rmSync(destination, { recursive: true, force: true });
        throw error;
    }
}

try {
    const { values, positionals } = parseArgs({
        options: { help: { type: "boolean", short: "h" } },
        allowPositionals: true,
    });
    if (values.help) {
        console.log("Usage: node scripts/bench-fixtures.mjs <new directory under an existing parent>");
    } else {
        if (positionals.length !== 1) {
            throw new Error("expected one destination directory (see --help)");
        }
        const destination = resolve(positionals[0]);
        const controller = new AbortController();
        const interrupt = () => controller.abort();
        process.on("SIGINT", interrupt);
        try {
            await generate(destination, controller.signal);
            console.log(destination);
        } finally {
            process.off("SIGINT", interrupt);
        }
    }
} catch (error) {
    console.error(`bench-fixtures.mjs: ${error.message}`);
    process.exitCode = 1;
}
