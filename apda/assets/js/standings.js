import { initCoty } from "./coty";

// Most hosts fit in full. Keep familiar short forms for longer names and
// restore more as the six-score board gains room. Both boards use the same
// names, including the number that distinguishes a school's second event.
const eventHosts = new Map([
  ["Bentley University", "Bentley"],
  ["Binghamton University", "Binghamton"],
  ["Bowdoin College", "Bowdoin"],
  ["University of Albany", "Albany"],
  ["University of Delaware", "Delaware"],
  ["University of Massachusetts Amherst", "UMass"],
  ["Providence College", "Providence"],
]);

const shortHosts = new Map([
  ["Albany", "Alb."],
  ["Amherst", "Amh."],
  ["Bentley", "Bent."],
  ["Berkeley", "Berk."],
  ["Binghamton", "Bing"],
  ["Bowdoin", "Bowd."],
  ["Chicago", "UChi"],
  ["Columbia", "Col."],
  ["Cornell", "Corn."],
  ["Dartmouth", "Dart."],
  ["Delaware", "UDel"],
  ["Fordham", "Ford."],
  ["Harvard", "Harv."],
  ["Haverford", "Haver."],
  ["Middlebury", "Midd."],
  ["Mount Holyoke", "MHC"],
  ["Northwestern", "NW"],
  ["Providence", "Prov."],
  ["Stanford", "Stan."],
  ["Temple", "Tem."],
  ["Villanova", "Nova"],
  ["Wellesley", "Well."],
  ["Wesleyan", "Wes."],
  ["Williams", "Will."],
]);

// Resolve a host the same way on every board, regardless of its column width.
// Keep distinguishing suffixes such as "II" and the initials in team names.
function shortName(name, schools) {
  return name
    .split(/\s*\/\s*/)
    .map((part) => {
      const host = schools.find(
        ([full]) => part === full || part.startsWith(`${full} `),
      );
      return host ? host[1] + part.slice(host[0].length) : part;
    })
    .join(" / ");
}

function setLabel(label, text, fontSize) {
  const original = label.textContent.trim();
  if (!text || (original === text && !fontSize)) return;
  const content = document.createElement(original === text ? "span" : "abbr");
  content.textContent = text;
  content.className = "standings-abbr";
  if (original !== text) {
    content.title = original;
    content.setAttribute("aria-label", original);
  }
  if (fontSize) content.style.fontSize = `${fontSize}px`;
  label.replaceChildren(content);
}

function restore(table) {
  table
    .querySelectorAll(".standings-abbr")
    .forEach((label) => label.replaceWith(label.title || label.textContent));
}

// Check a host once per layout, in the same regular face used for the score
// links. Leave room for the grid line and use the narrower board as the limit.
function tournamentLabels(schools, table) {
  const links = table.querySelectorAll(
    "tbody td:nth-child(n+5) :is(a, .marker-name)",
  );
  if (!links.length) return;
  const page = table.closest(".standings-page");
  const style = getComputedStyle(links[0]);
  const column = parseFloat(style.getPropertyValue("--score-width"));
  const narrow = parseFloat(style.getPropertyValue("--six-score-width"));
  const width = page ? page.clientWidth : document.documentElement.clientWidth;
  // Allow a border plus rounding on the tightest board. Aim for another
  // pixel either side on the board being rendered.
  const available = (width * narrow) / 100 - 1.2;
  const room = column ? (width * column) / 100 - 3 : available;
  const size = parseFloat(style.fontSize);
  const minSize = Math.max(9, Math.min(width * 0.0225, 10.5));
  const ctx = document.createElement("canvas").getContext("2d");
  ctx.font = `100px ${style.fontFamily}`;
  const measure = (text) => ctx.measureText(text).width / 100;
  const known = new Map();

  function hostLabel(part) {
    const number = part.match(/ (?:I{1,3}|IV|V)$/)?.[0] || "";
    const base = part
      .slice(0, part.length - number.length)
      .replace(/\s+pro[- ]?ams?$/i, "");
    const name = eventHosts.get(base) || base;
    if (measure(name + number) * minSize <= available) return name + number;
    return (shortHosts.get(name) || shortName(name, schools)) + number;
  }

  links.forEach((link) => {
    const name = link.textContent.trim().replace(/^\((.+)\)$/, "$1");
    if (!known.has(name)) {
      // Joint tournaments can wrap between hosts.
      const hosts = name.split(/\s*\/\s*/).map(hostLabel);
      const longest = Math.max(...hosts.map(measure));
      const fitted = Math.max(minSize, room / longest);
      known.set(name, { text: hosts.join(" / "), fitted });
    }
    const { text, fitted } = known.get(name);
    setLabel(link, text, fitted < size ? fitted : null);
  });
}

function compactLabels(table, schools) {
  const team = table.closest("#toty, #replay-toty, .team-standings");
  const club = table.closest("#coty, #replay-coty");
  const school = team || club ? 2 : 3;
  table.querySelectorAll("th[abbr]").forEach((header) => {
    setLabel(header, header.abbr);
  });

  // Only school and event labels have short forms. Leave every debater alone.
  table
    .querySelectorAll(
      `tbody td:nth-child(${school}):not([colspan], .short-row)`,
    )
    .forEach((cell) => {
      const label = cell.querySelector("a") || cell;
      if (!label.childElementCount) {
        setLabel(label, shortName(label.textContent.trim(), schools));
      }
    });
  if (!club) tournamentLabels(schools, table);
}

export default function initStandings() {
  const data = document.getElementById("school-abbreviations");
  if (!data) return;
  initCoty();
  const schools = JSON.parse(data.textContent);
  // Hosts that also appear in the archives without a school record.
  schools.push(
    ["Washington University in St. Louis", "WashU"],
    ["Franklin and Marshall", "F&M"],
    ["University of Delaware", "UDel"],
  );
  const tables = document.querySelectorAll(".standings-scroll > table");
  const mobile = window.matchMedia("screen and (max-width: 991.98px)");
  const update = (table) => {
    restore(table);
    if (mobile.matches) compactLabels(table, schools);
  };
  tables.forEach((table) => {
    update(table);
    if (table.closest("#standings-replay-root")) {
      new MutationObserver(() => update(table)).observe(table.tBodies[0], {
        childList: true,
      });
    }
  });
  const updateAll = () => tables.forEach(update);
  // WebKit can dispatch resize before the media query changes.
  mobile.addEventListener("change", updateAll);
  let lastWidth = document.documentElement.clientWidth;
  window.addEventListener("resize", () => {
    const width = document.documentElement.clientWidth;
    if (width === lastWidth) return;
    lastWidth = width;
    if (mobile.matches) updateAll();
  });
  document.fonts.ready.then(() => {
    if (mobile.matches) updateAll();
  });
  window.addEventListener("beforeprint", () => tables.forEach(restore));
  window.addEventListener("afterprint", updateAll);
}
