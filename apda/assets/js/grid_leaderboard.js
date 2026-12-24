// Keep fragment links usable for shared results, browser history and no-JS navigation.
export default function initLeaderboard(board) {
  const groups = board.querySelectorAll("[data-ranking-group]");
  const modes = board.querySelectorAll(".ranking-modes a");
  const groupFor = (id) =>
    document.getElementById(id)?.closest("[data-ranking-group]");

  function selectRanking() {
    const id = window.location.hash.slice(1);
    const active = groupFor(id) || groups[0];
    groups.forEach((group) => {
      group.toggleAttribute("hidden", group !== active);
    });
    board.querySelectorAll("nav [aria-current]").forEach((link) => {
      link.removeAttribute("aria-current");
    });
    modes.forEach((link) => {
      if (groupFor(link.hash.slice(1)) === active) {
        link.setAttribute("aria-current", "true");
      }
    });

    const tables = [...active.querySelectorAll(".immaculate-rankings-scroll")];
    const selected =
      tables.find((table) => table.getAttribute("aria-labelledby") === id) ||
      tables[0];
    tables.forEach((table) => {
      table.toggleAttribute("hidden", table !== selected);
    });
    // A 1v1 link identifies both the rules and whose results to show.
    // Switching either control keeps the other choice, including on Back.
    const section = selected?.getAttribute("aria-labelledby");
    if (section?.startsWith("duel-")) {
      const mode = section.replace(/-personal$/, "");
      const suffix = section.endsWith("-personal") ? "-personal" : "";
      active.querySelectorAll("[data-duel-scope] a").forEach((link) => {
        const scope = link.hash.endsWith("-personal") ? "-personal" : "";
        link.setAttribute("href", `#${mode}${scope}`);
      });
      active.querySelectorAll("[data-duel-modes] a").forEach((link) => {
        link.setAttribute("href", link.hash.replace(/-personal$/, "") + suffix);
      });
    }
    active.querySelectorAll(".ranking-periods a").forEach((link) => {
      if (link.hash.slice(1) === section) {
        link.setAttribute("aria-current", "true");
      }
    });
  }

  // The selected period already names the table. Keep its caption for screen readers.
  board
    .querySelectorAll("caption[id]:not(#leaders-all-time)")
    .forEach((caption) => {
      caption.classList.add("sr-only");
    });
  selectRanking();
  window.addEventListener("hashchange", selectRanking);
}
