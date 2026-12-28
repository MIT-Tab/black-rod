import initDuel, { updateDuelKey } from "./immaculate_duel";

function initResultsSharing(grid) {
  const button = grid.querySelector("[data-copy-results]");
  if (!button) return;

  const text = grid.querySelector("#immaculate-share-results");
  const status = grid.querySelector("[data-copy-status]");
  const fallback = grid.querySelector("[data-share-fallback]");
  const playUrl = new URL(grid.dataset.playUrl, window.location.href);
  text.value = `${text.value}\n${playUrl.href}`;
  button.removeAttribute("disabled");
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(text.value);
      status.textContent = "Results copied.";
    } catch {
      fallback.hidden = false;
      text.focus();
      text.select();
      status.textContent = "Select and copy your results below.";
    }
  });
}

function renderMissNames(list, names) {
  list.replaceChildren();
  names.forEach((name) => {
    const item = document.createElement("li");
    item.className = "list-group-item font-weight-bold";
    item.textContent = name;
    list.append(item);
  });
}

function renderMissTable(table, misses, clues) {
  const headers = table.querySelectorAll("[data-miss-clue]");
  clues.forEach((clue, index) => {
    headers[index].textContent = clue;
  });
  table.tBodies[0]?.remove();
  const body = table.createTBody();
  misses.forEach((miss) => {
    const row = body.insertRow();
    const name = document.createElement("th");
    name.scope = "row";
    name.textContent = miss.name;
    row.append(name);
    miss.matches.forEach((matched, index) => {
      const cell = row.insertCell();
      const result = matched ? "Yes" : "No";
      cell.textContent = matched === null ? "Unknown" : result;
      const detail = miss.details?.[index];
      if (detail) {
        const note = document.createElement("small");
        note.className = "d-block text-muted";
        note.textContent = detail;
        cell.append(note);
      }
    });
  });
}

const scoreNumber = new Intl.NumberFormat(undefined, {
  maximumFractionDigits: 2,
});
const scoreAdjustment = new Intl.NumberFormat(undefined, {
  maximumFractionDigits: 2,
  signDisplay: "exceptZero",
});

