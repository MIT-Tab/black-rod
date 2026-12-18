const points = new Intl.NumberFormat("en-US", { maximumFractionDigits: 2 });

function placeLabel(place) {
  if (!place || place < 0) return "—";
  if (place === 1) return "1st";
  if (place === 2) return "2nd";
  if (place <= 4) return "Semis";
  if (place <= 8) return "Quarters";
  if (place <= 16) return "Octos";
  if (place <= 32) return "Doubles";
  if (place <= 64) return "Quads";
  return `Top ${place}`;
}

function tournament(source) {
  const label = document.createElement(source.url ? "a" : "span");
  let name = source.name || "Tournament not recorded";
  if (source.qualification) {
    // "Temple (Gender Minority)" and "Dartmouth NorthAms" already
    // include the type shown alongside the tournament.
    const ending = [
      ` (${source.qualification})`,
      ` ${source.qualification}`,
    ].find((suffix) => name.endsWith(suffix));
    if (ending) name = name.slice(0, -ending.length);
  }
  label.textContent = name;
  if (source.url) label.href = source.url;
  if (source.live) label.append(" (live)");
  return label;
}

function renderBreakdown(dialog, { earned, contribution, sources }) {
  const results = dialog.querySelector("tbody");
  const quals = dialog.querySelector(".coty-quals ul");
  results.replaceChildren();
  quals.replaceChildren();
  let listed = 0;
  const ranked = [...sources].sort((a, b) => (b.points || 0) - (a.points || 0));
  ranked.forEach((source) => {
    if (source.qualification) {
      const item = document.createElement("li");
      item.append(tournament(source));
      if (source.name !== source.qualification) {
        const detail = document.createElement("span");
        detail.textContent = source.qualification;
        item.append(detail);
      }
      quals.append(item);
    } else if (source.points > 0) {
      const row = results.insertRow();
      row.insertCell().append(tournament(source));
      row.insertCell().textContent = placeLabel(source.place);
      row.insertCell().textContent = points.format(source.points);
      listed += source.points;
    }
  });
  dialog.querySelector("thead").toggleAttribute("hidden", !results.rows.length);
  dialog
    .querySelector(".coty-quals")
    .toggleAttribute("hidden", !quals.childElementCount);

  // The board total is authoritative, including seasons with partial records.
  const counted = Math.min(60, earned);
  const bonus = contribution - counted;
  const summary = (selector, text, visible = true) => {
    const row = dialog.querySelector(selector);
    row.hidden = !visible;
    row.cells[1].textContent = text;
  };
  summary(".coty-counted", points.format(counted), bonus > 0);
  summary(".coty-bonus", `+${points.format(bonus)}`, bonus > 0);
  summary(".coty-total", points.format(contribution));

  const note = dialog.querySelector(".coty-note");
  note.hidden = Math.abs(listed - earned) < 0.005;
  note.textContent = listed
    ? `Current scoring gives ${points.format(listed)} points. The published total is ${points.format(earned)}.`
    : "Individual tournament results aren’t available for these points.";
}

// Leave the original profile URL available for new tabs and without JavaScript.
export function showCoty(event, data) {
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  const dialog = document.getElementById("coty-dialog");
  if (!dialog?.showModal) return;
  event.preventDefault();
  const trigger = event.currentTarget;
  dialog.querySelector("#coty-name").textContent = trigger.textContent.trim();
  const profile = dialog.querySelector(".coty-profile");
  profile.hidden = !trigger.href;
  if (trigger.href) profile.href = trigger.href;
  else profile.removeAttribute("href");
  renderBreakdown(dialog, data);
  dialog.showModal();
  dialog.querySelector(".coty-body").scrollTop = 0;
}

export function initCoty() {
  document.querySelectorAll("[data-coty-sources]").forEach((cell) => {
    const trigger = cell.querySelector('[aria-haspopup="dialog"]');
    trigger.addEventListener("click", (event) => {
      showCoty(event, {
        earned: Number(cell.dataset.points),
        contribution: Number(cell.dataset.contribution),
        sources: JSON.parse(cell.dataset.cotySources),
      });
    });
  });
}
