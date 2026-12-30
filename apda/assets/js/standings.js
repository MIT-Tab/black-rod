import { initCoty } from "./coty";

// Use the short host labels from the phone board. Preserve suffixes that
// distinguish multiple tournaments and the original name on the abbreviation.
const eventLabels = new Map([
  ["Amherst", "Amh."],
  ["Bentley University", "Bent."],
  ["Bentley", "Bent."],
  ["Binghamton University", "Bing"],
  ["Brandeis II", "Brd II"],
  ["Brown II", "Br II"],
  ["Drexel II", "Dr II"],
  ["Fordham", "Ford."],
  ["Harvard", "Harv."],
  ["Drexel", "Drex."],
  ["Brown", "Brn."],
  ["Maryland II", "MD II"],
  ["Princeton", "Prin."],
  ["Temple", "Tem."],
  ["University of Delaware", "UD"],
  ["University of Massachusetts Amherst", "UMa."],
  ["University of Virginia II", "Va II"],
  ["Williams", "Will."],
  ["Wesleyan", "Wes."],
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

function abbreviate(label, text) {
  if (!text || label.textContent.trim() === text) return;
  const abbr = document.createElement("abbr");
  abbr.title = label.textContent.trim();
  abbr.textContent = text;
  abbr.className = "standings-abbr";
  abbr.setAttribute("aria-label", abbr.title);
  label.replaceChildren(abbr);
}

function restore(table) {
  table
    .querySelectorAll(".standings-abbr")
    .forEach((abbr) => abbr.replaceWith(abbr.title));
}

function compactLabels(table, schools) {
  const team = table.closest("#toty, #replay-toty, .team-standings");
  const club = table.closest("#coty, #replay-coty");
  const school = team || club ? 2 : 3;
  table.querySelectorAll("th[abbr]").forEach((header) => {
    abbreviate(header, header.abbr);
  });

  // Only school and event labels have short forms. Leave every debater alone.
  table
    .querySelectorAll(
      `tbody td:nth-child(${school}):not([colspan], .short-row)`,
    )
    .forEach((cell) => {
      const label = cell.querySelector("a") || cell;
      if (!label.childElementCount) {
        abbreviate(label, shortName(label.textContent.trim(), schools));
      }
    });
  if (club) return;
  table
    .querySelectorAll("tbody td:nth-child(n+5) :is(a, .marker-name)")
    .forEach((label) => {
      const name = label.textContent
        .trim()
        .replace(/^\((.+)\)$/, "$1")
        .replace(/\s+pro[- ]?ams?$/i, "");
      abbreviate(label, eventLabels.get(name) || shortName(name, schools));
    });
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
  mobile.addEventListener("change", updateAll);
  window.addEventListener("beforeprint", () => tables.forEach(restore));
  window.addEventListener("afterprint", updateAll);
}