function renderScoreExplanation(answer) {
  const panel = document.createElement("div");
  panel.className = "immaculate-score-explanation";
  const addNote = (text) => {
    const note = document.createElement("p");
    note.className = "immaculate-score-note";
    note.textContent = text;
    panel.append(note);
  };
  const { explanation, recalculated_score: recalculatedScore } = answer;
  if (!explanation) {
    addNote("The original breakdown is unavailable for this published score.");
    return panel;
  }

  if (recalculatedScore != null) {
    addNote("Estimate using current records and scoring.");
  }
  const { career, frequencies, raw, curved, floor, cap } = explanation;
  const finalScore = recalculatedScore ?? answer.score;
  const legacyAdjustment =
    career.legacy_award_discount ?? career.prestige_discount ?? 0;
  const { attendance } = career;
  const attendanceWeighted = attendance?.weighted != null;
  const attendanceDetail = attendance
    ? (() => {
        const count = `${attendance.tournaments} ${attendance.tournaments === 1 ? "tournament" : "tournaments"}`;
        return attendanceWeighted
          ? `${count} · ${scoreNumber.format(attendance.weighted)} weighted`
          : count;
      })()
    : null;
  const hasWeightedClue = frequencies.some(
    ({ matches, weighted_matches: weighted }) =>
      weighted != null &&
      scoreNumber.format(weighted) !== scoreNumber.format(matches),
  );
  const rows = [
    ["Starting rarity", career.base],
    ["Time since last active season", career.inactivity, true],
    [
      legacyAdjustment ? "Standings and awards" : "Standings points",
      -(career.standings_discount + legacyAdjustment),
      true,
    ],
    ["Career length", -career.career_discount, true],
    [
      "Tournament attendance",
      -career.attendance_discount,
      true,
      attendanceDetail,
    ],
    ...frequencies.map(
      (
        {
          matches,
          discount,
          minimum_matches: minimumMatches,
          weighted_matches: weighted,
        },
        index,
      ) => {
        const parts = [
          `${matches} qualifying ${matches === 1 ? "match" : "matches"}`,
        ];
        if (
          weighted != null &&
          scoreNumber.format(weighted) !== scoreNumber.format(matches)
        ) {
          parts.push(`${scoreNumber.format(weighted)} weighted`);
        }
        if (minimumMatches != null && minimumMatches > 1) {
          parts.push(`${minimumMatches} required`);
        }
        return [
          index === 0 ? "Row clue" : "Column clue",
          discount ? -discount : 0,
          true,
          parts.join(" · "),
        ];
      },
    ),
    ["Raw rarity", raw],
  ];
  const minimum = floor > curved;
  const capped = Math.round(Math.max(curved, floor)) > cap;
  const converted = scoreNumber.format(curved);
  if (
    converted !== scoreNumber.format(raw) &&
    converted !== scoreNumber.format(finalScore)
  ) {
    rows.push([
      minimum || capped ? "Before score limits" : "Before rounding",
      curved,
    ]);
  }
  if (recalculatedScore != null && recalculatedScore !== answer.score) {
    rows.push(["Estimated score", recalculatedScore]);
  }

  const breakdown = document.createElement("dl");
  breakdown.className = "immaculate-score-breakdown";
  rows.forEach(([label, points, adjustment, detail]) => {
    const row = document.createElement("div");
    const term = document.createElement("dt");
    term.textContent = label;
    if (detail) {
      const context = document.createElement("span");
      context.className = "immaculate-score-context";
      context.textContent = detail;
      term.append(context);
    }
    const value = document.createElement("dd");
    value.textContent = (adjustment ? scoreAdjustment : scoreNumber).format(
      points,
    );
    row.append(term, value);
    breakdown.append(row);
  });
  panel.append(breakdown);
  if (attendanceWeighted) {
    addNote("Larger fields count more. Nationals count double.");
  } else if (hasWeightedClue) {
    addNote(
      "Larger fields count more for tournament accomplishments. Nationals count double.",
    );
  }
  if (minimum) addNote("This square’s minimum raised the score.");
  if (capped) addNote(`This answer reached its ${cap}-point cap.`);
  if (answer.tier.key === "rare" && answer.score < 50) {
    addNote("The highest-scoring answer in a square is always at least Rare.");
  }
  return panel;
}

