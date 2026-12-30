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
  const jump = schedule.querySelector("#jump-week");
  const empty = schedule.querySelector("#noevents");
  const table = schedule.querySelector("table.dates");
  const calendar = document.createElement("div");
  const params = new URLSearchParams(window.location.search);
  const today = new Intl.DateTimeFormat("sv-SE", {
    timeZone: "America/New_York",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  }).format(new Date());
  const day = (iso) => new Date(`${iso}T12:00:00Z`);
  const monthName = (iso, month = "long") =>
    day(iso).toLocaleString("en-US", { month, timeZone: "UTC" });
  const monday = (iso) => {
    const date = day(iso);
    date.setUTCDate(date.getUTCDate() - ((date.getUTCDay() + 6) % 7));
    return date.toISOString().slice(0, 10);
  };
  const span = (name, label) => {
    const el = document.createElement("span");
    el.className = name;
    el.textContent = label;
    return el;
  };
  function range(start, end, brief) {
    const label = (iso) => {
      const n = Number(iso.slice(-2));
      if (brief) return n.toString();
      const suffix =
        n >= 11 && n <= 13 ? "th" : ["th", "st", "nd", "rd"][n % 10] || "th";
      return n + suffix;
    };
    if (start === end) return label(start);
    const crossed = start.slice(0, 7) !== end.slice(0, 7);
    return (
      label(start) +
      (brief ? "–" : " – ") +
      (crossed ? `${monthName(end, "short")} ` : "") +
      label(end)
    );
  }

  // Use the server's accessible event listing as the single source of dates, links and notes.
  const weeks = new Map();
  const months = new Map();
  table.querySelectorAll("tr[data-end]").forEach((row) => {
    const start = row.querySelector("time").dateTime;
    const { end, tags } = row.dataset;
    const event = { start, end, tags: tags.split(" "), row };
    const week = monday(start);
    if (!weeks.has(week)) weeks.set(week, []);
    weeks.get(week).push(event);
    [start, end].forEach((date) => {
      const key = date.slice(0, 7);
      if (!months.has(key)) months.set(key, date);
      if (date === start) months.set(key, row.closest("tbody").dataset.month);
    });
  });
  // A December–January tournament also belongs in the January filter.
  period.querySelectorAll("[data-month]").forEach((option) => option.remove());
  Array.from(months.keys())
    .sort()
    .forEach((key) => {
      const option = new Option(monthName(months.get(key)), months.get(key));
      option.dataset.month = key;
      period.add(option);
    });
  [period, format].forEach((select) => {
    const value = params.get(select.id);
    const match = Array.from(select.options).find(
      (option) =>
        option.value === value || (value && option.dataset.month === value),
    );
    if (match) select.value = match.value;
  });

  function host(event, lead, note) {
    const cell = document.createElement("td");
    const title = event.row.querySelector("th").cloneNode(true);
    const formatLabel = event.row.querySelector(".event-format");
    const info = document.createElement("small");
    if (!formatLabel.querySelector(".sr-only"))
      info.append(formatLabel.textContent.trim());
    title.querySelectorAll("small").forEach((detail) => {
      if (detail.classList.contains("unsanctioned"))
        cell.classList.add("other");
      if (info.hasChildNodes()) info.append(" · ");
      info.append(...detail.childNodes);
      detail.remove();
    });
    cell.append(...title.childNodes);
    if (event.start !== lead.start || event.end !== lead.end) {
      cell.append(` (${event.row.querySelector("time").textContent})`);
    }
    if (note) cell.append(` ${note}`);
    if (info.hasChildNodes()) cell.append(" ", info);
    cell.dataset.tags = event.tags.join(" ");
    cell.dataset.end = event.end;
    return cell;
  }

  function draw() {
    const fragment = document.createDocumentFragment();
    let count = 0;
    let body;
    let month;
    let target;
    let sawPast = false;
    weeks.forEach((group) => {
      const events = group.filter((event) => {
        const when = period.value;
        const key = when.slice(0, 7);
        return (
          when === "all" ||
          (when === "next" && event.end >= today) ||
          (when === "past" && event.end < today) ||
          event.start.startsWith(key) ||
          event.end.startsWith(key)
        );
      });
      const meetings = events.filter((e) => e.tags.includes("meeting"));
      const hosts = events.filter((e) => !e.tags.includes("meeting"));
      const shown = hosts.filter(
        (e) => !format.value || e.tags.includes(format.value),
      );
      const showMeetings = !format.value || format.value === "meeting";
      if (!shown.length && !(showMeetings && meetings.length)) return;
      const lead =
        shown.find((e) => !e.tags.includes("non-sanctioned")) ||
        shown[0] ||
        meetings[0];
      const { start, end } = lead;
      if (month !== start.slice(0, 7)) {
        month = start.slice(0, 7);
        const grid = document.createElement("table");
        grid.className = "weekends";
        grid.createCaption().textContent = monthName(start);
        body = grid.createTBody();
        fragment.append(grid);
      }
      const visible = showMeetings ? shown.concat(meetings) : shown;
      const past = visible.every((e) => e.end < today);
      const active = visible.some((e) => e.start <= today && e.end >= today);
      const row = body.insertRow();
      row.tabIndex = -1;
      row.dataset.hosts = String(shown.length);
      row.style.setProperty("--hosts", Math.max(1, shown.length));
      const heading = document.createElement("th");
      heading.scope = "row";
      const time = document.createElement("time");
      time.dateTime = start;
      if (past) {
        sawPast = true;
        row.className = "past-week";
        time.append(span("sr-only", "Completed "), span("tick", "✓"));
      } else if (active) {
        row.className = "this-week";
      }
      if (!past && (!target || active)) target = row;
      time.append(
        span("full", range(start, end, false)),
        span("brief", range(start, end, true)),
      );
      heading.append(time);
      if (active) heading.append(span("now", "In progress"));
      row.append(heading);
      const note = meetings.length
        ? `(${meetings
            .map((e) => e.row.querySelector("th").textContent.trim())
            .join(" and ")})`
        : "";
      if (shown.length) {
        if (note && hosts.length !== 1) heading.append(span("meetings", note));
        shown.forEach((event) =>
          row.append(host(event, lead, hosts.length === 1 ? note : "")),
        );
      } else {
        const cell = row.insertCell();
        cell.colSpan = 3;
        cell.dataset.tags = "meeting";
        cell.dataset.end = end;
        cell.textContent = note.slice(1, -1);
      }
      while (shown.length && row.cells.length < 4) {
        const filler = row.insertCell();
        filler.className = "none";
        filler.setAttribute("aria-hidden", "true");
      }
      count += 1;
    });
    calendar.replaceChildren(fragment);
    empty.hidden = count > 0;
    jump.hidden = !target || !sawPast;
    if (!jump.hidden) {
      jump.textContent = target.classList.contains("this-week")
        ? "This week ↓"
        : "Next weekend ↓";
      jump.onclick = () => {
        target.focus({ preventScroll: true });
        target.scrollIntoView({ block: "center" });
      };
    }
    controls.querySelector("#total").textContent =
      count + (count === 1 ? " weekend" : " weekends");
  }
  function apply() {
    draw();
    const url = new URL(window.location.href);
    url.searchParams.set("period", period.value);
    if (format.value) url.searchParams.set("format", format.value);
    else url.searchParams.delete("format");
    window.history.replaceState(window.history.state, "", url);
  }
  controls.addEventListener("change", apply);
  empty.querySelector("button").addEventListener("click", () => {
    format.value = "";
    period.value = "all";
    apply();
    period.focus();
  });
  draw();
  table.replaceWith(calendar);
  controls.append(schedule.querySelector("header nav"));
  controls.hidden = false;
})();
