import "./mobile_tables";
import "../css/mobile-tables.css";
import "./ui";
import "@fontsource-variable/source-sans-3";
import "../css/app.scss";
import "../css/navigation.scss";
import "../css/dark-mode.scss";

import initHoverPrefetch from "./prefetch";
import initLeaderboard from "./grid_leaderboard";
import initStandings from "./standings";

function getCookie(name) {
  let cookieValue = null;
  if (document.cookie && document.cookie !== "") {
    const cookies = document.cookie.split(";");
    for (let i = 0; i < cookies.length; i += 1) {
      const cookie = cookies[i].trim();
      if (cookie.substring(0, name.length + 1) === `${name}=`) {
        cookieValue = decodeURIComponent(cookie.substring(name.length + 1));
        break;
      }
    }
  }
  return cookieValue;
}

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

function initCreateDebaterWidget() {
  const button = document.getElementById("create_debater");
  if (!button) return;

  const bindDeleteButtons = () => {
    document.querySelectorAll(".delete_button").forEach((el) => {
      if (el.getAttribute("data-bound-delete")) return;
      el.setAttribute("data-bound-delete", "1");
      el.addEventListener("click", async (event) => {
        event.preventDefault();
        const body = new URLSearchParams({
          csrfmiddlewaretoken: getCookie("csrftoken") || "",
        });
        const response = await fetch(el.getAttribute("href"), {
          method: "POST",
          body,
        });
        if (response.ok) {
          el.parentElement?.remove();
        }
      });
    });
  };

  button.addEventListener("click", async (event) => {
    event.preventDefault();
    const form = document.getElementById("debater_create_form");
    const nameInput = document.getElementById("id_name");
    if (!form || !nameInput) return;
    const parts = nameInput.value.split(" ");
    const params = new URLSearchParams(new FormData(form));
    params.set("first_name", parts[0] || "");
    params.set("last_name", parts[1] || "");

    const response = await fetch("/core/debaters/create", {
      method: "POST",
      body: params,
    });
    if (!response.ok) return;
    const data = await response.text();
    const schoolContainer = document.getElementById(
      "select2-id_school-container",
    );
    const schoolLabel = schoolContainer?.innerHTML?.split("; ")[1] || "";
    const list = document.getElementById("new_debaters");
    if (list) {
      const item = document.createElement("li");
      const label = `${parts[0] || ""} ${parts[1] || ""} (${schoolLabel})`;
      const href = `/core/debaters/${data}/delete`;
      item.innerHTML = `${label} <a href="${href}" class="delete_button">Delete</a>`;
      list.append(item);
    }
    nameInput.value = "";
    if (window.jQuery) {
      window.jQuery("#id_school").empty().trigger("change");
    }
    bindDeleteButtons();
  });
}

// The tag picker creates its own search input beside the labeled select.
document.addEventListener("dal-element-initialized", ({ detail }) => {
  const field = detail.element;
  if (!field.matches(".directory-filters select[multiple]")) return;
  const input = field.nextElementSibling?.querySelector(
    ".select2-search__field",
  );
  const label = field.labels[0];
  if (input && label) {
    input.id = `${field.id}-search`;
    label.htmlFor = input.id;
  }
});

function initPageModules() {
  initHoverPrefetch();
  const leaderboard = document.querySelector(".immaculate-leaderboard");
  if (leaderboard) initLeaderboard(leaderboard);
  initCreateDebaterWidget();
  initStandings();

  // Let phone users reach the first result without scrolling through the form.
  const filters = document.querySelector(".directory-filters");
  if (filters) {
    const wide = window.matchMedia("(min-width: 992px)");
    filters.open = wide.matches;
    wide.addEventListener("change", () => {
      if (!filters.contains(document.activeElement))
        filters.open = wide.matches;
    });
  }

  const teamsInput = document.getElementById("teams");
  if (teamsInput) {
    teamsInput.addEventListener("keyup", teamSearch);
  }

  if (document.getElementById("standings-replay-root")) {
    import(/* webpackChunkName: "replay" */ "./replay");
  }

  if (document.querySelector("[data-immaculate-grid]")) {
    import(/* webpackChunkName: "immaculate-grid-app" */ "./immaculate_grid");
  }

  if (document.getElementById("data-entry-form")) {
    import(/* webpackChunkName: "data-entry" */ "./data-entry");
  }

  if (document.querySelector("[data-form-type]")) {
    import(/* webpackChunkName: "sortable-formset" */ "./sortable-formset");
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
