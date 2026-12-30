// Keep the native result links and dialog controls. These views only rearrange
// the fields that the server chose to show the current visitor.
function element(tag, className, label) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (label) node.textContent = label;
  return node;
}

function text(node) {
  return node?.textContent.trim().replace(/\s+/g, " ") || "";
}

function headings(table, labels) {
  const row = table.createTHead().insertRow();
  labels.forEach((label) => {
    const th = element("th", "", label);
    th.scope = "col";
    row.append(th);
  });
}

function joinLinks(target, links) {
  links.forEach((link, index) => {
    if (index) target.append(index === links.length - 1 ? " and " : ", ");
    target.append(link.cloneNode(true));
  });
}

function disclosure(label, id, panel) {
  const toggle = element("button", "record-toggle", label);
  toggle.type = "button";
  toggle.setAttribute("aria-controls", id);
  toggle.setAttribute("aria-expanded", "false");
  panel.setAttribute("id", id);
  panel.setAttribute("hidden", "");
  toggle.addEventListener("click", () => {
    panel.toggleAttribute("hidden");
    toggle.setAttribute("aria-expanded", String(!panel.hidden));
  });
  return toggle;
}

// Award records can contain several divisions or no placement at all.
// Pivot them by tournament without dropping secondary awards or ties.
function pairAwards(main) {
  const region = main.querySelector(".recorded-rounds");
  if (!region) return;
  const entries = region.querySelectorAll("[data-appearance]");
  if (!entries.length) return;
  const table = element("table", "table paired-results");
  headings(table, [
    "Date",
    "Tournament",
    "Partner",
    "Team",
    "Speaker",
    "Details",
  ]);
  table.tHead.rows[0].lastElementChild.innerHTML =
    '<span class="sr-only">Details</span>';
  entries.forEach((entry, index) => {
    const body = table.createTBody();
    const row = body.insertRow();
    const [event, date, season] = entry.cells;
    const partner = entry.querySelector(".round-season + td:not(:has(button))");
    const card = entry.querySelector("button[data-ui-dialog]");
    const dateCell = row.insertCell();
    dateCell.append(...date.childNodes);
    const name = row.insertCell();
    name.append(...event.childNodes);
    const partnerCell = row.insertCell();
    if (partner) {
      partnerCell.append(...partner.childNodes);
      if (partnerCell.firstChild?.nodeType === Node.TEXT_NODE) {
        const first = partnerCell.firstChild;
        first.textContent = first.textContent.replace(/^\s*Partner:\s*/, "");
      }
    }
    if (!text(partnerCell)) partnerCell.textContent = "—";
    const team = row.insertCell();
    const speaker = row.insertCell();
    const more = row.insertCell();
    const secondary = body.insertRow();
    secondary.className = "award-details";
    const extra = secondary.insertCell();
    extra.colSpan = 6;
    const dateLabel = text(dateCell);
    extra.append(
      element("div", "award-date", `${dateLabel} · ${text(season)}`),
    );
    const partnerInfo = element("div", "award-partner", "Partner: ");
    partnerInfo.append(
      ...Array.from(partnerCell.childNodes, (node) => node.cloneNode(true)),
    );
    extra.append(partnerInfo);
    let award = entry.nextElementSibling;
    while (award?.hasAttribute("data-award")) {
      const [, kind, placement, notes] = award.cells;
      const line = element("div", "award-description");
      line.append(`${text(kind)}: ${text(placement)}`);
      const isTeam = award.dataset.award === "team";
      const cell = isTeam ? team : speaker;
      const finish = element("div");
      const link = notes?.querySelector("a");
      if (link) {
        const jump = link.cloneNode(false);
        jump.textContent = text(placement);
        finish.append(jump);
      } else finish.append(text(placement));
      const division = text(kind).replace(/\s+(Team|Speaker) Award$/, "");
      if (division && division !== "Varsity")
        finish.append(element("small", "division", division));
      cell.append(finish);
      if (text(notes)) line.append(" · ", ...notes.childNodes);
      extra.append(line);
      award = award.nextElementSibling;
    }
    if (!team.childElementCount) team.textContent = "—";
    if (!speaker.childElementCount) speaker.textContent = "—";
    if (card) extra.append(card);
    const details = disclosure("", `appearance-${index}`, secondary);
    details.setAttribute("aria-label", `Details for ${text(name)}`);
    more.append(details);
  });
  region.classList.add("award-list");
  region.classList.remove("recorded-rounds");
  region.setAttribute("aria-label", "Tournament results");
  region.replaceChildren(table);
}

function teamHistory(main) {
  const table = main.querySelector(".team-history");
  if (!table) return;
  const entries = Array.from(table.tBodies[0].rows).filter(
    (row) => row.cells.length >= 6,
  );
  const seasons = new Set();
  entries.forEach((row) => {
    const [, host, date, season, kind, , card] = row.cells;
    const value = text(season);
    seasons.add(value);
    const info = element("small", "team-event-info");
    info.textContent = [date, season, kind]
      .map(text)
      .filter(Boolean)
      .join(" · ");
    if (card?.querySelector("button")) {
      info.append(" · ", card.querySelector("button").cloneNode(true));
    }
    host.append(info);
  });
  if (!seasons.size) return;
  const select = element("select", "team-season");
  select.setAttribute("aria-label", "Team results season");
  select.append(new Option("All seasons", ""));
  Array.from(seasons)
    .sort()
    .reverse()
    .forEach((value) => {
      select.append(new Option(value, value.slice(0, 4)));
    });
  const saved = new URLSearchParams(window.location.search).get("season");
  if (saved && Array.from(select.options).some((opt) => opt.value === saved))
    select.value = saved;
  function show() {
    entries.forEach((row) => {
      row.hidden =
        !!select.value && !text(row.cells[3]).startsWith(select.value);
    });
    main.querySelectorAll(".record-results .nav-link").forEach((link) => {
      const url = new URL(link.href);
      if (select.value) url.searchParams.set("season", select.value);
      else url.searchParams.delete("season");
      link.setAttribute("href", url.href);
    });
  }
  select.onchange = () => {
    const url = new URL(window.location.href);
    if (select.value) url.searchParams.set("season", select.value);
    else url.searchParams.delete("season");
    window.history.replaceState(window.history.state, "", url);
    show();
  };
  main.querySelector(".record-results .card-title").append(select);
  show();
}

