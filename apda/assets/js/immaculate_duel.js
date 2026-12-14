function setupModes(form) {
  const update = () => {
    const mode = form.elements.namedItem("mode").value;
    form.querySelectorAll("[data-settings]").forEach((settings) => {
      const inactive = settings.dataset.settings !== mode;
      settings.toggleAttribute("hidden", inactive);
      settings.toggleAttribute("disabled", inactive);
    });
  };
  form.addEventListener("change", update);
  update();
}

function setupInvite(grid, link) {
  const status = grid.querySelector("[data-duel-copy-status]");
  grid.querySelector("[data-duel-copy]").addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(link.value);
      status.textContent = "Invite link copied.";
    } catch {
      link.focus();
      link.select();
      status.textContent = "Copy the selected link to invite your opponent.";
    }
  });
  if (navigator.share) {
    const share = grid.querySelector("[data-duel-share]");
    share.hidden = false;
    share.addEventListener("click", async () => {
      try {
        await navigator.share({
          title: "Play Immaculate Grid 1v1",
          url: link.value,
        });
      } catch (error) {
        if (error.name !== "AbortError") {
          status.textContent = "Use Copy link to share your invitation.";
        }
      }
    });
  }
}

function watchRoom(grid) {
  const { duelRoom, version, phase } = grid.dataset;
  const clock = grid.querySelector("[data-duel-clock]");
  const pickerClock = grid.querySelector("[data-picker-clock]");
  const error = grid.querySelector("[data-duel-error]");
  const start = Number(grid.dataset.start);
  const end = Number(grid.dataset.end);
  let offset = Number(grid.dataset.now) - performance.now();
  let navigating = false;
  let timer;
  let pending = false;

  function reload() {
    if (!navigating) {
      navigating = true;
      window.location.replace(duelRoom);
    }
  }

  function tick() {
    const now = performance.now() + offset;
    if (phase === "countdown") {
      clock.textContent = Math.max(0, Math.ceil((start - now) / 1000));
      if (now >= start) reload();
      return;
    }
    const seconds = end
      ? Math.max(0, Math.ceil((end - now) / 1000))
      : Math.max(0, Math.floor((now - start) / 1000));
    const display = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
    if (display !== clock.textContent) {
      clock.textContent = display;
      if (pickerClock) pickerClock.textContent = display;
    }
    if (end && now >= end) reload();
  }

  function put(selector, value) {
    const node = grid.querySelector(selector);
    if (node) node.textContent = value;
  }

  async function poll() {
    clearTimeout(timer);
    if (document.hidden || pending || navigating) return;
    pending = true;
    try {
      const response = await fetch(`${duelRoom}?state=1`, {
        cache: "no-store",
        signal: AbortSignal.timeout(10000),
      });
      if (response.redirected || [403, 404].includes(response.status)) {
        reload();
        return;
      }
      if (!response.ok) throw new Error("Room unavailable");
      const state = await response.json();
      // Let a player finish reviewing answers when a rematch is offered.
      const reviewing =
        phase === "finished" &&
        state.phase === "finished" &&
        grid.querySelector("dialog[open]");
      if (state.version !== version && !reviewing) {
        reload();
        return;
      }
      offset = state.now - performance.now();
      error.hidden = true;
      put("[data-me-score]", state.me.score);
      put("[data-me-penalty]", state.me.penalty);
      put("[data-opponent-score]", state.opponent.score);
      put("[data-opponent-penalty]", state.opponent.penalty);
      put("[data-opponent-solved]", state.opponent.solved);
      const locked = grid.querySelector("[data-opponent-locked]");
      if (locked) locked.hidden = !state.opponent.locked;
    } catch {
      error.textContent = "Reconnecting… The round clock keeps running.";
      error.hidden = false;
    } finally {
      pending = false;
      if (!navigating) timer = setTimeout(poll, error.hidden ? 1500 : 4000);
    }
  }

  grid.addEventListener("submit", (event) => {
    if (event.defaultPrevented) return;
    if (
      event.target.matches("[data-duel-lock]") &&
      !window.confirm(
        "Lock your score now? You won’t be able to guess again this round.",
      )
    ) {
      event.preventDefault();
      return;
    }
    navigating = true;
    if (event.submitter?.value === "ready") {
      event.submitter.replaceChildren("Getting ready…");
    }
  });
  if (clock) {
    tick();
    setInterval(tick, 100);
  }
  document.addEventListener("visibilitychange", poll);
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) {
      navigating = false;
      poll();
    }
  });
  timer = setTimeout(poll, phase === "countdown" ? 100 : 1200);
}

export default function initDuel(grid) {
  const form = grid.querySelector("[data-duel-setup]");
  if (form) setupModes(form);
  const link = grid.querySelector("#invite-link");
  if (link) setupInvite(grid, link);
  if (grid.dataset.duelRoom) watchRoom(grid);
}
