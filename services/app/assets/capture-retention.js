const retention = document.getElementById("capture-retention");
const statusMessage = document.getElementById("capture-retention-status");
const endpoint = "/app/capture/api/settings/retention";

function showRetention(days) {
  if (!Array.from(retention.options).some(option => Number(option.value) === days)) {
    retention.add(new Option(days + " days", String(days)));
  }
  retention.value = String(days);
}

async function loadRetention() {
  try {
    const response = await fetch(endpoint);
    if (!response.ok) throw new Error();
    showRetention((await response.json()).retention_days);
    retention.disabled = false;
  } catch {
    statusMessage.textContent = "Could not load audio retention.";
  }
}

retention.addEventListener("change", async () => {
  retention.disabled = true;
  try {
    const response = await fetch(endpoint, {
      method: "PUT",
      headers: {"Content-Type": "application/json"},
      body: JSON.stringify({retention_days: Number(retention.value)})
    });
    if (!response.ok) throw new Error();
    statusMessage.textContent = "Audio retention saved.";
    retention.disabled = false;
  } catch {
    statusMessage.textContent = "Could not confirm the audio retention change.";
    await loadRetention();
  }
});

loadRetention();