function initAnswerReview(grid, missNames) {
  const modal = grid.querySelector("#immaculate-answers");
  if (!modal) return;

  const select = modal.querySelector("#immaculate-answer-cell");
  const results = modal.querySelector("[data-answer-results]");
  const status = modal.querySelector("[data-answer-status]");
  const clue = modal.querySelector("[data-answer-clue]");
  const missSection = modal.querySelector("[data-miss-section]");
  const missResults = modal.querySelector("[data-miss-results]");
  const missTable = modal.querySelector("[data-miss-table]");
  const missNote = modal.querySelector("[data-miss-note]");
  const hasAnswerKey = modal.hasAttribute("data-answer-key");
  let opener;
  let activeRequest;

  async function loadAnswers() {
    clue.textContent = select.selectedOptions[0].dataset.clue;
    updateDuelKey(grid);
    const misses = missNames[select.value] ?? [];
    clue.hidden = false;
    missSection.hidden = hasAnswerKey && !misses.length;
    missResults.hidden = false;
    if (missTable) missTable.hidden = true;
    renderMissNames(missResults, misses);
    missNote.textContent = misses.length ? "" : "No incorrect guesses.";
    if (!hasAnswerKey) return;
    if (activeRequest) activeRequest.abort();
    const request = new AbortController();
    activeRequest = request;
    results.replaceChildren();
    status.textContent = "Loading answers…";
    const url = new URL(grid.dataset.answersUrl, window.location.href);
    url.searchParams.set("day", grid.dataset.day);
    url.searchParams.set("board", grid.dataset.board);
    url.searchParams.set("cell", select.value);
    try {
      const response = await fetch(url, { signal: request.signal });
      if (!response.ok || response.redirected)
        throw new Error("Answers unavailable");
      const data = await response.json();
      if (activeRequest !== request) return;
      missSection.hidden = !data.misses.length;
      if (data.misses.length) {
        renderMissTable(missTable, data.misses, data.clues);
        missTable.hidden = false;
        missResults.hidden = true;
        missNote.textContent = data.approximate
          ? "Clue matches use the tournament records available now."
          : "";
      } else {
        renderMissNames(missResults, []);
        missNote.textContent = "No incorrect guesses.";
      }
      data.answers.forEach((answer) => {
        const item = document.createElement("li");
        item.className = "list-group-item immaculate-answer-item";
        const details = document.createElement("details");
        const summary = document.createElement("summary");
        const chevron = document.createElement("span");
        chevron.className = "immaculate-answer-chevron";
        chevron.setAttribute("aria-hidden", "true");
        const profile = document.createElement("span");
        profile.className = "immaculate-answer-profile";
        if (answer.selected) {
          const label = document.createElement("span");
          label.className = "immaculate-answer-label";
          label.textContent = "Your answer";
          profile.append(label);
        }
        const name = document.createElement("strong");
        name.textContent = answer.name;
        profile.append(name);
        if (answer.school) {
          const school = document.createElement("small");
          school.className = "d-block";
          school.textContent = answer.school;
          profile.append(school);
        }
        const score = document.createElement("span");
        score.className = `immaculate-answer-score immaculate-rarity-${answer.tier.key}`;
        score.textContent = `${answer.tier.label} · ${answer.score} pts`;
        summary.append(chevron, profile, score);
        details.append(summary);
        if (answer.selected) {
          details.append(renderScoreExplanation(answer));
          details.open = true;
        } else {
          details.addEventListener(
            "toggle",
            () => details.append(renderScoreExplanation(answer)),
            { once: true },
          );
        }
        item.append(details);
        results.append(item);
      });
      status.textContent = `${data.answers.length} valid answers`;
    } catch {
      if (activeRequest === request && !request.signal.aborted) {
        status.textContent =
          "Answers are unavailable. Choose the square again to retry.";
      }
    }
  }

  grid.querySelectorAll("[data-review-cell]").forEach((button) => {
    button.addEventListener("click", () => {
      opener = button;
      select.value = button.dataset.reviewCell;
      modal.showModal();
      select.focus();
      loadAnswers();
    });
    button.removeAttribute("disabled");
  });
  select.addEventListener("change", loadAnswers);
  modal
    .querySelector("[data-close-answers]")
    .addEventListener("click", () => modal.close());
  modal.addEventListener("close", () => {
    // A different square may already be open when the previous close event fires.
    if (modal.open) return;
    if (activeRequest) activeRequest.abort();
    if (opener) opener.focus();
  });
}

