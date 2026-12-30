// Also loaded directly on the admin change list, which has no main bundle.
(() => {
  function initTables() {
    const narrow = window.matchMedia("(max-width: 991.98px)");
    // Native Tab navigation can leave part of a result clipped at either edge.
    document
      .querySelectorAll(".table-responsive, #changelist .results")
      .forEach((region) => {
        region.addEventListener("focusin", ({ target }) => {
          if (
            target.matches("a:focus-visible") &&
            region.scrollWidth > region.clientWidth
          ) {
            target.scrollIntoView({ block: "nearest", inline: "nearest" });
          }
        });
      });
    const findTables = () =>
      [...document.querySelectorAll("table.table, #result_list")].filter(
        (table) =>
          table.tHead?.rows.length === 1 &&
          !table.closest(
            `.standings-scroll, .marker-standings, .team-places, .speaker-places,
             .formset-table, .speaks-statistics-table, .infinite-rankings,
             .team-history, .school-seasons, .paired-results,
             .lookup-directory[data-directory="/core/debaters/"]`,
          ),
      );
    const schedule = document.getElementById("scheduling-latest-schedule-body");
    let tables = findTables();
    if (!tables.length && !schedule) return;

    function labelRows(table) {
      const headers = [...table.tHead.rows[0].cells].map((cell) =>
        (cell.querySelector(".text") || cell).textContent
          .replace(/[▴▾▲▼↑↓]/g, "")
          .trim()
          .replace(/\s+/g, " "),
      );
      [...table.rows].forEach((row) => {
        if (row.parentElement === table.tHead) return;
        let column = 0;
        [...row.cells].forEach((cell) => {
          if (cell.colSpan === 1 && headers[column]) {
            cell.setAttribute("data-column", headers[column]);
          }
          column += cell.colSpan;
        });
      });
    }

    // Measure the original layout together, including newly opened tabs and dialogs.
    const widths = new WeakMap();
    const labelled = new WeakSet();
    function fitTables(parents) {
      const affected = tables.filter((table) =>
        parents.has(table.parentElement),
      );
      affected.forEach((table) => table.classList.remove("stacked-table"));
      if (!narrow.matches) return;
      const wide = affected.filter((table) => {
        const width = widths.get(table.parentElement);
        // A form control can overflow a cell even when the table itself fits.
        return (
          width > 0 &&
          Math.max(table.offsetWidth, table.scrollWidth) > width + 1
        );
      });
      wide.forEach((table) => {
        if (!labelled.has(table)) {
          labelRows(table);
          labelled.add(table);
        }
        table.classList.add("stacked-table");
      });
    }

    const observer = new ResizeObserver((entries) => {
      const changed = entries.filter(({ target, contentRect }) => {
        const previous = widths.get(target);
        widths.set(target, contentRect.width);
        return previous !== contentRect.width;
      });
      if (!changed.length) return;
      const parents = new Set(changed.map(({ target }) => target));
      // Reflowing rows changes the observed container's height. Let the
      // current batch of resize notifications finish before changing it.
      requestAnimationFrame(() => fitTables(parents));
    });

    function observeTables() {
      observer.disconnect();
      tables.forEach((table) => {
        widths.delete(table.parentElement);
        if (narrow.matches) observer.observe(table.parentElement);
        else table.classList.remove("stacked-table");
      });
    }
    // The scheduler replaces the entire results table after each improvement.
    if (schedule) {
      new MutationObserver(() => {
        tables = findTables();
        observeTables();
      }).observe(schedule, { childList: true });
    }
    narrow.addEventListener("change", observeTables);
    observeTables();
    if (document.fonts.status === "loading")
      document.fonts.ready.then(observeTables);
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initTables, { once: true });
  } else {
    initTables();
  }
})();
