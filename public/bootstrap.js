import initialize from "./app/hf_access_desk_renderer.js";

initialize().catch((error) => {
  document.getElementById("setupView").classList.remove("hidden");
  document.getElementById("tokenError").textContent = "The app interface could not start.";
  console.error(error);
});
