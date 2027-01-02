import {connectLoader} from "./rockusb.js";
import {prepare} from "./slots.js";

const slotSize = 11 * 1024 * 1024;
const backupSize = 2 * slotSize;
const ui = Object.fromEntries([
  "launch", "trigger", "tooltip", "help", "dialog", "title", "version", "close", "intro", "connect",
  "backup", "backup-title", "backup-help", "download", "file", "confirm-hardware",
  "confirm-risk", "apply", "boot", "boot-title", "boot-help", "restart",
  "reconnect", "reconnect-help", "operation", "progress-label", "progress", "write-help", "status", "error",
].map((name) => [name, document.getElementById(`installer-${name}`)]));

const desktopBrowser = /Chrome\//.test(navigator.userAgent)
  && !/Android|Mobile|iPad|iPhone|Edg|OPR\/|Vivaldi\//.test(navigator.userAgent)
  && !navigator.brave;
const supported = globalThis.isSecureContext && desktopBrowser
  && typeof navigator.usb?.requestDevice === "function"
  && typeof ui.dialog.showModal === "function";
const driverHelp = "Your OS may require a compatible USB driver or USB permissions.";

ui.tooltip.textContent = supported
  ? "Installation requires a verified website release."
  : "Installation requires desktop Chrome with WebUSB over HTTPS.";
ui.trigger.addEventListener("focus", () => ui.trigger.classList.remove("dismissed"));
ui.trigger.addEventListener("pointerenter", () => ui.trigger.classList.remove("dismissed"));
document.addEventListener("keydown", event => {
  if (event.key === "Escape") ui.trigger.classList.add("dismissed");
});

let release;
let phase = "intro";
let busy = false;
let loader;
let plan;
let slotActivity;
let backupUrl;
let savedBackup;
let fileRead = 0;

ui.help.textContent = supported
  ? "Installation becomes available when this page verifies an official release. " + driverHelp
  : "Use desktop Chrome with WebUSB over HTTPS. " + driverHelp;

export function configureInstaller(version, releaseBytes) {
  if (release || !supported) return;
  if (!(releaseBytes instanceof Uint8Array) || releaseBytes.byteLength !== slotSize) {
    ui.help.textContent = "The website release is unavailable or has an invalid slot size. Reload the release page.";
    return;
  }
  release = {version, bytes: releaseBytes.slice()};
  ui.help.textContent = "Experimental hardware support for Echo Nano HW 1.0.0. " + driverHelp;
  ui.trigger.removeAttribute("tabindex");
  ui.trigger.removeAttribute("aria-describedby");
  ui.launch.setAttribute("aria-describedby", "installer-help");
  ui.launch.disabled = false;
}

function render() {
  ui.intro.hidden = phase !== "intro";
  ui.backup.hidden = phase !== "backup";
  ui.boot.hidden = !["verified", "restart", "done"].includes(phase);
  ui.restart.hidden = phase !== "verified";
  ui.reconnect.hidden = phase !== "restart";
  ui["reconnect-help"].hidden = phase !== "restart";
  ui.close.disabled = busy;
  ui.connect.disabled = busy;
  ui.download.disabled = busy;
  ui.file.disabled = busy || phase !== "backup" || (plan?.state === "stock" && !backupUrl);
  ui["confirm-hardware"].disabled = busy || !savedBackup;
  ui["confirm-risk"].disabled = busy || !savedBackup;
  ui.apply.disabled = busy || !savedBackup
    || !ui["confirm-hardware"].checked || !ui["confirm-risk"].checked;
  ui.restart.disabled = busy;
  ui.reconnect.disabled = busy;
  ui.operation.hidden = !busy;
}

function showProgress(label, fraction) {
  if (ui["progress-label"].textContent !== label) ui["progress-label"].textContent = label;
  if (Number.isFinite(fraction)) {
    ui.progress.value = Math.max(0, Math.min(1, fraction));
  } else {
    ui.progress.removeAttribute("value");
  }
}