// Reuse only the actions the server supplied for this account. Keep the
// original controls in place on desktop and restore them after rotation.
function phoneActions(heading) {
  const links = Array.from(heading.querySelectorAll(":scope > a.btn-sm"));
  const dropdown = heading.querySelector(".dropdown");
  if (!links.length && !dropdown) return null;
  const group = dropdown || element("div", "dropdown");
  group.classList.add("record-actions");
  if (!dropdown) {
    const button = element("button", "dropdown-toggle", "Actions");
    button.type = "button";
    button.setAttribute("data-ui-dropdown", "");
    button.setAttribute("aria-controls", "record-actions");
    button.setAttribute("aria-expanded", "false");
    const menu = element("div", "dropdown-menu dropdown-menu-right");
    menu.id = "record-actions";
    group.append(button, menu);
    heading.append(group);
  }
  const menu = group.querySelector(".dropdown-menu");
  const originals = links.map((link) => {
    const slot = document.createComment("record action");
    link.before(slot);
    return { link, slot, classes: link.className };
  });
  return (mobile) => {
    if (!dropdown) group.hidden = !mobile;
    originals.forEach(({ link, slot, classes }) => {
      link.setAttribute("class", mobile ? "dropdown-item" : classes);
      if (!mobile) slot.after(link);
    });
    if (mobile) menu.prepend(...links);
  };
}

function identity(main) {
  const summary = main.querySelector(".record-summary");
  const heading = summary.querySelector(".results-heading");
  const facts = summary.querySelector(".event-facts");
  const table = summary.querySelector("table");
  if (!table && !facts) return;
  const compact = element("div", "record-brief");
  const label = element("span", "brief-text");
  const history = main.querySelector(".record-history");
  const panel = element("div", "record-details");
  const speakerJump = summary.querySelector(".speaker-jump");
  if (facts) {
    const [, date, , teams] = facts.querySelectorAll("dd");
    label.append(text(date));
    if (/^\d+$/.test(text(teams))) label.append(` · ${text(teams)} teams`);
    const labels = element("div", "facts-labels");
    labels.append(element("span", "", "Field"), element("span", "", "Value"));
    labels.setAttribute("aria-hidden", "true");
    facts.before(labels);
    const id = element("div");
    id.append(
      element("dt", "", "ID"),
      element("dd", "", main.dataset.recordId),
    );
    const name = element("div");
    name.append(
      element("dt", "", "Name"),
      element("dd", "", text(heading.querySelector("h1"))),
    );
    facts.prepend(id, name);
  } else {
    const { rows } = table.tBodies[0];
    if (main.classList.contains("team-record")) {
      joinLinks(label, table.querySelectorAll("li > a:first-child"));
    } else if (main.classList.contains("school-record")) {
      label.append(
        text(rows[0].cells[1]) === "Yes" ? "APDA member" : "Not an APDA member",
      );
    } else {
      const school = rows[0]?.cells[1]?.querySelector("a");
      if (school) label.append(school.cloneNode(true));
      const from = text(rows[1]?.cells[1]);
      const to = text(rows[2]?.cells[1]);
      if (school && from) label.append(" · ");
      label.append(from);
      if (to && from !== to) label.append(` to ${to}`);
    }
    headings(table, ["Field", "Value"]);
    [
      ["Name", text(heading.querySelector("h1"))],
      ["ID", main.dataset.recordId],
    ].forEach(([key, value]) => {
      const row = table.tBodies[0].insertRow(0);
      const title = element("th", "", key);
      title.scope = "row";
      row.append(title, element("td", "", value));
    });
  }
  const toggle = disclosure("Details", "record-details", panel);
  compact.append(label, toggle);
  const narrow = window.matchMedia("(max-width:991.98px)");
  const contents = Array.from(summary.children).filter(
    (child) => child !== heading && child !== speakerJump,
  );
  summary.append(compact, panel);
  panel.append(...contents);
  const actions = phoneActions(heading);
  const sync = () => {
    actions?.(narrow.matches);
    if (narrow.matches && !actions && !speakerJump) heading.append(toggle);
    else if (toggle.parentNode !== compact) compact.append(toggle);
    if (narrow.matches) {
      if (speakerJump) {
        speakerJump.textContent = "Speakers ↓";
        compact.append(speakerJump);
      } else panel.append(history);
      panel.hidden = toggle.getAttribute("aria-expanded") !== "true";
    } else {
      if (speakerJump) {
        speakerJump.textContent = "Jump to speaker results";
        summary.append(speakerJump);
      }
      if (history.parentNode === panel) summary.after(history);
      panel.hidden = false;
    }
  };
  narrow.addEventListener("change", sync);
  sync();
  main.classList.add("ready-record");
}

export default function initPublicRecord() {
  const main = document.querySelector(
    "main.record:is(.tournament-record,.team-record,.school-record,.debater-record)",
  );
  if (
    !main ||
    window.location.pathname.endsWith("/edit") ||
    !main.querySelector(".record-results")
  )
    return;
  pairAwards(main);
  teamHistory(main);
  identity(main);
}
