const status = document.querySelector("#startup-status");
const canvas = document.querySelector("#echolab");
const controls = new Set([
  "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Enter", "NumpadEnter",
  "Space", "Escape", "Backspace", "BracketLeft", "BracketRight", "KeyR",
]);

canvas.addEventListener("keydown", (event) => {
  if (!event.altKey && !event.ctrlKey && !event.metaKey && controls.has(event.code)) {
    event.preventDefault();
  }
});
canvas.addEventListener("pointerdown", () => canvas.focus({ preventScroll: true }));

const folder = document.querySelector("#music-folder");

async function fetchFirmwareAsset(name) {
  const url = new URL(`./firmware/${name}`, import.meta.url);
  let response;
  try {
    response = await fetch(url, { mode: "same-origin", redirect: "error", cache: "no-cache" });
  } catch {
    throw new Error(`Could not download ${name}.`);
  }
  if (!response.ok) throw new Error(`Could not download ${name} (HTTP ${response.status}).`);
  return response;
}

async function readReleaseFirmware(expectedVersion) {
  if (!/^v[0-9]+\.[0-9]+\.[0-9]+$/.test(expectedVersion)) {
    throw new Error("The page has an invalid firmware version.");
  }
  if (!globalThis.crypto?.subtle) {
    throw new Error("This browser context cannot verify the firmware SHA-256.");
  }
  const manifest = await fetchFirmwareAsset("latest.json");
  const release = await manifest.json().catch(() => {
    throw new Error("The firmware manifest is not valid JSON.");
  });
  if (release?.version !== expectedVersion) {
    throw new Error(`The firmware manifest does not match version ${expectedVersion}.`);
  }
  if (typeof release.commit !== "string" || !/^[0-9a-f]{40}$/.test(release.commit)
      || typeof release.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(release.sha256)
      || release.size !== 152 * 1024) {
    throw new Error("The firmware manifest has an invalid commit, SHA-256 or size.");
  }
  const image = await fetchFirmwareAsset("player.bin");
  const bytes = new Uint8Array(await image.arrayBuffer());
  if (bytes.byteLength !== release.size) {
    throw new Error(`Firmware size mismatch. Expected ${release.size} bytes, received ${bytes.byteLength}.`);
  }
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  const sha256 = Array.from(digest, (byte) => byte.toString(16).padStart(2, "0")).join("");
  if (sha256 !== release.sha256) throw new Error("Firmware SHA-256 mismatch.");
  return bytes;
}

