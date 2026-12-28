// Select2 hides the original select, then creates a combobox and, for
// multi-selects, a second search field. Keep the visible label on both.
export default function labelAutocomplete(field) {
  const combo = field.nextElementSibling?.querySelector(".select2-selection");
  const label =
    field.labels?.[0] || document.getElementById(`${field.id}-label`);
  if (!label || !combo || !field.id) return;
  if (!label.id) label.id = `${field.id}-label`;
  combo.setAttribute("aria-labelledby", label.id);
  const help = field.getAttribute("aria-describedby");
  const value = combo.querySelector(".select2-selection__rendered");
  if (value?.getAttribute("role") === "textbox") {
    // This span holds the value. The enclosing combobox takes input.
    value.removeAttribute("role");
    value.removeAttribute("aria-readonly");
    combo.setAttribute(
      "aria-describedby",
      [value.id, help].filter(Boolean).join(" "),
    );
  }
  // Select2 mixes selected items with a clear button inside this list.
  if (value?.matches("ul")) value.setAttribute("role", "presentation");
  const search = combo.querySelector(".select2-search__field");
  if (search) {
    search.setAttribute("aria-labelledby", label.id);
    if (help) search.setAttribute("aria-describedby", help);
    search.id = `${field.id}-search`;
    label.htmlFor = search.id;
  }
}