function begin(label) {
  ui.status.textContent = "";
  ui.error.textContent = "";
  showProgress(label);
  busy = true;
  render();
  ui["progress-label"].focus();
  // Ignore callbacks retained by a completed operation.
  let active = true;
  return {
    progress(label, fraction) {
      if (active) showProgress(label, fraction);
    },
    finish() {
      active = false;
      busy = false;
      render();
    },
  };
}

function clearSelection() {
  ++fileRead;
  savedBackup = undefined;
  ui.file.value = "";
  ui["confirm-hardware"].checked = false;
  ui["confirm-risk"].checked = false;
}

function clearBackup() {
  clearSelection();
  if (backupUrl) URL.revokeObjectURL(backupUrl);
  backupUrl = undefined;
  plan = undefined;
  slotActivity = undefined;
}

async function closeLoader() {
  const current = loader;
  loader = undefined;
  try {
    await current?.close();
  } catch (error) {
    console.warn("Could not close Nano Loader", error);
  }
}

function errorDetail(error) {
  return error?.message ? ` Details: ${error.message}` : "";
}

ui.dialog.addEventListener("keydown", (event) => event.stopPropagation());
ui.dialog.addEventListener("keyup", (event) => event.stopPropagation());

ui.launch.addEventListener("click", () => {
  if (!release || ui.dialog.open) return;
  phase = "intro";
  ui.version.textContent = `Website release ${release.version}`;
  ui.status.textContent = "";
  ui.error.textContent = "";
  render();
  ui.dialog.showModal();
  ui.title.focus();
});

async function dismiss() {
  if (busy || !ui.dialog.open) return;
  clearBackup();
  if (loader) {
    const operation = begin("Closing the USB connection…");
    await closeLoader();
    operation.finish();
  }
  ui.dialog.close();
  ui.launch.focus();
}

ui.close.addEventListener("click", dismiss);
ui.dialog.addEventListener("cancel", (event) => {
  event.preventDefault();
  void dismiss();
});

ui.connect.addEventListener("click", async () => {
  if (phase !== "intro" || busy || !ui.dialog.open) return;
  const operation = begin("Choose your Nano in the USB picker…");
  try {
    loader = await connectLoader();
    operation.progress("Reading and checking the Nano’s slots…");
    const activity = {progress: operation.progress};
    slotActivity = activity;
    try {
      plan = await prepare(loader, release.bytes, (label, fraction) => activity.progress?.(label, fraction));
    } finally {
      activity.progress = undefined;
    }
    if (!["stock", "installed", "interrupted"].includes(plan.state)) {
      throw new Error("The slot state is unknown.");
    }
    const stock = plan.state === "stock";
    if (stock && (!(plan.backup instanceof Uint8Array) || plan.backup.length !== backupSize)) {
      throw new Error("The stock backup is incomplete.");
    }

    ui["backup-title"].textContent = stock ? "Save your original backup" : "Restore from your original backup";
    ui["backup-help"].textContent = stock
      ? "Both slots match the supported stock firmware. Download the raw 22 MiB backup of both slots, keep it private, then select the saved file below."
      : (plan.state === "installed" ? "OpenDAC is already installed. " : "The primary slot shows an interrupted write. ")
        + "Select the original raw 22 MiB stock backup saved from this exact Nano before its first install.";
    ui.download.hidden = !stock;
    ui.apply.textContent = stock ? "Install OpenDAC" : "Restore stock firmware";
    phase = "backup";
  } catch (error) {
    await closeLoader();
    clearBackup();
    ui.error.textContent = "The Nano could not be prepared. Check the Loader entry steps and USB permissions or driver, then try connecting again. No write was started." + errorDetail(error);
  } finally {
    operation.finish();
    (phase === "backup" ? ui["backup-title"] : ui.connect).focus();
  }
});

