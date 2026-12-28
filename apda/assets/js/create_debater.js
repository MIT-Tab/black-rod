// The results and video forms must keep their drafts while adding a person.
const form = document.getElementById("debater_create_form");
const submit = document.getElementById("create_debater");
const feedback = document.getElementById("debater-feedback");
const list = document.getElementById("new_debaters");

function report(text, error = false) {
  feedback.classList.toggle("text-danger", error);
  feedback.textContent = text;
}

function addPerson(id, name, school) {
  const item = document.createElement("li");
  const profile = document.createElement("a");
  profile.href = `/core/debaters/${id}`;
  profile.target = "_blank";
  profile.rel = "noopener";
  profile.textContent = school ? `${name} (${school})` : name;
  const remove = document.createElement("button");
  remove.type = "button";
  remove.className = "btn btn-link text-danger btn-sm";
  remove.textContent = "Delete";
  remove.setAttribute("aria-label", `Delete ${name}`);
  remove.addEventListener("click", async () => {
    if (!window.confirm(`Delete ${name}? This cannot be undone.`)) return;
    remove.disabled = true;
    try {
      const response = await fetch(`${profile.pathname}/delete`, {
        method: "POST",
        body: new URLSearchParams({
          csrfmiddlewaretoken: form.elements.csrfmiddlewaretoken.value,
        }),
      });
      if (response.ok && new URL(response.url).pathname === "/core/debaters/") {
        item.remove();
        report(`${name} deleted.`);
        form.elements.first_name.focus();
        return;
      }
      report(`Could not delete ${name}. Open their profile to check.`, true);
    } catch {
      report(`Couldn't confirm deletion. Check ${name}'s profile.`, true);
    } finally {
      remove.disabled = false;
    }
  });
  item.append(profile, " ", remove);
  list.prepend(item);
}

form.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (submit.disabled) return;
  const fields = new FormData(form);
  const name = [fields.get("first_name").trim(), fields.get("last_name").trim()]
    .filter(Boolean)
    .join(" ");
  const school = form.elements.school.selectedOptions[0].text.replace(
    /^<\d+>\s*/,
    "",
  );
  fields.set("ajax", "1");
  submit.disabled = true;
  report("Creating debater…");
  try {
    const response = await fetch(form.action, {
      method: "POST",
      body: new URLSearchParams(fields),
    });
    const id = (await response.text()).trim();
    if (!response.ok || !/^\d+$/.test(id)) {
      report("Could not create the debater. Check the name and school.", true);
      return;
    }
    addPerson(id, name, school);
    report(`${name} created.`);
    // Don't clear the next person's information if typing has already begun.
    if (
      ["first_name", "last_name", "school"].every(
        (key) => form.elements[key].value === fields.get(key),
      )
    ) {
      form.reset();
      window.jQuery?.(form.elements.school).val(null).trigger("change");
      form.elements.first_name.focus();
    }
  } catch {
    report(
      "Couldn't confirm creation. Search for the debater before trying again.",
      true,
    );
  } finally {
    submit.disabled = false;
  }
});
