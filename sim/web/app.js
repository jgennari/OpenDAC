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

try {
  const { default: init, pick_music_folder } = await import("./pkg/echolab_sim.js");
  await init();
  folder.disabled = false;
  status.textContent = "";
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
