function sharing(root) {
  const copy = root.querySelector("[data-copy]");
  if (!copy) return;
  const input = root.querySelector(".race-copy input");
  const status = root.querySelector("[data-copied]");
  const { result } = copy.dataset;
  const content = result || copy.dataset.challenge || input.value;
  copy.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(content);
      if (result) status.textContent = "Result copied without the route.";
      else if (input) status.textContent = "Invite link copied.";
      else status.textContent = "Challenge copied. Your route stays private.";
    } catch {
      const fallback =
        input || document.createElement(result ? "textarea" : "input");
      if (!input) {
        fallback.className = "form-control";
        fallback.readOnly = true;
        fallback.setAttribute(
          "aria-label",
          result ? "Daily result" : "Challenge link",
        );
        fallback.value = content;
      }
      status.textContent = result
        ? "Copy the selected result."
        : "Copy the selected link.";
      if (!input) status.append(fallback);
      fallback.focus();
      fallback.select();
    }
  });
  const share = root.querySelector("[data-share]");
  if (share && navigator.share) {
    share.hidden = false;
    share.addEventListener("click", async () => {
      try {
        await navigator.share(
          result
            ? { text: content }
            : { title: "APDA Link Race", url: content },
        );
      } catch (error) {
        if (error.name !== "AbortError") {
          status.textContent = result
            ? "Use Copy result to share."
            : "Use Copy link to share the invitation.";
        }
      }
    });
  }
}

// Roster headings are the source of both the no-script list and its filter.
function seasons(root, selected) {
  const select = root.querySelector("[data-season]");
  if (!select) return;
  const links = select.closest("section").querySelector(".race-links");
  const years = links.querySelectorAll("h3");
  if (years.length < 2) return;
  years.forEach((year) =>
    select.add(new Option(year.textContent, year.textContent)),
  );
  select.closest("label").hidden = false;
  const filter = () => {
    let show = true;
    Array.from(links.children).forEach((row) => {
      if (row.matches("h3")) {
        show = !select.value || row.textContent === select.value;
      }
      row.hidden = !show;
    });
  };
  select.addEventListener("change", filter);
  if (selected) {
    select.value = selected;
    filter();
  }
}

function play(root) {
  const { room } = root.dataset;
  let race = root;
  let offset = Number(race.dataset.now) - performance.now();
  let submitting = false;
  let polling = false;
  let timer;
  const visits = new Map();

  function message(text) {
    const error = race.querySelector("[data-error]");
    error.textContent = text;
    error.hidden = !text;
  }

  function reload() {
    submitting = true;
    window.history.replaceState(null, "", room);
    window.location.reload();
  }

  function tick() {
    const clock = race.querySelector("[data-clock]");
    if (!clock) return;
    const elapsed = performance.now() + offset - Number(race.dataset.start);
    if (race.dataset.phase === "countdown") {
      clock.textContent = Math.max(0, Math.ceil(-elapsed / 1000));
      if (elapsed >= 0 && !submitting) reload();
      return;
    }
    const s = Math.max(0, Math.floor(elapsed / 1000));
    const time = `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
    if (time !== clock.textContent) clock.textContent = time;
  }

  async function poll() {
    clearTimeout(timer);
    if (submitting || document.hidden || polling) return;
    polling = true;
    const current = race;
    try {
      const response = await fetch(`${room}?state=1`, {
        cache: "no-store",
        signal: AbortSignal.timeout(10000),
      });
      if (response.redirected || response.status === 404) {
        reload();
        return;
      }
      if (!response.ok) throw new Error();
      const state = await response.json();
      if (submitting || current !== race) return;
      if (state.version !== race.dataset.version) {
        reload();
        return;
      }
      message("");
      offset = state.now - performance.now();
      const other = race.querySelector("[data-other]");
      if (other) {
        const n = state.other_clicks;
        other.textContent = `${n} ${race.dataset.unit}${n === 1 ? "" : "s"}`;
        const finished = race.querySelector("[data-other-finished]");
        if (finished) finished.hidden = !state.other_finished;
      }
    } catch {
      if (!submitting && current === race) message("Reconnecting…");
    } finally {
      polling = false;
      if (!race.hasAttribute("data-solo") && !submitting) {
        timer = setTimeout(poll, 1250);
      }
    }
  }

  // Replace only the race after a link click. A slow poll from the previous
  // page must never take us back, and a reload always resumes the saved race.
  document.addEventListener("submit", async (event) => {
    const form = event.target;
    if (!race.contains(form) || !event.submitter) return;
    if (submitting) {
      event.preventDefault();
      return;
    }
    submitting = true;
    if (!form.matches("[data-board]")) return;
    event.preventDefault();
    form.setAttribute("aria-busy", "true");
    try {
      const body = new URLSearchParams(new FormData(form));
      body.set(event.submitter.name, event.submitter.value);
      body.set("inline", "1");
      const response = await fetch(room, {
        method: "POST",
        body,
        signal: AbortSignal.timeout(10000),
      });
      if (
        !response.ok ||
        response.url !== new URL(room, window.location).href
      ) {
        reload();
        return;
      }
      const html = new DOMParser().parseFromString(
        await response.text(),
        "text/html",
      );
      const next = html.querySelector("[data-link-race]");
      if (!next) {
        reload();
        return;
      }
      visits.set(form.dataset.board, {
        top: window.scrollY,
        season: form.querySelector("[data-season]")?.value,
        link: event.submitter.value,
      });
      race.replaceWith(next);
      race = next;
      offset = Number(race.dataset.now) - performance.now();
      sharing(race);
      tick();
      window.history.replaceState(null, "", room);
      const previous = event.submitter.matches(".race-back")
        ? visits.get(race.querySelector("[data-board]")?.dataset.board)
        : null;
      seasons(race, previous?.season);
      window.scrollTo(0, previous?.top || 0);
      const button =
        previous &&
        race.querySelector(
          `button[name="go"][value="${CSS.escape(previous.link)}"]:not(.race-back)`,
        );
      (button || race.querySelector("h1"))?.focus({ preventScroll: true });
    } catch {
      form.removeAttribute("aria-busy");
      message("Couldn’t confirm that click. Refresh to check your route.");
    } finally {
      submitting = false;
      clearTimeout(timer);
      if (!race.hasAttribute("data-solo")) timer = setTimeout(poll, 1000);
    }
  });

  seasons(race);
  tick();
  setInterval(tick, 100);
  if (!race.hasAttribute("data-solo")) timer = setTimeout(poll, 1000);
  document.addEventListener("visibilitychange", poll);
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) reload();
  });
}

const root = document.querySelector("[data-link-race]");
sharing(root);
if (root.dataset.room) play(root);