function configureFirmware(wasm) {
  const byId = (id) => document.getElementById(id);
  const modeStatus = byId("simulator-mode");
  const firmwareFiles = byId("firmware-files");
  const firmwareImport = byId("firmware-import");
  const version = byId("firmware-version");
  const run = byId("firmware-run");
  const restart = byId("firmware-restart");
  const returnToSimulator = byId("firmware-return");
  const importStatus = byId("firmware-import-status");
  const firmwareError = byId("firmware-error");
  const releaseError = byId("firmware-release-error");
  const sdFiles = byId("nano-sd-files");
  const sdFolder = byId("nano-sd-folder");
  const sdImport = byId("nano-sd-import");
  const sdImportFolder = byId("nano-sd-import-folder");
  const sdClear = byId("nano-sd-clear");
  const sdFileError = byId("nano-sd-file-error");
  const modeLabels = { simulator: "Simulator mode", live: "Live device", nano: "Nano emulation" };
  const maxFirmwareBytes = 32 * 1024 * 1024;
  const maxSdBytes = 64 * 1024 * 1024;
  const available = typeof wasm.load_nano_firmware === "function"
    && typeof wasm.select_nano_firmware === "function"
    && typeof wasm.return_to_simulator === "function";
  const sdAvailable = typeof wasm.mount_nano_sd === "function";
  let nextIndex = 0;
  let busy = false;
  sdImportFolder.hidden = !("webkitdirectory" in sdFolder);

  const activeVersion = () => {
    if (canvas.dataset.mode === "nano") {
      return Array.from(version.options).find((option) => option.value === canvas.dataset.nanoIndex);
    }
  };

  function updateControls() {
    const active = activeVersion();
    const nanoMode = canvas.dataset.mode === "nano";
    const modeLabel = modeLabels[canvas.dataset.mode] ?? modeLabels.simulator;
    const mode = active ? `${modeLabel} · ${active.text}` : modeLabel;
    if (modeStatus.textContent !== mode) modeStatus.textContent = mode;
    folder.disabled = nanoMode;
    version.disabled = !available || busy || nextIndex === 0;
    firmwareImport.disabled = !available || busy;
    run.disabled = version.disabled || version.value === "" || version.value === active?.value;
    restart.disabled = !available || busy || !active;
    returnToSimulator.disabled = !available || busy || !nanoMode;
    sdImport.disabled = !sdAvailable || busy;
    sdImportFolder.disabled = sdImport.disabled;
    sdClear.disabled = !sdAvailable || busy || !(Number(canvas.dataset.nanoSdCount) > 0);
  }

  async function runCommand(action, errorStatus) {
    if (busy) return;
    busy = true;
    errorStatus.textContent = "";
    updateControls();
    try {
      await action();
    } catch (error) {
      errorStatus.textContent = error instanceof Error ? error.message : String(error);
    } finally {
      busy = false;
      updateControls();
    }
  }

  function registerFirmware(name, bytes) {
    const labels = Array.from(version.options, (option) => option.text);
    let label = name;
    for (let copy = 2; labels.includes(label); copy++) label = `${name} (${copy})`;
    wasm.load_nano_firmware(label, bytes);
    const value = String(nextIndex++);
    version.add(new Option(label, value));
    version.options[0].text = "Choose a firmware version";
    return value;
  }

  async function loadReleaseFirmware(expectedVersion) {
    try {
      const bytes = await readReleaseFirmware(expectedVersion);
      const preselect = nextIndex === 0;
      const value = registerFirmware(`Latest release (${expectedVersion})`, bytes);
      if (preselect) version.value = value;
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      releaseError.textContent = `Latest firmware could not be loaded. ${detail} You can still import a local image.`;
    } finally {
      if (nextIndex === 0) version.options[0].text = "No firmware imported";
      updateControls();
    }
  }

  firmwareImport.addEventListener("click", () => firmwareFiles.click());
  firmwareFiles.addEventListener("change", () => {
    const files = Array.from(firmwareFiles.files);
    firmwareFiles.value = "";
    if (!files.length) return;
    runCommand(async () => {
      const errors = [];
      let imported = 0;
      let firstValue;
      importStatus.textContent = "Reading firmware…";
      for (const file of files) {
        try {
          if (!file.size || file.size > maxFirmwareBytes) {
            throw new Error("Choose a nonempty image up to 32 MiB.");
          }
          const bytes = new Uint8Array(await file.arrayBuffer());
          const value = registerFirmware(file.name, bytes);
          firstValue ??= value;
          imported++;
        } catch (error) {
          errors.push(`${file.name} — ${error instanceof Error ? error.message : String(error)}`);
        }
      }
      if (imported) {
        version.value = firstValue;
        importStatus.textContent = imported === 1 ? "1 firmware image added." : `${imported} firmware images added.`;
      } else {
        importStatus.textContent = "";
      }
      firmwareError.textContent = errors.join("\n");
    }, firmwareError);
  });

  version.addEventListener("change", updateControls);
  run.addEventListener("click", () => runCommand(() => {
    wasm.select_nano_firmware(Number(version.value));
  }, firmwareError));
  restart.addEventListener("click", () => runCommand(() => {
    wasm.select_nano_firmware(Number(activeVersion().value));
  }, firmwareError));
  returnToSimulator.addEventListener("click", () => runCommand(() => {
    wasm.return_to_simulator();
  }, firmwareError));

  function importSd(source, fromFolder) {
    const selected = Array.from(source.files);
    source.value = "";
    if (!selected.length) return;
    runCommand(async () => {
      const isAudio = (file) => /\.(wav|mp3|flac)$/i.test(file.name);
      const files = fromFolder ? selected.filter(isAudio) : selected;
      if (!files.length) throw new Error("This folder contains no WAV, MP3 or FLAC files.");
      const names = [];
      const seen = new Set();
      let size = 0;
      for (const file of files) {
        if (!isAudio(file) || !file.size) {
          throw new Error(`${file.name} — Choose a nonempty WAV, MP3 or FLAC file.`);
        }
        const relativePath = file.webkitRelativePath;
        const name = relativePath ? relativePath.slice(relativePath.indexOf("/") + 1) : file.name;
        const key = name.toLowerCase();
        if (seen.has(key)) throw new Error(`${name} — Audio filenames must be unique in each folder.`);
        seen.add(key);
        names.push(name);
        size += file.size;
      }
      if (size > maxSdBytes) throw new Error("Choose up to 64 MiB of audio files in total.");
      const bytes = [];
      for (const file of files) bytes.push(new Uint8Array(await file.arrayBuffer()));
      wasm.mount_nano_sd(names, bytes);
    }, sdFileError);
  }
  sdImport.addEventListener("click", () => sdFiles.click());
  sdImportFolder.addEventListener("click", () => sdFolder.click());
  sdFiles.addEventListener("change", () => importSd(sdFiles, false));
  sdFolder.addEventListener("change", () => importSd(sdFolder, true));
  sdClear.addEventListener("click", () => runCommand(() => {
    wasm.mount_nano_sd([], []);
  }, sdFileError));

  new MutationObserver(updateControls).observe(canvas, {
    attributes: true,
    attributeFilter: ["data-mode", "data-nano-index", "data-nano-sd-count"],
  });
  if (!available) firmwareError.textContent = "Nano emulation is unavailable in this build.";
  if (!sdAvailable) sdFileError.textContent = "Virtual SD is unavailable in this build.";
  updateControls();
  const release = document.querySelector('meta[name="opendac-firmware"]');
  if (available && release) {
    version.options[0].text = "Checking latest firmware…";
    void loadReleaseFirmware(release.content);
  }
}

try {
  const wasm = await import("./pkg/echolab_sim.js");
  const { default: init, pick_music_folder } = wasm;
  await init();
  folder.disabled = false;
  status.textContent = "";
  configureFirmware(wasm);
  folder.addEventListener("click", () => {
    status.textContent = "";
    try {
      pick_music_folder();
    } catch (error) {
      status.textContent = String(error);
    }
  });
} catch (error) {
  status.textContent = "OpenDAC could not start. See the browser console for details.";
  console.error(error);
}
