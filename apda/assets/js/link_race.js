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

// Keep the selected mode when switching between setup and its standings.
function setup(root) {
  const choices = root.querySelector(".race-choices");
  const leaders = root.querySelector("[data-leaders]");
  if (choices && leaders) {
    choices.addEventListener("change", (event) => {
      const here = new URL(window.location);
      const standings = new URL(leaders.href);
      [here, standings].forEach((url) =>
        url.searchParams.set("mode", event.target.value),
      );
      leaders.href = standings;
      window.history.replaceState(null, "", here);
    });
  }

  // A double tap on Start must not create two different rooms.
  root.addEventListener("submit", (event) => {
    const form = event.target;
    if (form.hasAttribute("aria-busy")) event.preventDefault();
    else form.setAttribute("aria-busy", "true");
  });
  window.addEventListener("pageshow", () => {
    root.querySelector("form[aria-busy]")?.removeAttribute("aria-busy");
  });
}

function play(root) {
  const { room } = root.dataset;
  let race = root;
  let submitting = false;
  let polling = false;
  let timer;
  let ticker;
  const visits = new Map();
  const wide = window.matchMedia("(min-width: 821px)");
  const targetSize = new ResizeObserver(([entry]) => {
    race.style.setProperty("--target-height", `${entry.target.offsetHeight}px`);
  });
  const navigation = performance.getEntriesByType("navigation")[0];
  let offset =
    Number(race.dataset.now) - (navigation?.responseStart || performance.now());

  // A delayed response must not make the clock go backwards.
  function sync(now) {
    offset = Math.max(offset, Number(now) - performance.now());
  }

  function elapsed() {
    return performance.now() + offset - Number(race.dataset.start);
  }

  function route(open = wide.matches) {
    const history = race.querySelector(".race-history");
    if (!history) return;
    history.open = open;
    const trail = history.querySelector(".race-trail");
    trail.scrollTop = trail.scrollHeight;
  }

  function message(text, retry = false) {
    const error = race.querySelector("[data-error]");
    error.textContent = text;
    if (retry) {
      const link = document.createElement("a");
      link.href = room;
      link.textContent = "Refresh race";
      error.append(" ", link);
    }
    error.hidden = !text;
  }

  function reload() {
    submitting = true;
    window.history.replaceState(null, "", room);
    window.location.reload();
  }

  function show(previous, open) {
    sharing(race);
    targetSize.disconnect();
    const target = race.querySelector(".race-target");
    if (target) {
      targetSize.observe(target);
      route(open);
      seasons(race, previous?.season);
    }

    clearInterval(ticker);
    const clock = race.querySelector("[data-clock]");
    if (!clock) return;
    const tick = () => {
      const ms = elapsed();
      const s = Math.max(0, Math.floor(ms / 1000));
      const time =
        race.dataset.phase === "countdown"
          ? String(Math.max(0, Math.ceil(-ms / 1000)) || "Go")
          : `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
      if (time !== clock.textContent) clock.textContent = time;
    };
    tick();
    ticker = setInterval(tick, 100);
  }

  // A move, the end of a countdown and the other player's finish all update
  // the same server-rendered room. Keep navigation and the rest of the page.
  async function render(response, button) {
    const current = race;
    if (response.status >= 500) throw new Error();
    if (!response.ok || response.url !== new URL(room, window.location).href) {
      reload();
      return;
    }
    const text = await response.text();
    if (!button && (submitting || current !== race)) return;
    const html = new DOMParser().parseFromString(text, "text/html");
    const next = html.querySelector("[data-room]");
    if (!next) {
      reload();
      return;
    }
    sync(next.dataset.now);
    // An incoming rematch should leave the routes you're reading in place.
    if (
      race.dataset.phase === "finished" &&
      next.dataset.phase === "finished" &&
      next.dataset.start === race.dataset.start
    ) {
      const actions = race.querySelector(".race-next form");
      const updated = next.querySelector(".race-next form");
      if (actions && updated) {
        const focused = actions.contains(document.activeElement);
        actions.replaceWith(updated);
        if (focused)
          updated.querySelector("button").focus({ preventScroll: true });
        race.dataset.version = next.dataset.version;
        message("");
        return;
      }
    }

    const form = button?.form;
    if (form?.dataset.board) {
      visits.set(form.dataset.board, {
        top: window.scrollY,
        season: form.querySelector("[data-season]")?.value,
        link: button.value,
      });
    }
    const open = form?.querySelector(".race-history")?.open;
    const previous = button?.matches(".race-back")
      ? visits.get(next.querySelector("[data-board]")?.dataset.board)
      : null;
    if (next.dataset.start !== race.dataset.start) visits.clear();
    race.replaceWith(next);
    race = next;
    if (window.location.hash) window.history.replaceState(null, "", room);
    show(previous, open);
    window.scrollTo(0, previous?.top || 0);
    const origin =
      previous &&
      race.querySelector(
        `button[name="go"][value="${CSS.escape(previous.link)}"]:not(.race-back)`,
      );
    (origin || race.querySelector("h1"))?.focus({ preventScroll: true });
  }

  function schedule(callback, retry = false) {
    clearTimeout(timer);
    if (submitting || document.hidden || race.hasAttribute("data-solo")) return;
    // During the countdown the next useful update is at the starting gun.
    const wait =
      race.dataset.phase === "countdown" ? Math.max(150, -elapsed() + 1) : 1250;
    timer = setTimeout(callback, retry ? 2000 : wait);
  }

  async function poll() {
    clearTimeout(timer);
    if (submitting || document.hidden || polling) return;
    polling = true;
    let retry = false;
    const current = race;
    try {
      const options = { cache: "no-store", signal: AbortSignal.timeout(10000) };
      if (race.dataset.phase !== "countdown") {
        const response = await fetch(`${room}?state=1`, options);
        if (submitting || current !== race) return;
        if (response.redirected || response.status === 404) {
          reload();
          return;
        }
        if (!response.ok) throw new Error();
        const state = await response.json();
        if (submitting || current !== race) return;
        sync(state.now);
        if (state.version === race.dataset.version) {
          message("");
          const other = race.querySelector("[data-other]");
          if (other) {
            const n = state.other_clicks;
            const count = `${n} ${race.dataset.unit}${n === 1 ? "" : "s"}`;
            if (other.textContent !== count) other.textContent = count;
            const finished = race.querySelector("[data-other-finished]");
            if (finished?.hidden && state.other_finished)
              finished.hidden = false;
          }
          return;
        }
      }
      const response = await fetch(room, options);
      if (!submitting && current === race) await render(response);
    } catch {
      if (!submitting && current === race) {
        retry = true;
        message("Reconnecting…");
      }
    } finally {
      polling = false;
      schedule(poll, retry);
    }
  }

  document.addEventListener("submit", async (event) => {
    const form = event.target;
    const button = event.submitter;
    if (!race.contains(form) || !button) return;
    if (submitting) {
      event.preventDefault();
      return;
    }
    submitting = true;
    if (!form.querySelector("[name=round]")) return;
    event.preventDefault();
    message("");
    form.setAttribute("aria-busy", "true");
    button.setAttribute("aria-busy", "true");
    try {
      const body = new URLSearchParams(new FormData(form));
      body.set(button.name, button.value);
      body.set("inline", "1");
      const response = await fetch(room, {
        method: "POST",
        body,
        signal: AbortSignal.timeout(10000),
      });
      await render(response, button);
    } catch {
      form.removeAttribute("aria-busy");
      button.removeAttribute("aria-busy");
      message("Couldn’t confirm that move.", true);
    } finally {
      submitting = false;
      schedule(poll);
    }
  });

  show();
  wide.addEventListener("change", () => route());
  schedule(poll);
  document.addEventListener("visibilitychange", poll);
  window.addEventListener("online", poll);
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) reload();
  });
}

const root = document.querySelector("[data-link-race]");
if (root.dataset.room) play(root);
else if (root.matches(".race-lobby")) setup(root);
else sharing(root);
