(() => {
  const schedule = document.getElementById("schedule");
  const seasons = schedule.querySelector("#seasons");
  seasons.addEventListener("toggle", () => {
    const current = seasons.querySelector('[aria-current="page"]');
    if (seasons.open && current) {
      const menu = current.parentElement;
      menu.scrollTop =
        current.offsetTop - (menu.clientHeight - current.clientHeight) / 2;
    }
  });
  document.addEventListener("click", (event) => {
    if (!seasons.contains(event.target)) seasons.open = false;
  });
  seasons.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      seasons.open = false;
      seasons.querySelector("summary").focus();
    }
  });

  const controls = schedule.querySelector(".filters");
  if (!controls) return;

  const period = controls.querySelector("#period");
  const format = controls.querySelector("#format");
  const earlier = controls.querySelector("#earlier");
  const empty = schedule.querySelector("#noevents");
  const rows = Array.from(schedule.querySelectorAll("tr[data-end]"));
  const months = schedule.querySelectorAll("tbody[data-month]");
  // Inclusive local end dates, including tournaments still in progress.
  const today = new Intl.DateTimeFormat("sv-SE", {
    timeZone: "America/New_York",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  }).format(new Date());
  const upcoming = (row) => row.dataset.end >= today;
  const hasUpcoming = rows.some(upcoming);
  const hasPast = rows.some((row) => !upcoming(row));
  if (!hasUpcoming) period.value = "all";
  earlier.hidden = !hasPast || !hasUpcoming;

  // Keep a filtered schedule shareable and intact after opening a tournament.
  const params = new URLSearchParams(window.location.search);
  [period, format].forEach((select) => {
    const value = params.get(select.id);
    if (Array.from(select.options).some((option) => option.value === value))
      select.value = value;
  });

  function filter({ persist = false } = {}) {
    const range = period.value;
    let count = 0;
    rows.forEach((row) => {
      const inPeriod =
        range === "all" ||
        range === row.parentElement.dataset.month ||
        (range === "next" && upcoming(row)) ||
        (range === "past" && !upcoming(row));
      const matches =
        !format.value || row.dataset.tags.split(" ").includes(format.value);
      row.hidden = !inPeriod || !matches;
      if (!row.hidden) count += 1;
    });
    months.forEach((month) => {
      month.toggleAttribute(
        "hidden",
        !month.querySelector("tr[data-end]:not([hidden])"),
      );
    });
    if (persist) {
      const url = new URL(window.location.href);
      url.searchParams.set("period", period.value);
      if (format.value) url.searchParams.set("format", format.value);
      else url.searchParams.delete("format");
      window.history.replaceState(window.history.state, "", url);
    }
    earlier.textContent = range === "past" ? "Upcoming" : "Past events";
    controls.querySelector("#total").textContent =
      count + (count === 1 ? " event" : " events");
    empty.hidden = count !== 0;
  }
  const apply = () => filter({ persist: true });
  controls.addEventListener("change", apply);
  earlier.addEventListener("click", () => {
    period.value = period.value === "past" ? "next" : "past";
    apply();
  });
  empty.querySelector("button").addEventListener("click", () => {
    format.value = "";
    period.value = "all";
    apply();
    period.focus();
  });
  filter();
  controls.hidden = false;
})();
