function labelEditor(field, editor) {
  if (!editor) return;
  const label = field.labels[0];
  if (label) {
    if (!label.id) label.id = `${field.id}-label`;
    editor
      .querySelector(".note-editable")
      ?.setAttribute("aria-labelledby", label.id);
    editor
      .querySelector(".note-codable")
      ?.setAttribute("aria-label", `${label.textContent} HTML`);
  }
  // Put the selected font and size in the button's accessible name as they change.
  editor
    .querySelectorAll(".note-current-fontname, .note-current-fontsize")
    .forEach((current) => {
      const button = current.closest("button[aria-label]");
      if (!button) return;
      const name = document.createElement("span");
      name.className = "sr-only";
      name.textContent = `${button.getAttribute("aria-label")} `;
      button.prepend(name);
      button.removeAttribute("aria-label");
    });
  editor.querySelector(".note-resizebar")?.setAttribute("role", "separator");
}

function settleSummernoteLayout() {
  const jquery = window.jQuery;
  if (!jquery) return;
  // A cached language file can initialize the editor before this chunk loads.
  document
    .querySelectorAll("textarea.summernoteinplacewidget")
    .forEach((field) => {
      // The widget wraps the finished editor during onInit.
      const next = field.nextElementSibling;
      const editor = next?.matches(".note-editor")
        ? next
        : next?.querySelector(".note-editor");
      labelEditor(field, editor);
    });

  jquery(document).on(
    "summernote.init",
    "textarea.summernoteinplacewidget",
    (event, { editor, editable, toolbar }) => {
      labelEditor(event.target, editor[0]);
      const { height } = jquery(event.target).data("summernote").options;
      // The widget initially measures its toolbar before adding its wrapper.
      // Measure once more after layout and fonts settle, then leave resizing to Summernote.
      document.fonts.ready.then(() => {
        requestAnimationFrame(() => {
          const chrome =
            toolbar.outerHeight() +
            editor.find(".note-status-output").outerHeight() +
            editor.find(".note-statusbar").outerHeight() +
            (editor.outerHeight() - editor.innerHeight());
          editable.outerHeight(Math.floor(height - chrome));
        });
      });
    },
  );
}

export default settleSummernoteLayout;