function initImmaculateGrid() {
  const grid = document.querySelector("[data-immaculate-grid]");
  if (!grid) return;
  initDuel(grid);
  const missNames = JSON.parse(
    grid.querySelector("#immaculate-miss-names")?.textContent ?? "{}",
  );
  initResultsSharing(grid);
  initAnswerReview(grid, missNames);
  const giveUp = grid.querySelector("#immaculate-give-up");
  giveUp?.addEventListener("submit", (event) => {
    const question =
      event.submitter?.value === "all"
        ? "Give up on the whole board? Each open square reveals an answer for 0 points. You keep your current score."
        : "Give up this square and reveal an answer for 0 points?";
    if (!window.confirm(question)) event.preventDefault();
  });
  // Enabled last so the whole board can never be given up without the question above.
  grid.querySelector("[data-give-up-board]")?.removeAttribute("disabled");

  const modal = grid.querySelector("#immaculate-guess");
  if (!modal) return;

  const form = modal.querySelector("form");
  const cell = form.elements.namedItem("cell");
  const debater = form.elements.namedItem("debater");
  const clue = modal.querySelector("[data-immaculate-clue]");
  const input = modal.querySelector("#immaculate-name");
  const status = modal.querySelector("[data-search-status]");
  const results = modal.querySelector("[data-search-results]");
  const submit = modal.querySelector("[type=submit]");
  const pickerMisses = modal.querySelector("[data-picker-misses]");
  let opener;
  let timer;
  let searchNumber = 0;
  let activeRequest;
  const knownMatches = new Map();

  function clearSearch() {
    clearTimeout(timer);
    if (activeRequest) activeRequest.abort();
    searchNumber += 1;
    debater.value = "";
    submit.disabled = true;
    results.replaceChildren();
    status.textContent = "";
  }

  function addOption(match) {
    const option = document.createElement("button");
    option.type = "button";
    option.className = "list-group-item list-group-item-action";
    option.textContent = match.school
      ? `${match.name} · ${match.school}`
      : match.name;
    option.addEventListener("click", () => {
      clearSearch();
      debater.value = match.id;
      input.value = match.name;
      status.textContent = `Selected ${option.textContent}`;
      submit.disabled = false;
      submit.focus();
    });
    results.append(option);
  }

  function previousMatches(query) {
    const words = query.toLocaleLowerCase().split(/\s+/);
    return [...knownMatches.values()]
      .filter((match) =>
        words.every((word) => match.name.toLocaleLowerCase().includes(word)),
      )
      .slice(0, 12);
  }

  async function loadResults(query, number) {
    const url = new URL(form.dataset.searchUrl, window.location.href);
    url.searchParams.set("q", query);
    const request = new AbortController();
    activeRequest = request;
    try {
      const response = await fetch(url, { signal: request.signal });
      if (!response.ok || response.redirected) throw new Error("Search failed");
      const data = await response.json();
      if (number !== searchNumber) return;
      data.results.forEach((match) =>
        knownMatches.set(match.person ?? match.id, match),
      );
      const matches = data.results.length
        ? data.results
        : previousMatches(query);
      results.replaceChildren();
      matches.forEach(addOption);
      status.textContent = matches.length ? "" : "No debaters match that name.";
    } catch {
      if (number === searchNumber) {
        status.textContent = "Search is unavailable. Try again.";
      }
    }
  }

  grid.querySelectorAll("[data-cell]").forEach((button) => {
    button.addEventListener("click", () => {
      opener = button;
      cell.value = button.dataset.cell;
      clue.textContent = button.dataset.clue;
      const misses = missNames[cell.value] ?? [];
      pickerMisses.hidden = misses.length === 0;
      renderMissNames(
        pickerMisses.querySelector("[data-miss-results]"),
        misses,
      );
      input.value = "";
      clearSearch();
      modal.showModal();
      input.focus();
    });
    button.removeAttribute("disabled");
  });
  modal
    .querySelector("[data-close-picker]")
    .addEventListener("click", () => modal.close());
  modal.addEventListener("close", () => {
    clearSearch();
    if (opener) opener.focus();
  });
  input.addEventListener("input", () => {
    clearSearch();
    const query = input.value.trim().replace(/\s+/g, " ");
    if (query.length < 2) return;
    previousMatches(query).forEach(addOption);
    status.textContent = "Searching…";
    const number = searchNumber;
    timer = setTimeout(() => loadResults(query, number), 180);
  });
  form.addEventListener("submit", (event) => {
    if (!debater.value || submit.disabled) {
      event.preventDefault();
      return;
    }
    submit.disabled = true;
  });
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", initImmaculateGrid, {
    once: true,
  });
} else {
  initImmaculateGrid();
}
