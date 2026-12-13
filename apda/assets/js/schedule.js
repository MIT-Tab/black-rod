(() => {
  const schedule = document.getElementById("schedule");
  const seasons = schedule.querySelector("#seasons");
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
  const rows = Array.from(schedule.querySelectorAll("tbody tr"));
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

  function filter() {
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
    earlier.textContent = range === "past" ? "Upcoming" : "Past events";
    controls.querySelector("#total").textContent =
      count + (count === 1 ? " event" : " events");
    empty.hidden = count !== 0;
  }
  controls.addEventListener("change", filter);
  earlier.addEventListener("click", () => {
    period.value = period.value === "past" ? "next" : "past";
    filter();
  });
  empty.querySelector("button").addEventListener("click", () => {
    format.value = "";
    period.value = "all";
    filter();
    period.focus();
  });
  filter();
  controls.hidden = false;
})();
