import $ from "jquery";
import "jquery-ui/ui/widgets/sortable";
import "jquery-ui/ui/widgets/mouse";
import "jquery-ui/ui/widget";

const form = document.getElementById("data-entry-form");
const backToResults = document.getElementById("back-to-results");

// On a phone the sidebar follows the whole results form, sometimes hundreds
// of rows below the current entry. Keep the trip there and back in this page.
form.querySelectorAll(".create-debater-link").forEach((link) => {
  link.addEventListener("click", (event) => {
    event.preventDefault();
    const top = window.scrollY;
    backToResults.hidden = false;
    backToResults.onclick = () => {
      backToResults.hidden = true;
      link.focus({ preventScroll: true });
      window.scrollTo(0, top);
    };
    document.getElementById("new-debater-first").focus();
  });
});

// A field's name tracks its position on submission. Leave its id alone so
// labels, autocomplete widgets and their accessibility references stay paired.
// Keep deleted rows in the management count, with their own DELETE flag.
function updateOrder(body) {
  const rows = [...body.querySelectorAll("tr.formset-row")];
  const { prefix, itemName } = body.closest("table").dataset;
  const visible = rows.filter((row) => !row.classList.contains("removed"));
  let place = 0;
  rows.forEach((row, index) => {
    row.dataset.formIndex = index;
    row.querySelectorAll("[name]").forEach((field) => {
      field.setAttribute("name", field.name.replace(/-\d+-/, `-${index}-`));
    });
    if (row.classList.contains("removed")) return;
    place += 1;
    row.querySelector(".place-number").textContent = place;
    const order = row.querySelector('input[name$="-ORDER"]');
    if (order) order.value = place;
    row.querySelectorAll("[data-move]").forEach((button) => {
      const up = button.dataset.move === "-1";
      button.setAttribute(
        "aria-disabled",
        String(up ? place === 1 : place === visible.length),
      );
      button.setAttribute(
        "aria-label",
        `Move ${itemName} at place ${place} ${up ? "up" : "down"}`,
      );
    });
    row
      .querySelector(".delete-form")
      .setAttribute("aria-label", `Remove ${itemName} at place ${place}`);
  });
  document.getElementById(`id_${prefix}-TOTAL_FORMS`).value = rows.length;
}

function announce(body, text, error = false) {
  const status = body
    .closest(".tab-pane")
    .querySelector(".formset-controls [role=status]");
  status.classList.toggle("sr-only", !error);
  status.classList.toggle("text-danger", error);
  status.textContent = text;
}

function toggleRemoved(row, removed) {
  const field = row.querySelector('input[name$="-DELETE"]');
  const button = row.querySelector(".delete-form");
  const status = row.querySelector(".removed-label");
  if (removed) {
    const selected = [...row.querySelectorAll("select")]
      .filter((select) => select.value)
      .map((select) => select.selectedOptions[0].text);
    const label =
      selected.join(" and ") ||
      `Place ${row.querySelector(".place-number").textContent.trim()}`;
    status.textContent = `${label} removed.`;
    button.setAttribute("aria-label", `Undo removal of ${label}`);
  }
  field.checked = removed;
  row.classList.toggle("removed", removed);
  button.textContent = removed ? "Undo" : "Remove";
  button.title = removed
    ? "Undo removal"
    : `Remove ${row.closest("table").dataset.itemName}`;
  button.closest("td").colSpan = removed ? 4 : 1;
  status.hidden = !removed;
}

function moveRow(button) {
  const row = button.closest("tr");
  const body = row.parentElement;
  const up = button.dataset.move === "-1";
  const next = up
    ? $(row).prevAll(".formset-row:not(.removed)").first()
    : $(row).nextAll(".formset-row:not(.removed)").first();
  if (!next.length) return;
  if (up) next.before(row);
  else next.after(row);
  updateOrder(body);
  button.focus({ preventScroll: true });
  button.scrollIntoView({ block: "nearest" });
  announce(
    body,
    `Moved to place ${row.querySelector(".place-number").textContent}`,
  );
}

function addRow(button) {
  const table = document.getElementById(`${button.dataset.tab}-table`);
  const body = table.tBodies[0];
  const { prefix, ajaxUrl, formType, hasGhostPoints, itemName } = table.dataset;
  const index = body.rows.length;
  button.setAttribute("disabled", "");
  form.querySelector("button[type=submit]").disabled = true;
  announce(body, `Adding ${itemName.toLowerCase()}…`);
  const failed = () => {
    announce(body, `Could not add ${itemName.toLowerCase()}. Try again.`, true);
  };
  $.getJSON(ajaxUrl, {
    form_index: index,
    form_type: formType,
    has_ghost_points: hasGhostPoints,
    item_name: itemName,
  })
    .done((response) => {
      if (typeof response?.html !== "string") {
        failed();
        return;
      }
      // The new-form endpoint uses a numeric prefix for each type of row.
      const source = { team: 2, speaker: 3, school: 0, debater: 1 }[formType];
      const template = document.createElement("template");
      template.innerHTML = response.html.replaceAll(
        `${source}-${index}-`,
        `${prefix}-${index}-`,
      );
      const last = template.content.firstElementChild;
      if (!last?.matches("tr.formset-row")) {
        failed();
        return;
      }
      body.append(last);
      updateOrder(body);
      if (body.offsetWidth) last.scrollIntoView({ block: "nearest" });
      announce(
        body,
        `${itemName} added at place ${last.querySelector(".place-number").textContent}`,
      );
    })
    .fail(failed)
    .always(() => {
      button.removeAttribute("disabled");
      form.querySelector("button[type=submit]").disabled = !!form.querySelector(
        ".add-form-btn:disabled",
      );
    });
}

form.querySelectorAll(".sortable-formset").forEach((body) => {
  body.querySelectorAll('input[name$="-DELETE"]:checked').forEach((field) => {
    toggleRemoved(field.closest("tr"), true);
  });
  updateOrder(body);
  $(body).sortable({
    items: "> .formset-row:not(.removed)",
    handle: ".drag-handle, .place-number",
    placeholder: "ui-sortable-placeholder",
    forcePlaceholderSize: true,
    tolerance: "pointer",
    start(event, ui) {
      ui.placeholder.html(
        '<td colspan="4" class="text-center bg-light">Drop here</td>',
      );
    },
    update() {
      updateOrder(body);
    },
  });
});

form.addEventListener("click", (event) => {
  const button = event.target.closest("button");
  if (!button) return;
  if (button.matches(".add-form-btn")) addRow(button);
  if (button.matches("[data-move]")) moveRow(button);
  if (button.matches(".delete-form")) {
    const row = button.closest("tr");
    const remove = !row.classList.contains("removed");
    toggleRemoved(row, remove);
    updateOrder(row.parentElement);
    announce(
      row.parentElement,
      remove
        ? row.querySelector(".removed-label").textContent
        : "Row restored.",
    );
  }
});
