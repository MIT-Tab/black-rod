function wrapTournament(link) {
  if (
    link.childNodes.length !== 1 ||
    link.firstChild.nodeType !== Node.TEXT_NODE
  )
    return;
  const name = link.textContent;
  // Joint hosts such as WashU/Villanova can break at the slash.
  if (/\S\/\S/.test(name)) {
    const [first, ...hosts] = name.split("/");
    link.replaceChildren(first);
    hosts.forEach((host) =>
      link.append("/", document.createElement("wbr"), host),
    );
    return;
  }

  // Keep "of Chicago" together if it's about as long as "University".
  const parts = name.match(/^(.* )((?:of|and) \S+)(.*)$/);
  if (!parts) return;
  const [, start, phrase, end] = parts;
  const longest = Math.max(...name.split(" ").map((word) => word.length));
  if (phrase.length > longest + 1) return;
  const pair = document.createElement("span");
  pair.className = "standings-phrase";
  pair.textContent = phrase;
  link.replaceChildren(start, pair, end);
}

function standingLabel(cell) {
  const existing = cell.querySelector(".standings-label");
  if (existing) return existing;

  let label = cell.cellIndex >= 4 && cell.querySelector("a, .marker-name");
  if (label) {
    wrapTournament(label);
  } else {
    label = document.createElement("span");
    label.append(...cell.childNodes);
    cell.append(label);
  }
  label.classList.add("standings-label");
  return label;
}

// Keep the score and the link separate. Only condense a label if a single
// word is wider than its column after the browser has wrapped it.
function fitStandings(table) {
  if (!table.offsetWidth) return;
  table.classList.add("fitted-standings");
  const cells = [...table.querySelectorAll("th, td:not([colspan])")].filter(
    (cell) =>
      cell.clientWidth &&
      (cell.scrollWidth > cell.clientWidth ||
        cell.querySelector(".standings-label")),
  );
  const labels = cells.map(standingLabel);

  // Read untransformed widths as a batch before updating any labels.
  const scales = labels.map((label, i) => {
    const cell = cells[i];
    const padding = parseFloat(getComputedStyle(cell).paddingLeft);
    return (cell.clientWidth - padding * 2) / label.offsetWidth;
  });
  labels.forEach((label, i) => {
    label.style.setProperty("--label-scale", Math.min(scales[i], 1));
  });
}

export default function initStandings() {
  const tables = document.querySelectorAll(".standings-scroll > table");
  if (!tables.length) return;
  const narrow = window.matchMedia("(max-width: 991.98px)");
  function update(table) {
    if (narrow.matches) fitStandings(table);
  }
  const observer = new ResizeObserver((entries) => {
    // Wrapping can change the observed height. Finish this resize cycle first.
    requestAnimationFrame(() =>
      entries.forEach(({ target }) => update(target)),
    );
  });
  tables.forEach((table) => {
    update(table);
    observer.observe(table);
    if (table.closest("#standings-replay-root")) {
      new MutationObserver(() => update(table)).observe(table.tBodies[0], {
        childList: true,
      });
    }
  });
  if (document.fonts.status === "loading")
    document.fonts.ready.then(() => tables.forEach(update));
}
