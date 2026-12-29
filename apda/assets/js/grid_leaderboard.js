// Keep fragment links usable for shared results, browser history and no-JS navigation.
export default function initLeaderboard(board) {
  const groups = board.querySelectorAll("[data-ranking-group]");
  const modes = board.querySelectorAll(".ranking-modes a");
  const rankingSwitch = board.querySelector("[data-ranking-switch]");
  const groupFor = (id) =>
    document.getElementById(id)?.closest("[data-ranking-group]");

  function selectRanking() {
    const id = window.location.hash.slice(1) || modes[0]?.hash.slice(1);
    // Old Daily and career archive bookmarks now belong to the main standings.
    if (
      rankingSwitch &&
      !rankingSwitch.search &&
      /^leaders-(today|week|all-time|personal|career-total|career-average)$/.test(
        id,
      )
    ) {
      rankingSwitch.hash = id;
      window.location.replace(rankingSwitch.href);
      return;
    }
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
    if (rankingSwitch && section) {
      rankingSwitch.hidden =
        !section.startsWith("leaders-infinite") && !section.startsWith("duel-");
      rankingSwitch.hash = section;
    }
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

  // Older WebKit stretches an absolute link inside a row over the entire table.
  // Keep the date a native link and forward taps from the rest of its row.
  board.querySelectorAll(".personal-rankings tbody th a").forEach((link) => {
    const row = link.closest("tr");
    row.classList.add("personal-board-link");
    row.addEventListener("click", (event) => {
      if (event.defaultPrevented || event.target.closest("a, button")) return;
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey)
        return;
      if (window.getSelection()?.type === "Range") return;
      link.click();
    });
  });

  // The selected period already names the table. Keep its caption for screen readers.
  board
    .querySelectorAll("caption[id]:not(#leaders-all-time)")
    .forEach((caption) => {
      caption.classList.add("sr-only");
    });
  selectRanking();
  window.addEventListener("hashchange", selectRanking);
}
