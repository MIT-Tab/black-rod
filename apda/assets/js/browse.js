import "../css/browse.scss";

// Keep the original server form for saved searches with legacy fields, staff
// actions, disabled JavaScript and unavailable or oversized indexes.
export default async function browse(original) {
  const params = new URLSearchParams(window.location.search);
  const path = original.dataset.directory;
  const here = path === "/core/resources/" ? "media" : path.split("/")[2];
  const allow = original.dataset.random;
  const root = document.createElement("main");
  root.className = `league browse-list database database-list ${here}`;
  const supported = new Set([
    "q",
    "tag",
    "tags",
    "tags_all",
    "tag-match",
    "round",
    "access",
    "person",
    "person-match",
    "type",
    "author",
    "season",
    "kind",
    "teams",
    "points",
    "cards",
    "teams-min",
    "teams-max",
    "points-min",
    "points-max",
    "sort",
    "desc",
    "page",
  ]);
  if (
    [...params.keys()].some((k) => !supported.has(k)) ||
    params.getAll("sort").length > 1 ||
    (params.has("tags_all") && params.has("tags"))
  )
    return;
  let touched = false;
  const interacted = () => {
    touched = true;
  };
  ["input", "click", "focusin"].forEach((name) =>
    original.addEventListener(name, interacted, { once: true }),
  );
  const response = await fetch(`${path}?browse=1`, {
    credentials: "same-origin",
    cache: "no-store",
  });
  if (!response.ok || response.status === 204) return;
  const payload = await response.json();
  if (touched || !original.isConnected || !payload.rows.length) return;
  const tagsByResource = new Map();
  const records = payload.rows.map((row) => {
    if (here === "media")
      tagsByResource.set(
        row[0][0][1].split("/").pop(),
        row[3].map(([name]) => name),
      );
    return row.map((cell) => [
      cell.map(([name]) => name).join(here === "media" ? ", " : " and "),
      ...cell.filter(([, href]) => href),
    ]);
  });
  const defaultSeason = records.some((row) => row[3][0] === payload.season)
    ? payload.season
    : "";
  const facetsById = payload.facets || {};
  const dateOrder = (date) => {
    const old = /^(Spring|Fall) (\d{4})$/i.exec(date);
    return old
      ? Date.UTC(Number(old[2]), old[1] === "Fall" ? 8 : 1)
      : Date.parse(date);
  };
  const slug = (s) =>
    String(s)
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-|-$/g, "");
  const text = (v) =>
    String(v ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  const plain = (s) =>
    String(s)
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "")
      .toLowerCase()
      .replace(/[^\p{L}\p{N}]+/gu, " ")
      .trim();
  const q = (s, d = root) => d.querySelector(s);
  const qa = (s, d = root) => [...d.querySelectorAll(s)];
  const svg = (p, n = 18, cl = "") =>
    `<svg class="${cl}"
      width="${n}"
      height="${n}"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.8"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true">${p}</svg>
      `;
  const icon = (key, size = 18) =>
    svg(
      {
        search:
          '<circle cx="10.5" cy="10.5" r="7.25"/><path d="m16 16 5.5 5.5"/>',
        down: '<path d="m5 9 7 7 7-7"/>',
        close: '<path d="m5 5 14 14M19 5 5 19"/>',
      }[key] || "",
      size,
      key === "search" ? "glass" : "i",
    );
  const link = (href, label, props = "") =>
    href
      ? `<a href="${text(href)}"${props ? ` ${props}` : ""}>${text(label)}</a>`
      : text(label);
  const record = (cell) => {
    if (!cell || cell.length < 2) return text(cell?.[0]);
    let start = 0;
    let result = "";
    cell.slice(1).forEach(([name, href]) => {
      const at = cell[0].indexOf(name, start);
      if (at >= 0 && name) {
        result += text(cell[0].slice(start, at)) + link(href, name);
        start = at + name.length;
      }
    });
    return result + text(cell[0].slice(start));
  };
  const field = (placeholder, id = "find", val = "") =>
    `<div class="field-icon searchbox">${icon("search", 19)}<input
      type="search"
      id="${id}"
      aria-label="${text(placeholder)}"
      placeholder="${text(placeholder)}"
      value="${text(val)}"
      autocomplete="off"
      spellcheck="false">
      </div>
      `;
  const select = (id, label, opts, selected) =>
    `<select id="${id}"
      aria-label="${text(label)}">${opts
        .map(
          ([key, t]) => `
      <option
      value="${text(key)}"${String(selected) === String(key) ? " selected" : ""}>${text(t)}</option>`,
        )
        .join("")}</select>
      `;
  const shortDate = (d, options = { month: "short", day: "numeric" }) =>
    new Date(`${d}T12:00:00`).toLocaleDateString("en-US", options);
  const nonempty = (str, label = "Clear search") =>
    `<div class="empty">
      <p>${text(str)}</p>
      <button
      class="like-link"
      type="button" data-clear>${text(label)}</button>
      </div>
      `;
  /* Directories share their URL, filtering, sort, pagination and responsive presentation.
   Only the record fields and the useful choices differ. Records contain a text value
   followed by any [link text, url] pairs present in the source. */
  const distinct = (items) => [...new Set(items.filter(Boolean))];
  const fieldText = (row, i) => row[i]?.[0] ?? "";
  const known = (v) =>
    !["", "—", "Not recorded", "-1", -1, null, undefined].includes(v);
  const showValue = (v) => (known(v) ? text(v) : "—");
  const resourceId = (r) => r[0][1][1].split("/").filter(Boolean).at(-1);
  const resourceTags = (r) => tagsByResource.get(resourceId(r)) || [];
  const resourceLink = (r) => r[0][1][1];
  const seasonName = (s) => s.replace("-", "–");
  const shortSeason = (y) => text(seasonName(y));
  const collation = new Intl.Collator("en", {
    numeric: true,
    sensitivity: "base",
  });
  const splitAuthors = (r) =>
    r[1].length > 1
      ? r[1].slice(1).map((v) => v[0])
      : fieldText(r, 1).split(", ").filter(Boolean);
  const allTeams = ["Under 32", "32–63", "64–95", "96 or more"];
  const pointValues = [
    "No points",
    "8–15 points",
    "16–17 points",
    "18 or more",
  ];
  const bucket = (values, thresholds, n) => {
    if (!known(n)) return "";
    const idx = thresholds.findIndex((limit) => +n < limit);
    return idx < 0 ? values[values.length - 1] : values[idx];
  };
  const sizeBand = (n) => bucket(allTeams, [32, 64, 96], n);
  const valueBand = (n) => bucket(pointValues, [1, 16, 18], n);
  const roundName = (k) => (/^\d+$/.test(k) ? `Round ${k}` : k);
  const visibility = {
    All: "Public",
    "Accounts Only": "Login required",
    "Debaters in Round": "Debaters only",
  };
  const seasonFacet = {
    key: "season",
    title: "Season",
    type: "season",
    format: seasonName,
  };
  const tagFacet = {
    key: "tag",
    title: "Tags",
    start: true,
    lookup: "Find a tag",
    mode: true,
  };
  const dirs = {
    tournaments: {
      name: "Tournaments",
      noun: "tournament",
      prompt: "Tournament, winner or speaker",
      columns: [
        "ID",
        "Tournament",
        "Date",
        "Season",
        "Teams",
        "Novices",
        "Points",
        "Winning team",
        "Top speaker",
      ],
      groups: [
        { ...seasonFacet, initial: defaultSeason },
        { key: "kind", title: "Tournament type", start: true },
        {
          key: "teams",
          title: "Field size",
          order: allTeams,
          units: "teams",
          numeric: 4,
        },
        {
          key: "points",
          title: "Points",
          order: pointValues,
          units: "points",
          numeric: 6,
        },
        { key: "cards", title: "Results", single: "Tab cards available" },
      ],
      entry(r) {
        const [id, host, date, season, teams, points, win, top] = r.map(
          (c) => c[0],
        );
        const { qual, novices, cards } = facetsById[id] || {};
        return {
          id,
          r,
          host,
          date,
          teams,
          points,
          win,
          top,
          novices,
          cards,
          qual,
          words: plain([host, win, top].join(" ")),
          values: [
            id,
            host,
            dateOrder(date),
            season,
            teams,
            novices,
            points,
            win,
            top,
          ],
          group: {
            season: [season],
            kind: [qual],
            teams: [sizeBand(teams)],
            points: [valueBand(points)],
            cards: cards ? ["Tab cards available"] : [],
          },
        };
      },
    },
    videos: {
      name: "Videos",
      noun: "recording",
      prompt: "Tournament or debater",
      columns: [
        "ID",
        "Tournament",
        "Season",
        "Round",
        "PM",
        "MG",
        "LO",
        "MO",
        "Access",
      ],
      groups: [
        seasonFacet,
        {
          ...tagFacet,
          pinned: ["Law", "IR", "Econ", "Opp Choice", "Gov Win", "Opp Win"],
        },
        { key: "round", title: "Round", format: roundName },
        {
          key: "access",
          title: "Who can watch",
          format: (v) => visibility[v] || v,
        },
        {
          key: "person",
          title: "Debater",
          lookup: "Find a debater",
          mode: true,
        },
      ],
      entry(r) {
        const values = r.map((c) => c[0]);
        const [id, host, season, round, pm, mg, lo, mo, access] = values;
        const people = [pm, mg, lo, mo].filter(known);
        return {
          id,
          r,
          host,
          round,
          season,
          pm,
          mg,
          lo,
          mo,
          access,
          values,
          words: plain([host, ...people].join(" ")),
          url: r[0][1]?.[1],
          group: {
            season: [season],
            tag: facetsById[id] || [],
            round: [round],
            access: [access],
            person: people,
          },
        };
      },
    },
    media: {
      name: "Resources",
      noun: "resource",
      prompt: "Title or keyword",
      columns: ["Title", "Authors", "Type", "Tags", "Created"],
      groups: [
        {
          ...tagFacet,
          pinned: [
            "Novice",
            "Strategy",
            "Theory",
            "Judging",
            "Motions",
            "Equity",
          ],
        },
        { key: "type", title: "Format", start: true },
        { key: "author", title: "Author", lookup: "Find an author" },
      ],
      entry(r) {
        const [title, author, type, tags, date] = r.map((c) => c[0]);
        const id = resourceId(r);
        return {
          id,
          r,
          title,
          author,
          type,
          date,
          words: plain([title, author, tags].join(" ")),
          values: [title, author, type, tags, dateOrder(date)],
          group: {
            tag: resourceTags(r),
            type: [type],
            author: splitAuthors(r),
          },
        };
      },
    },
  };
  function buildIndex(id) {
    const spec = dirs[id];
    const items = records.map(spec.entry);
    const groups = spec.groups.map((g) => {
      const n = new Map();
      items.forEach((item) => {
        distinct(item.group[g.key]).forEach((value) => {
          n.set(value, (n.get(value) || 0) + 1);
        });
      });
      const names = [...n.keys()].sort((a, b) => {
        if (g.order) return g.order.indexOf(a) - g.order.indexOf(b);
        if (g.type === "season") return b.localeCompare(a);
        if (g.key === "kind" || g.key === "type")
          return n.get(b) - n.get(a) || collation.compare(a, b);
        return collation.compare(a, b);
      });
      const values = distinct([
        ...(g.pinned || []).filter((v) => n.has(v)),
        ...names,
      ]);
      return { ...g, values, label: g.format || String };
    });
    return { ...spec, id, groups, items };
  }
  const initDirectory = (spec) => ({
    query: "",
    sort: -1,
    order: 1,
    page: 1,
    selected: Object.fromEntries(
      spec.groups.map((g) => [g.key, g.initial ? [g.initial] : []]),
    ),
    every: {},
    limits: {},
  });
  function readDirectory(spec) {
    const state = initDirectory(spec);
    state.query = params.get("q") || "";
    state.sort = spec.columns.findIndex((n) => slug(n) === params.get("sort"));
    state.order = params.get("desc") === "1" ? -1 : 1;
    state.page = Math.max(1, parseInt(params.get("page"), 10) || 1);
    spec.groups.forEach((g) => {
      let values = params.getAll(g.key);
      if (g.key === "tag" && !values.length)
        values = [...params.getAll("tags_all"), ...params.getAll("tags")]
          .flatMap((v) => v.split(","))
          .map((v) => v.trim());
      if (values.length)
        state.selected[g.key] = g.values.filter(
          (v) =>
            values.includes(v) ||
            (g.key === "tag" &&
              values.some((item) => item.toLowerCase() === v.toLowerCase())) ||
            (g.type === "season" && values.includes(v.slice(0, 4))),
        );
      if (g.mode)
        state.every[g.key] =
          params.get(`${g.key}-match`) === "all" ||
          (g.key === "tag" && params.has("tags_all"));
      if (g.units)
        state.limits[g.key] = ["min", "max"].map((k) => {
          const x = params.get(`${g.key}-${k}`);
          return /^\d{1,5}$/.test(x) ? x : "";
        });
    });
    return state;
  }
  function directoryUrl(spec, s) {
    const url = new URL(window.location.href);
    const p = new URLSearchParams();
    if (s.query) p.set("q", s.query);
    spec.groups.forEach((g) => {
      const chosen = s.selected[g.key];
      if (g.initial && !chosen.length) p.set(g.key, "all");
      chosen.forEach((v) => {
        if (v !== g.initial) p.append(g.key, v);
      });
      if (g.mode && s.every[g.key]) p.set(`${g.key}-match`, "all");
      if (g.units)
        Array.from(["min", "max"].entries()).forEach(([i, label]) => {
          if (s.limits[g.key][i] !== "")
            p.set(`${g.key}-${label}`, s.limits[g.key][i]);
        });
    });
    if (s.sort !== -1) {
      p.set("sort", slug(spec.columns[s.sort]));
      if (s.order === -1) p.set("desc", "1");
    }
    if (s.page > 1) p.set("page", s.page);
    url.search = p.toString();
    url.hash = "";
    if (url.href !== window.location.href)
      window.history.replaceState(window.history.state, "", url);
  }
  function directoryMatch(spec, s) {
    const exact = /^#(\d+)$/.exec(s.query.trim());
    const words = plain(s.query).split(" ").filter(Boolean);
    const found = [];
    const counts = Object.fromEntries(
      spec.groups.map((g) => [g.key, new Map()]),
    );
    spec.items.forEach((entry) => {
      if (
        exact
          ? entry.id !== exact[1]
          : words.length &&
            !words.every(
              (word) => entry.words.includes(word) || entry.id === word,
            )
      )
        return;
      // An OR choice shows its own count with the other groups applied. An AND choice
      // reports the intersection so a reader can see the effect of adding the next tag.
      let missed = null;
      const tooMany = spec.groups.some((g) => {
        const k = g.key;
        const choices = s.selected[k];
        const v = entry.group[k];
        let ok =
          !choices.length ||
          (s.every[k]
            ? choices.every((t) => v.includes(t))
            : choices.some((t) => v.includes(t)));
        if (g.units) {
          const [lo, hi] = s.limits[k];
          const x = entry.values[g.numeric];
          if (lo || hi)
            ok = known(x) && (!lo || +x >= +lo) && (!hi || +x <= +hi);
        }
        if (!ok) {
          if (missed || s.every[k]) return true;
          missed = k;
        }
        return false;
      });
      if (tooMany) return;
      if (!missed) found.push(entry);
      spec.groups.forEach((g) => {
        if (missed && missed !== g.key) return;
        const m = counts[g.key];
        distinct(entry.group[g.key]).forEach((v) => {
          m.set(v, (m.get(v) || 0) + 1);
        });
      });
    });
    if (s.sort !== -1)
      found.sort((a, b) => {
        const x = a.values[s.sort];
        const y = b.values[s.sort];
        if (!known(x) || !known(y)) return Number(known(y)) - Number(known(x));
        if (typeof x === "number" && typeof y === "number")
          return s.order * (x - y);
        return s.order * collation.compare(String(x), String(y));
      });
    return { found, counts };
  }

  function facetHtml(g) {
    const k = g.key;
    if (g.type === "season")
      return `<div class="season-field">
      <label for="season">Season</label>
      ${select("season", "Season", [["", "All seasons"], ...g.values.map((v) => [v, g.label(v)])], g.initial || "")}
      </div>
      `;
    const choices = g.values
      .map(
        (v) =>
          `<label class="check-row">
      <input
      type="checkbox"
      name="${k}"
      value="${text(v)}">
      <span>${text(g.label(v))}</span>
      <span class="option-count"></span>
      </label>
      `,
      )
      .join("");
    if (g.single)
      return `<div class="facet single" data-facet="${k}">${choices}</div>`;
    const mode = g.mode
      ? `<div class="match-mode"
      role="group"
      aria-label="Match ${k === "tag" ? "tags" : "debaters"}">
      <span>Match</span>
 ${["any", "all"].map((m) => `<label><input type="radio" name="${k}-mode" value="${m}">${m}</label>`).join("")}</div>`
      : "";
    const range = g.units
      ? `<details class="within"><summary>Exact range</summary><div class="range-fields">
 ${["min", "max"]
   .map(
     (t, i) => `<label>${i ? "To" : "From"}<input
      type="number"
      min="0"
      inputmode="numeric"
      max="99999"
      step="1"
      name="${k}-${t}"
      aria-label="${i ? "Maximum" : "Minimum"} ${g.units}">
      </label>
      `,
   )
   .join("")}</div>
      <p
      class="range-error"
      role="status" hidden>Minimum exceeds maximum.</p>
      </details>`
      : "";
    return `<details class="facet"
      data-facet="${k}"${g.start ? " open" : ""}>
      <summary>${text(g.title)}
      <span class="chosen-count"></span>
      ${icon("down", 16)}</summary>
 <div class="facet-body">${mode}${g.lookup ? field(g.lookup, `${k}-lookup`) : ""}
 <div class="facet-items">${choices}</div><p class="missing-choice" hidden>No matches</p>
 ${
   g.values.length > 6
     ? `
      <button
      type="button"
      class="more-options"
      aria-expanded="false">
      </button>
      `
     : ""
 }${range}</div>
      </details>`;
  }
  const sliderIcon = svg(
    '<path d="M3 6h5m4 0h9M3 17h11m4 0h3"/><circle cx="10" cy="6" r="2.4"/><circle cx="16" cy="17" r="2.4"/>',
    18,
  );
  function directoryPage(spec) {
    return `<div class="list-shell">
 <aside class="filter-rail"><form class="frame facets" id="refinements" autocomplete="off">
 <header class="filter-actions"><h2 id="filters-title">Filters</h2>
 <button type="button"
      class="like-link"
      id="reset-filter">Clear all</button>
      <button
      type="button"
      class="close-panel"
      aria-label="Cancel filters">${icon("close", 21)}</button>
      </header>
 <div class="facet-groups">
      <details class="facet ordering">
      <summary>Sort by <span id="order-label"></span>
      ${icon("down", 16)}</summary>
      <div class="order-controls">
      ${select("order-by", "Sort results", [["-1", "Default"], ...spec.columns.map((x, i) => [i, x])], -1)}
      <button
      type="button"
      id="reverse"
      aria-label="Reverse sort order">↑</button>
      </div>
      </details>${spec.groups.map(facetHtml).join("")}</div>
 <footer class="submit-row"><button type="submit" id="submit-filter" class="btn">Show results</button></footer>
 </form></aside>
 <section class="frame db-directory" id="directory-results" aria-labelledby="directory-title" tabindex="-1">
 <div class="directory-head">
      <h1
      id="directory-title">${spec.name}</h1>
      <span
      id="list-count"
      role="status"
      aria-live="polite">
      </span>
 <button type="button"
      class="btn toggle-options"
      aria-haspopup="dialog"
      aria-controls="filters-modal">${sliderIcon} <span>Filters</span>
      </button>
 ${field(spec.prompt, "find", params.get("q") || "")}</div>
 <div class="applied" aria-label="Current filters"></div>
 <div id="list"></div><nav class="pager" aria-label="Result pages"></nav>
 <div class="browse-actions">
      ${here === "videos" ? '<button type="button" class="random-video">Random video</button>' : ""}
      <a href="?classic=1">Advanced search</a>
      </div>
 </section></div>
 <dialog class="filters-modal" id="filters-modal" aria-labelledby="filters-title"></dialog>`;
  }
  const tagButton = (tag, n = "tag") =>
    `<button type="button" data-facet-key="${n}" data-quick="${text(tag)}">${text(tag)}</button>`;
  const tagLine = (tags) =>
    tags.length ? tags.map((t) => tagButton(t)).join(", ") : "—";
  const watchLink = (entry) =>
    link(
      entry.url,
      entry.host,
      `aria-label="${text(
        [entry.host, roundName(entry.round), entry.season].join(", "),
      )}"`,
    );
  const shortDateCell = (v, phone) => {
    if (!/^\d\d\/\d\d\/\d{4}$/.test(v)) return text(v);
    const [m, d, y] = v.split("/");
    return phone
      ? shortDate(`${y}-${m}-${d}`)
      : v.replace(/\/20(\d\d)$/, "/$1");
  };
  const expansion = (r, open, label) =>
    `<button class="row-info"
      type="button"
      aria-label="${text(`Details for ${label}`)}"
      aria-expanded="${open}"
      aria-controls="extra-${r.id}"
      data-more="${r.id}">${icon("down", 18)}</button>
      `;
  const miniFacts = (values) =>
    `<dl class="more-facts">${values.map(([k, v]) => `<div><dt>${k}</dt><dd>${v || "—"}</dd></div>`).join("")}</dl>`;
  const shortResource = (r) => link(resourceLink(r.r), r.title);
  const presentation = {
    tournaments: {
      visible: (sz) =>
        ({
          wide: [0, 1, 2, 3, 4, 5, 6, 7, 8],
          mid: [2, 1, 4, 6, 7, 8],
          phone: [2, 1, 4, 6],
        })[sz],
      cell: (e, sz, s) => {
        const year =
          sz === "phone" && !s.selected.season.length && e.date.includes("/");
        const date =
          shortDateCell(e.date, sz === "phone") +
          (year
            ? `<span class="cell-year">${text(e.date.slice(-4))}</span>`
            : "");
        return [
          record(e.r[0]),
          record(e.r[1]),
          date,
          shortSeason(e.group.season[0]),
          showValue(e.teams),
          showValue(e.novices),
          showValue(e.points),
          record(e.r[6]),
          record(e.r[7]),
        ];
      },
      extra: (e, sz) =>
        miniFacts([
          ...(sz === "phone"
            ? [
                ["Winner", record(e.r[6])],
                ["Top speaker", record(e.r[7])],
              ]
            : []),
          ["Type", showValue(e.qual)],
          ["Novices", showValue(e.novices)],
          ["Season", shortSeason(e.group.season[0])],
          ["Tournament", link(e.r[0][1]?.[1], `#${e.id}`)],
          ...(e.cards ? [["Results", link(e.cards, "Tab cards")]] : []),
        ]),
    },
    videos: {
      visible: (sz) =>
        sz === "wide" ? [0, 1, 2, 3, 4, 5, 6, 7, 8] : [1, 2, 3, 4, 5, 6, 7],
      cell: (e) => [
        record(e.r[0]),
        watchLink(e),
        shortSeason(e.season),
        text(e.round),
        showValue(e.pm),
        showValue(e.mg),
        showValue(e.lo),
        showValue(e.mo),
        text(visibility[e.access] || e.access),
      ],
      extra: (e) =>
        miniFacts([
          ["Recording", link(e.url, `#${e.id}`)],
          ["Access", text(e.access)],
          ["Tags", tagLine(e.group.tag)],
        ]),
    },
    media: {
      visible: (sz) =>
        ({ wide: [0, 1, 2, 3, 4], mid: [0, 1, 2, 3], phone: [0, 1] })[sz],
      cell: (e) => [
        shortResource(e),
        record(e.r[1]) || "—",
        tagButton(e.type, "type"),
        tagLine(e.group.tag),
        text(e.date),
      ],
      extra: (e, sz) =>
        miniFacts([
          ...(sz === "phone"
            ? [
                ["Format", tagButton(e.type, "type")],
                ["Tags", tagLine(e.group.tag)],
              ]
            : []),
          ["Created", text(e.date)],
          ["Record", link(e.r[0][1]?.[1], `#${e.id}`)],
        ]),
    },
  };
  function sortHeading(spec, s, index, sz) {
    let label = spec.columns[index];
    if (index === 6 && spec.id === "tournaments" && sz === "phone")
      label = "Pts";
    const direction = s.order === 1 ? "ascending" : "descending";
    const ordering = index === s.sort ? direction : "none";
    return `<th scope="col"
      class="field-${index}"
      aria-sort="${ordering}">
      <button
      type="button"
      data-sort="${index}"
      aria-label="Sort by ${spec.columns[index]}">${text(label)}</button>
      </th>
      `;
  }
  function directoryTable(spec, s, sz, entries, opened) {
    const layout = presentation[spec.id];
    const columns = layout.visible(sz);
    const extend = sz !== "wide" || spec.id !== "media";
    const head = columns.map((i) => sortHeading(spec, s, i, sz)).join("");
    return `<table class="lines directory-grid unstriped ${sz}"
      aria-label="${spec.name}">
      <thead>
      <tr>${head}${extend ? '<th class="extra-col" scope="col"><span class="sr-only">Details</span></th>' : ""}</tr>
      </thead>${entries
        .map((e) => {
          const cells = layout.cell(e, sz, s);
          const show = opened.has(e.id);
          return `<tbody
      class="entry-pair"
      data-id="${e.id}">
      <tr>${columns
        .map(
          (index) => `
      <td class="field-${index}">${cells[index] || "—"}</td>
      `,
        )
        .join("")}${
        extend
          ? `
      <td class="extra-col">${expansion(e, show, e.host || e.title)}</td>
      `
          : ""
      }</tr>
      ${
        extend
          ? `
      <tr
      id="extra-${e.id}"
      class="more-record"${show ? "" : " hidden"}>
      <td colspan="${columns.length + 1}">${layout.extra(e, sz)}</td>
      </tr>
      `
          : ""
      }</tbody>
      `;
        })
        .join("")}</table>`;
  }
  // Both teams have the same width. Every speaker is under their side, with their role.
  function recordedRound(e, opened) {
    const rows = [
      ["PM", e.pm, "LO", e.lo],
      ["MG", e.mg, "MO", e.mo],
    ];
    const show = opened.has(e.id);
    return `<article class="matchup"
      data-id="${e.id}">
      <header>
      <h2>${watchLink(e)}</h2>
      <span>${shortSeason(e.season)}</span>
      </header>
 <div class="round-line">
      <span>${text(roundName(e.round))}</span>
      <span>${text(visibility[e.access] || e.access)}</span>
      </div>
 <table class="lines sides unstriped"
      aria-label="${text(`${e.host} ${roundName(e.round)}`)}">
      <thead>
      <tr>
      <th scope="col">Government</th>
      <th scope="col">Opposition</th>
      </tr>
      </thead>
 <tbody>${rows
   .map(
     ([l, a, r, b]) => `<tr>
      <td>
      <div>
      <abbr>${l}</abbr>
      <span>${showValue(a)}</span>
      </div>
      </td>
      <td>
      <div>
      <abbr>${r}</abbr>
      <span>${showValue(b)}</span>
      </div>
      </td>
      </tr>
      `,
   )
   .join("")}</tbody>
      </table>
 <footer>${
   e.group.tag.length
     ? `
      <button
      type="button"
      aria-expanded="${show}"
      aria-controls="extra-${e.id}"
      data-more="${e.id}">Tags (${e.group.tag.length}) ${icon("down", 15)}</button>
      `
     : "<span></span>"
 }${link(e.url, `Video #${e.id} ›`)}</footer>
 <div class="round-tags" id="extra-${e.id}"${show ? "" : " hidden"}>${tagLine(e.group.tag)}</div></article>`;
  }

  function useDirectory(spec) {
    const form = q(".facets");
    const rail = q(".filter-rail");
    const dialog = q("#filters-modal");
    const trigger = q(".toggle-options");
    const wide = matchMedia("(min-width:1000px)");
    const list = q("#list");
    const pager = q(".pager");
    const find = q("#find");
    const chips = q(".applied");
    const opened = new Set();
    const limit = 25;
    const random = q(".random-video");
    let state = readDirectory(spec);
    let pending = null;

    const facets = spec.groups
      .filter((g) => g.type !== "season")
      .map((g) => {
        const el = q(`[data-facet="${g.key}"]`, form);
        const more = q(".more-options", el);
        const filter = q("input[type=search]", el);
        const rows = qa(".check-row", el).map((label) => {
          const input = q("input", label);
          return {
            label,
            input,
            display: q(".option-count", label),
            words: plain(input.value),
          };
        });
        return { ...g, el, more, filter, rows };
      });
    function showOrder(s) {
      q("#order-by").value = String(s.sort);
      q("#reverse").hidden = s.sort < 0;
      q("#reverse").textContent = s.order === 1 ? "↑" : "↓";
      q("#order-label").textContent =
        s.sort < 0
          ? ""
          : `${spec.columns[s.sort]} ${s.order === 1 ? "↑" : "↓"}`;
    }
    function limitChoices(g) {
      if (!g.more && !g.filter) return;
      const term = plain(g.filter?.value || "");
      const expand = g.more?.getAttribute("aria-expanded") === "true";
      let hits = 0;
      let shown = 0;
      g.rows.forEach((option) => {
        const { input, label, words } = option;
        const match = !term || words.includes(term);
        if (match) hits += 1;
        const hide =
          !input.checked && (!match || (!term && !expand && hits > 6));
        if (!hide && match) shown += 1;
        if (label.hidden !== hide) label.hidden = hide;
      });
      q(".missing-choice", g.el).hidden = hits !== 0;
      if (!g.more) return;
      const { more } = g;
      more.hidden = !!term || (!expand && hits === shown);
      const caption = expand ? "Show fewer" : `Show all ${hits}`;
      if (more.textContent !== caption) more.textContent = caption;
    }
    function showForm(s, resetSearch = false) {
      showOrder(s);
      if (form.elements.season)
        form.elements.season.value = s.selected.season[0] || "";
      facets.forEach((facet) => {
        const g = facet;
        const k = g.key;
        g.rows.forEach((option) => {
          const { input } = option;
          input.checked = s.selected[k].includes(input.value);
        });
        if (g.mode)
          form.elements[`${k}-mode`].value = s.every[k] ? "all" : "any";
        if (g.units) {
          [form.elements[`${k}-min`].value, form.elements[`${k}-max`].value] =
            s.limits[k];
          if (s.limits[k].some(Boolean)) q(".within", g.el).open = true;
        }
        if (resetSearch && g.filter) g.filter.value = "";
        if (!g.single && (s.selected[k].length || s.limits[k]?.some(Boolean)))
          g.el.open = true;
        limitChoices(g);
      });
    }
    function report(s, result) {
      const { found, counts } = result;
      facets.forEach((facet) => {
        const g = facet;
        const k = g.key;
        const number =
          s.selected[k].length + Number(!!s.limits[k]?.some(Boolean));
        const count = q(".chosen-count", g.el);
        if (count) count.textContent = number ? `(${number})` : "";
        if (g.units) {
          const [lo, hi] = s.limits[k];
          q(".range-error", g.el).hidden = !lo || !hi || +lo <= +hi;
        }
        const values = counts[k];
        if (k === "kind" && g.arrangedFor !== s.selected.season.join()) {
          // Put event types from the chosen season first. Selecting a type never moves a checkbox.
          g.arrangedFor = s.selected.season.join();
          const available = spec.items.filter(
            (e) => !g.arrangedFor || e.group.season[0] === g.arrangedFor,
          );
          const total = (v) =>
            available.filter((e) => e.group.kind[0] === v).length;
          g.rows.sort(
            (a, b) =>
              total(b.input.value) - total(a.input.value) ||
              collation.compare(a.input.value, b.input.value),
          );
          q(".facet-items", g.el).append(...g.rows.map((r) => r.label));
          limitChoices(g);
        }
        g.rows.forEach((option) => {
          const { input, display } = option;
          const value = String(values.get(input.value) || 0);
          if (display.textContent !== value) display.textContent = value;
        });
      });
      const noun = found.length === 1 ? spec.noun : `${spec.noun}s`;
      q("#submit-filter").textContent = `Show ${found.length} ${noun}`;
      q("#reset-filter").disabled =
        !spec.groups.some(
          (g) => s.selected[g.key].length || s.limits[g.key]?.some(Boolean),
        ) && !s.query;
    }
    function appliedHtml(s) {
      const choices = [];
      spec.groups.forEach((g) => {
        const k = g.key;
        if (g.initial && g.initial === s.selected[k][0] && wide.matches) return;
        s.selected[k].forEach((v) => {
          choices.push({ k, v, title: g.label(v) });
        });
        if (g.units && s.limits[k].some(Boolean)) {
          const [lo, hi] = s.limits[k];
          const oneBound = lo ? `${lo}+` : `Up to ${hi}`;
          choices.push({
            k,
            v: "",
            title: `${lo && hi ? `${lo}–${hi}` : oneBound} ${g.units}`,
          });
        }
      });
      q("span", trigger).textContent = choices.length
        ? `Filters (${choices.length})`
        : "Filters";
      chips.innerHTML =
        choices
          .map(({ k, v, title }, i) => {
            const word = s.every[k] ? "and" : "or";
            const conjunction = i && choices[i - 1].k === k ? word : "";
            return `${
              conjunction ? `<span>${conjunction}</span>` : ""
            }<button type="button"
      data-remove="${k}"
      data-val="${text(v)}"
      aria-label="Remove ${text(title)}">${text(title)} ${icon("close", 15)}</button>
      `;
          })
          .join("") +
        (choices.length > 1
          ? '<button type="button" class="like-link" data-clear>Clear all</button>'
          : "");
      chips.hidden = !choices.length;
    }
    const pageLink = (n, label = n) =>
      `<button type="button"
      data-number="${n}"
      aria-label="Page ${n}" ${n === state.page ? 'aria-current="page"' : ""}>${label}</button>
      `;
    const layoutFor = (width) => {
      if (width >= 795) return "wide";
      return width < (spec.id === "tournaments" ? 775 : 588) ? "phone" : "mid";
    };
    function showResults(given) {
      const s = state;
      const result = given || directoryMatch(spec, s);
      const available = list.clientWidth;
      const size = layoutFor(available);
      const { found } = result;
      const n = found.length;
      const pages = Math.ceil(n / limit);
      s.page = Math.min(s.page, pages) || 1;
      const first = (s.page - 1) * limit;
      const subset = found.slice(first, first + limit);
      q("#list-count").textContent =
        n > limit
          ? `${first + 1}–${first + subset.length} of ${n}`
          : `${n} ${spec.noun}${n === 1 ? "" : "s"}`;
      appliedHtml(s);
      report(s, result);
      if (random) {
        const choices = found.filter(
          (entry) =>
            entry.access === "All" ||
            allow === "all" ||
            (allow === "accounts" && entry.access === "Accounts Only"),
        );
        random.hidden = !choices.length;
        random.onclick = () =>
          window.location.assign(
            choices[Math.floor(Math.random() * choices.length)].url,
          );
      }
      const asRounds = spec.id === "videos" && size !== "wide";
      list.classList.toggle("across", asRounds && available >= 550);
      showOrder(s);
      q(".ordering").hidden = size === "wide";
      if (!n)
        list.innerHTML = nonempty(
          `No ${spec.noun}s match these filters.`,
          "Clear all filters",
        );
      else if (asRounds)
        list.innerHTML = subset.map((e) => recordedRound(e, opened)).join("");
      else list.innerHTML = directoryTable(spec, s, size, subset, opened);
      const btns = [];
      for (let i = 1; i <= pages; i += 1) {
        const near = Math.abs(s.page - i) < (size === "phone" ? 2 : 4);
        if (near || i === 1 || i === pages) btns.push(pageLink(i));
        else if (!btns.at(-1)?.startsWith("<span")) btns.push("<span>…</span>");
      }
      pager.innerHTML = pages > 1 ? btns.join("") : "";
      directoryUrl(spec, s);
    }
    function changed() {
      const active = pending || state;
      active.page = 1;
      const result = directoryMatch(spec, active);
      if (pending) report(active, result);
      else showResults(result);
    }
    function reset() {
      const active = initDirectory(spec);
      spec.groups.forEach((g) => {
        active.selected[g.key] = [];
        if (g.units) active.limits[g.key] = ["", ""];
      });
      if (pending) pending = active;
      else {
        state = active;
        find.value = "";
      }
      showForm(active, true);
      changed();
    }
    function cancelPanel() {
      pending = null;
      if (dialog.open) dialog.close();
      document.documentElement.classList.remove("filters-open");
      showForm(state, true);
      report(state, directoryMatch(spec, state));
    }
    function sizeChanged() {
      if (wide.matches) {
        if (dialog.open) cancelPanel();
        rail.append(form);
      } else if (form.parentElement !== dialog) dialog.append(form);
      if (!dialog.open) showResults();
    }
    trigger.onclick = () => {
      pending = structuredClone(state);
      showForm(pending, true);
      report(pending, directoryMatch(spec, pending));
      dialog.showModal();
      document.documentElement.classList.add("filters-open");
      q(".facet-groups", form).scrollTop = 0;
      q(".close-panel", form).focus({ preventScroll: true });
    };
    q(".close-panel", form).onclick = cancelPanel;
    dialog.addEventListener("cancel", (e) => {
      e.preventDefault();
      cancelPanel();
    });
    dialog.addEventListener("click", (e) => {
      if (e.target === dialog) cancelPanel();
    });
    form.onsubmit = (e) => {
      e.preventDefault();
      if (!pending) return;
      state = pending;
      pending = null;
      find.value = state.query;
      dialog.close();
      document.documentElement.classList.remove("filters-open");
      showResults();
      trigger.focus({ preventScroll: true });
    };
    q("#reset-filter").onclick = reset;
    facets.forEach((facet) => {
      const g = facet;
      if (g.more)
        g.more.onclick = () => {
          const next = g.more.getAttribute("aria-expanded") !== "true";
          g.more.setAttribute("aria-expanded", String(next));
          limitChoices(g);
          if (!next) q("summary", g.el).focus();
        };
      if (g.filter) {
        g.filter.oninput = () => limitChoices(g);
        g.filter.onkeydown = (e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            g.rows
              .find((x) => !x.label.hidden && !x.input.checked)
              ?.input.focus();
          }
        };
      }
    });
    form.addEventListener("input", (e) => {
      const node = e.target;
      const k = node.name;
      const s = pending || state;
      if (node.type === "search") return;
      if (node.id === "order-by") {
        s.sort = +node.value;
        s.order = 1;
        showOrder(s);
      } else if (node.id === "season")
        s.selected.season = node.value ? [node.value] : [];
      else if (node.type === "radio")
        s.every[k.slice(0, -5)] = node.value === "all";
      else if (node.type === "number") {
        const [key, edge] = k.split("-");
        s.limits[key][edge === "min" ? 0 : 1] = node.value;
        if (node.value) {
          s.selected[key] = [];
          facets
            .find((g) => g.key === key)
            .rows.forEach((option) => {
              const { input } = option;
              input.checked = false;
            });
        }
      } else if (node.type === "checkbox") {
        const section = facets.find((g) => g.key === k);
        s.selected[k] = section.rows
          .filter((z) => z.input.checked)
          .map((z) => z.input.value);
        if (section.units) {
          s.limits[k] = ["", ""];
          form.elements[`${k}-min`].value = "";
          form.elements[`${k}-max`].value = "";
        }
        limitChoices(section);
      } else return;
      changed();
    });
    find.oninput = () => {
      state.query = find.value;
      changed();
    };
    chips.onclick = (e) => {
      const button = e.target.closest("button");
      if (!button) return;
      if (button.hasAttribute("data-clear")) reset();
      else {
        const { remove: k, val: v } = button.dataset;
        if (v) state.selected[k] = state.selected[k].filter((x) => x !== v);
        else state.limits[k] = ["", ""];
        showForm(state, true);
        changed();
      }
      (q("button", chips) || find).focus({ preventScroll: true });
    };
    const sortBy = (index, reverse = false) => {
      state.order = reverse && index === state.sort ? -state.order : 1;
      state.sort = index;
      changed();
    };
    q("#reverse").onclick = () => {
      const s = pending || state;
      s.order = -s.order;
      showOrder(s);
      changed();
    };
    list.onclick = (e) => {
      const btn = e.target.closest("button");
      if (!btn) return;
      const { more, sort, quick, facetKey } = btn.dataset;
      if (more) {
        const show = !opened.has(more);
        if (show) opened.add(more);
        else opened.delete(more);
        btn.setAttribute("aria-expanded", String(show));
        document.getElementById(`extra-${more}`).hidden = !show;
      } else if (sort !== undefined) {
        sortBy(+sort, true);
        q(`[data-sort="${sort}"]`)?.focus({ preventScroll: true });
      } else if (quick) {
        state.selected[facetKey] = distinct([
          ...state.selected[facetKey],
          quick,
        ]);
        if (facetKey === "tag" && state.selected.tag.length > 1)
          state.every.tag = true;
        showForm(state, true);
        changed();
        q("#directory-results").focus();
        q("#directory-results").scrollIntoView({ block: "start" });
      } else if (btn.hasAttribute("data-clear")) {
        reset();
        find.focus();
      }
    };
    pager.onclick = (e) => {
      const btn = e.target.closest("button[data-number]");
      if (btn) {
        state.page = +btn.dataset.number;
        showResults();
        q("#directory-results").focus({ preventScroll: true });
        q("#directory-results").scrollIntoView({ block: "start" });
      }
    };
    showForm(state);
    wide.addEventListener("change", sizeChanged);
    sizeChanged();
    // Measure the space left by the filter rail, not the window width.
    let prior = list.clientWidth;
    window.addEventListener("resize", () => {
      const width = list.clientWidth;
      if (
        !dialog.open &&
        (layoutFor(prior) !== layoutFor(width) || prior >= 550 !== width >= 550)
      )
        showResults();
      prior = width;
    });
  }

  const view = buildIndex(here);
  if (
    params.has("sort") &&
    !view.columns.some((col) => slug(col) === params.get("sort"))
  )
    return;
  // If an old link contains an unrecognized term, keep its original results.
  const initial = readDirectory(view);
  if (
    view.groups.some((g) => {
      const requested =
        g.key === "tag"
          ? [...params.getAll("tags"), ...params.getAll("tags_all")].flatMap(
              (v) => v.split(","),
            )
          : [];
      const keys = distinct(
        [...params.getAll(g.key), ...requested].filter((v) => v !== "all"),
      );
      return keys.length > initial.selected[g.key].length;
    })
  )
    return;
  root.innerHTML = directoryPage(view);
  const extras = original.querySelectorAll(
    ".results-heading > :not(h1,.result-count),.directory-results > .alert",
  );
  extras.forEach((node) => q(".directory-head").after(node.cloneNode(true)));
  original.replaceWith(root);
  try {
    useDirectory(view);
  } catch (error) {
    root.replaceWith(original);
    throw error;
  }
}
