// Served only by nano-smoke's local test server and run on Chrome's audio render thread.
class NanoSmokeCapture extends AudioWorkletProcessor {
    rows = [];
    rendered = 0;
    polarity = [0, 0];
    zeroRun = [0, 0];

    process([channels], [output]) {
        const frames = output[0].length;
        // Frame, length, peak and crossings per channel, longest zero run per channel.
        const row = [currentFrame, frames];
        for (let channel = 0; channel < 2; channel++) {
            let peak = 0;
            let crossings = 0;
            let maxZero = 0;
            for (let index = 0; index < frames; index++) {
                const sample = channels[channel]?.[index] ?? 0;
                const magnitude = Math.abs(sample);
                peak = Math.max(peak, magnitude);
                this.zeroRun[channel] = magnitude <= 1e-7 ? this.zeroRun[channel] + 1 : 0;
                maxZero = Math.max(maxZero, this.zeroRun[channel]);
                if (sample < -0.00001) this.polarity[channel] = -1;
                if (sample > 0.00001 && this.polarity[channel] !== 1) {
                    crossings++;
                    this.polarity[channel] = 1;
                }
            }
            row[2 + 2 * channel] = peak;
            row[3 + 2 * channel] = crossings;
            row[6 + channel] = maxZero;
        }
        row.push(this.rendered);
        this.rendered += frames;
        this.rows.push(row);
        if (this.rows.length === 8) {
            this.port.postMessage(this.rows);
            this.rows = [];
        }
        // This branch emits silence. The untouched destination mix renders in parallel.
        return true;
    }
}

registerProcessor('nano-smoke-capture', NanoSmokeCapture);
