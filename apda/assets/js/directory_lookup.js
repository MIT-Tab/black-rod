// Keep the server's paginated results and form controls. A phone gets one
// searchable name column and the same filter sheet as the media listings.
function combineNames(table, small, sheet) {
  const [header, ...rows] = table.rows;
  const first = header.cells[1];
  const last = header.cells[2];
  const order = first.querySelector("a");
  const byFirst = order.cloneNode(false);
  byFirst.textContent = "Sort by first name";
  sheet.querySelector(".lookup-exact").append(byFirst);
  const column = last.cloneNode(true);
  column.querySelector("a").firstChild.textContent = "Debater";
  const people = rows
    .filter((row) => row.cells.length === 5)
    .map((row) => {
      const name = row.cells[1].cloneNode(true);
      const family = row.cells[2].textContent.trim();
      if (family && family !== "—") name.querySelector("a").append(" ", family);
      return [row.cells[1], row.cells[2], name];
    });
  const sync = () => {
    // Keep both native sort links and restore the original cells at desktop widths.
    [[first, last, column], ...people].forEach(([given, family, full]) => {
      if (small.matches) {
        given.replaceWith(full);
        family.remove();
      } else if (full.isConnected) {
        full.replaceWith(given, family);
      }
    });
  };
  sync();
  small.addEventListener("change", sync);
}

export default function initDirectoryLookup(main) {
  const form = main.querySelector(".directory-search");
  const fields = form.querySelector(".extra-fields");
  const more = form.querySelector(".more-fields");
  const sheet = form.querySelector("dialog");
  const trigger = main.querySelector(".lookup-trigger");
  if (!fields || !sheet?.showModal || !trigger) return;
  const small = window.matchMedia("(max-width:991.98px)");
  const body = sheet.querySelector(".lookup-body");
  const close = sheet.querySelector(".lookup-close");
  const inputs = Array.from(fields.querySelectorAll("input,select"));
  const active = inputs.filter(
    (field) => field.value && field.name !== "season_filter_0",
  );
  const tags = document.createElement("div");
  tags.className = "lookup-tags";
  active.forEach((field) => {
    const remove = document.createElement("a");
    const label = field.selectedOptions?.[0]?.textContent || field.value;
    const prefix =
      field.name === "season_filter_1"
        ? form.elements.season_filter_0.selectedOptions[0].textContent
        : field.labels?.[0]?.textContent;
    const text = ["school", "status", "region"].includes(field.name)
      ? label
      : `${prefix} ${label}`;
    const url = new URL(window.location.href);
    url.searchParams.delete(field.name);
    url.searchParams.delete("page");
    if (field.name === "season_filter_1")
      url.searchParams.delete("season_filter_0");
    remove.textContent = text;
    remove.setAttribute("aria-label", `Remove ${text} filter`);
    remove.href = url.pathname + url.search;
    tags.append(remove);
  });
  if (active.length) {
    trigger.querySelector("span").textContent = `Filters (${active.length})`;
    form.after(tags);
  }
  const season = form.elements.season_filter_1;
  season?.addEventListener("change", () => {
    const mode = form.elements.season_filter_0;
    if (!season.value) mode.value = "";
    else if (!mode.value) mode.value = "competed_during";
  });
  const table = main.querySelector(".directory-results table");
  if (main.dataset.directory === "/core/debaters/" && table)
    combineNames(table, small, fields);
  // Search with Enter, or use the magnifier. Keep empty controls out of links.
  form.addEventListener("formdata", ({ formData }) => {
    Array.from(formData).forEach(([key, value]) => {
      if (!value || (key === "season_filter_0" && !season.value))
        formData.delete(key);
    });
  });
  let draft;
  function restore(values) {
    inputs.forEach((control, i) => {
      const field = control;
      field.value = values?.[i] ?? "";
    });
  }
  function closeSheet() {
    if (!sheet.open) return;
    sheet.close();
    document.documentElement.classList.remove("filters-open");
  }
  function cancel() {
    restore(draft);
    closeSheet();
  }
  form.addEventListener("submit", closeSheet);
  trigger.addEventListener("click", () => {
    draft = inputs.map((field) => field.value);
    sheet.showModal();
    document.documentElement.classList.add("filters-open");
    close.focus({ preventScroll: true });
    body.scrollTop = 0;
  });
  close.addEventListener("click", cancel);
  sheet.addEventListener("cancel", (event) => {
    event.preventDefault();
    cancel();
  });
  sheet.addEventListener("click", (event) => {
    if (event.target === sheet) cancel();
  });
  sheet.querySelector(".lookup-clear").addEventListener("click", () => {
    restore();
  });
  const sync = () => {
    if (sheet.open) cancel();
    if (small.matches) body.append(fields);
    else {
      more.append(fields);
      more.open = true;
    }
    trigger.hidden = !small.matches;
    more.hidden = small.matches;
  };
  main.classList.add("lookup-ready");
  sync();
  small.addEventListener("change", sync);
}
