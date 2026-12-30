import "./mobile_tables";
import "../css/mobile-tables.css";
import "./ui";
import "@fontsource-variable/source-sans-3";
import "@fontsource/pt-sans-narrow/latin-400.css";
import "@fontsource/pt-sans-narrow/latin-700.css";
import "../css/app.scss";
import "../css/dark-mode.scss";
import "../css/league.scss";
import initPublicRecord from "./public_record";
import initDirectoryLookup from "./directory_lookup";

import initHoverPrefetch from "./prefetch";
import initLeaderboard from "./grid_leaderboard";
import initStandings from "./standings";
import labelAutocomplete from "./autocomplete_labels";

function teamSearch() {
  const input = document.getElementById("teams");
  const ul = document.getElementById("team_list");
  if (!input || !ul) return;
  const filter = input.value.toUpperCase();
  const cells = ul.getElementsByTagName("td");

  for (let i = 0; i < cells.length; i += 1) {
    const [button] = cells[i].getElementsByTagName("button");
    if (button) {
      const txtValue = button.textContent || button.innerText;
      cells[i].style.display =
        txtValue.toUpperCase().indexOf(filter) > -1 ? "" : "none";
    }
  }
}

document.addEventListener("dal-element-initialized", ({ detail }) => {
  labelAutocomplete(detail.element);
});

function initPageModules() {
  initHoverPrefetch();
  initPublicRecord();
  const directory = document.querySelector("main[data-directory]");
  if (
    directory &&
    ["/core/tournaments/", "/core/videos/", "/core/resources/"].includes(
      directory.dataset.directory,
    ) &&
    !new URLSearchParams(window.location.search).has("classic")
  ) {
    import(/* webpackChunkName: "browse" */ "./browse")
      .then(({ default: browse }) => browse(directory))
      .catch(() => {
        // The server listing remains usable if its enhancement cannot load.
      });
  }
  document
    .querySelectorAll("select.select2-hidden-accessible")
    .forEach(labelAutocomplete);
  window.jQuery?.(() => {
    document
      .querySelectorAll("select.scoped-search, select.resolver-search")
      .forEach(labelAutocomplete);
  });
  if (directory?.classList.contains("lookup-directory"))
    initDirectoryLookup(directory);
  const filters = document.querySelector(
    ".directory:not(.lookup-directory) .more-fields",
  );
  if (filters) {
    const desktop = window.matchMedia("(min-width: 992px)");
    let mobileOpen = filters.open;
    if (desktop.matches) filters.open = true;
    desktop.addEventListener("change", () => {
      if (desktop.matches) mobileOpen = filters.open;
      filters.open =
        desktop.matches || mobileOpen || filters.matches(":focus-within");
    });
    filters.addEventListener("input", () => {
      mobileOpen = true;
    });
  }
  const leaderboard = document.querySelector(".immaculate-leaderboard");
  if (leaderboard) initLeaderboard(leaderboard);
  if (document.getElementById("debater_create_form")) {
    import(/* webpackChunkName: "create-debater" */ "./create_debater");
  }
  initStandings();

  const teamsInput = document.getElementById("teams");
  if (teamsInput) {
    teamsInput.addEventListener("keyup", teamSearch);
  }

  if (document.getElementById("debatersChart")) {
    import(/* webpackChunkName: "statistics" */ "./stats");
  }

  if (document.getElementById("standings-replay-root")) {
    import(/* webpackChunkName: "replay" */ "./replay");
  }

  if (document.querySelector("[data-link-race]")) {
    import(/* webpackChunkName: "link-race-app" */ "./link_race");
  }

  if (document.querySelector("[data-immaculate-grid]")) {
    import(/* webpackChunkName: "immaculate-grid-app" */ "./immaculate_grid");
  }

  if (document.getElementById("data-entry-form")) {
    import(/* webpackChunkName: "data-entry" */ "./data-entry");
  }

  if (document.getElementById("school-admin-management")) {
    import(
      /* webpackChunkName: "school-admin-management" */ "./school_admin_management"
    );
  }

  if (document.getElementById("scheduling-browser-app")) {
    import(
      /* webpackChunkName: "scheduling-browser-runner" */ "./scheduling_browser_runner"
    ).then(({ default: initSchedulingBrowserRunner }) =>
      initSchedulingBrowserRunner(),
    );
  }

  if (document.getElementById("partnership-network")) {
    import(
      /* webpackChunkName: "partnership-network" */ "./partnership_network"
    ).then(({ default: initPartnershipNetwork }) => initPartnershipNetwork());
  }

  if (document.querySelector("[data-partnership-stats-url]")) {
    import(
      /* webpackChunkName: "partnership-stats" */ "./partnership_stats"
    ).then(({ default: initPartnershipStats }) => initPartnershipStats());
  }

  if (
    document.querySelector(
      "select[data-rust-tag-url], select[data-rust-select-url]",
    )
  ) {
    import(
      /* webpackChunkName: "rust-tag-filters" */ "./rust_tag_filters"
    ).then(({ default: initTagFilters }) => initTagFilters());
  }

  if (document.querySelector("textarea.summernoteinplacewidget")) {
    import(/* webpackChunkName: "editor-theme" */ "../css/editor-theme.css");
    import(
      /* webpackChunkName: "summernote-layout" */ "./summernote_layout"
    ).then(({ default: settleSummernoteLayout }) => settleSummernoteLayout());
  }
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", initPageModules, {
    once: true,
  });
} else {
  initPageModules();
}
