import init, { NanoWorker } from "./pkg/opendac_sim.js";

const slices = new MessageChannel();
let nano;
let failed = false;

function close() {
  failed = true;
  slices.port1.close();
  slices.port2.close();
  self.close();
}

function fail(error) {
  self.postMessage(["error", String(error)]);
  close();
}

const ready = init().catch(fail);

function tick() {
  if (failed) return;
  try {
    const delay = nano.tick();
    if (delay === 0) slices.port2.postMessage(null);
    else if (delay > 0) setTimeout(tick, delay);
    else close();
  } catch (error) {
    fail(error);
  }
}

slices.port1.onmessage = tick;
self.onmessage = async ({ data }) => {
  try {
    await ready;
    if (failed) return;
    if (data[0] === "boot") {
      nano = new NanoWorker(data[1], data[2]);
      tick();
    } else {
      nano.command(data);
    }
  } catch (error) {
    fail(error);
  }
};