ui.download.addEventListener("click", () => {
  if (phase !== "backup" || busy || plan?.state !== "stock") return;
  ui.error.textContent = "";
  try {
    if (!backupUrl) {
      backupUrl = URL.createObjectURL(new Blob([plan.backup], {type: "application/octet-stream"}));
    }
    const link = document.createElement("a");
    link.href = backupUrl;
    link.download = "echo-nano-original-slots.bin";
    ui.dialog.append(link);
    link.click();
    link.remove();
    ui.status.textContent = "After the download finishes, select the saved backup below.";
    render();
    ui.file.focus();
  } catch (error) {
    if (backupUrl) URL.revokeObjectURL(backupUrl);
    backupUrl = undefined;
    clearSelection();
    render();
    ui.status.textContent = "";
    ui.error.textContent = "The backup download could not start. Try Download raw backup again." + errorDetail(error);
  }
});

ui.file.addEventListener("change", async () => {
  if (phase !== "backup" || ui.file.disabled) return;
  const [file] = ui.file.files;
  const read = ++fileRead;
  savedBackup = undefined;
  ui["confirm-hardware"].checked = false;
  ui["confirm-risk"].checked = false;
  ui.status.textContent = "";
  ui.error.textContent = "";
  render();
  if (!file) return;
  try {
    if (file.size !== backupSize) throw new Error("Choose the raw 22 MiB backup file.");
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (read !== fileRead) return;
    if (bytes.length !== backupSize) throw new Error("The backup file read was incomplete.");
    if (plan.state === "stock" && !bytes.every((byte, offset) => byte === plan.backup[offset])) {
      throw new Error("Choose the file downloaded from this Nano in this session.");
    }
    savedBackup = bytes;
    ui.status.textContent = "Backup selected. Review both confirmations before continuing.";
  } catch (error) {
    if (read !== fileRead) return;
    ui.file.value = "";
    ui.error.textContent = "The selected file could not be used." + errorDetail(error);
  }
  render();
});

ui["confirm-hardware"].addEventListener("change", render);
ui["confirm-risk"].addEventListener("change", render);

function preventUnload(event) {
  event.preventDefault();
  event.returnValue = "";
}

ui.apply.addEventListener("click", async () => {
  if (phase !== "backup" || ui.apply.disabled || !savedBackup) return;
  const installing = plan.state === "stock";
  const operation = begin("Checking the backup before writing… Keep USB connected.");
  ui["write-help"].hidden = false;
  slotActivity.progress = operation.progress;
  window.addEventListener("beforeunload", preventUnload);
  try {
    await plan.apply(savedBackup);
    ui["boot-help"].textContent = installing
      ? `Both slots verified. Restart to check that OpenDAC ${release.version} boots.`
      : "Both slots verified. Restart to check that the stock firmware boots.";
    phase = "verified";
  } catch (error) {
    phase = "failed";
    ui.error.textContent = "Slot verification did not complete. Keep the original backup and USB connected. Review the recovery guide before starting a fresh connection to inspect the slots." + errorDetail(error);
  } finally {
    ui["write-help"].hidden = true;
    slotActivity.progress = undefined;
    window.removeEventListener("beforeunload", preventUnload);
    clearBackup();
    operation.finish();
    (phase === "verified" ? ui["boot-title"] : ui.close).focus();
  }
});

async function restart(reconnect) {
  if (phase !== (reconnect ? "restart" : "verified") || busy || !ui.dialog.open) return;
  const operation = begin(reconnect ? "Choose your Nano in the USB picker again…" : "Requesting a Loader restart…");
  try {
    if (reconnect) loader = await connectLoader();
    operation.progress("Requesting a Loader restart…");
    await loader.reset();
    if (reconnect) phase = "done";
    ui.status.textContent = "Restart requested. Check the Nano’s screen to confirm it boots.";
  } catch (error) {
    ui.error.textContent = "The restart could not be confirmed. Check the Nano’s screen. If it is still in Loader mode, reconnect and restart." + errorDetail(error);
  } finally {
    await closeLoader();
    if (phase !== "done") phase = "restart";
    operation.finish();
    (phase === "done" ? ui["boot-title"] : ui.reconnect).focus();
  }
}

ui.restart.addEventListener("click", () => restart(false));
ui.reconnect.addEventListener("click", () => restart(true));
