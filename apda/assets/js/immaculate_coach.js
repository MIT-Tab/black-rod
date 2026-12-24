// The report is private and fetched only when its owner opens a finished board.
function element(tag, style, ...content) {
  const node = document.createElement(tag);
  node.className = style;
  node.append(...content);
  return node;
}

function jump(target, style, ...content) {
  const button = element("button", style, ...content);
  button.type = "button";
  button.dataset.coachGo = target;
  return button;
}

function coordinate(i) {
  return `${"ABC"[i % 3]}${Math.floor(i / 3) + 1}`;
}

function insight(target, label, text) {
  const arrow = element("span", "coach-arrow", "›");
  arrow.setAttribute("aria-hidden", "true");
  return jump(
    target,
    "coach-highlight",
    element("span", "coach-label", label),
    element("span", "", text),
    arrow,
  );
}

function points(n) {
  return `${n} ${n === 1 ? "point" : "points"}`;
}

function outcome(cell) {
  if (!cell.points) return cell.answer == null ? "Left open" : "Given up";
  return cell.penalty ? "Recovered" : "First try";
}

function rarityNote({ explanation, swap, swap_explanation: alternative }) {
  if (!explanation) return "";
  const { career, frequencies, floor, curved } = explanation;
  if (alternative) {
    const other = alternative.career;
    const gains = [
      [
        other.inactivity - career.inactivity,
        "gets a bigger bonus for time since their last active season",
      ],
      [
        career.standings_discount - other.standings_discount,
        "loses fewer rarity points to the standings deduction",
      ],
      [
        career.attendance_discount - other.attendance_discount,
        "loses fewer rarity points to tournament attendance",
      ],
      [
        career.career_discount - other.career_discount,
        "has a smaller career-length deduction",
      ],
      ...frequencies.map(({ discount }, i) => [
        discount - alternative.frequencies[i].discount,
        `loses fewer rarity points to repeat matches for the ${i ? "column" : "row"} clue`,
      ]),
    ];
    const [gain, reason] = gains.sort(([a], [b]) => b - a)[0];
    if (gain >= 1) {
      return `${swap.name} ${reason}.`;
    }
  }
  if (floor > curved) return "The square’s minimum raised your score.";
  const factors = [
    [career.inactivity, "Time since their last active season added"],
    [career.standings_discount, "Standings points cost this pick"],
    [career.attendance_discount, "Tournament attendance cost this pick"],
    [career.career_discount, "Career length cost this pick"],
    ...frequencies.map(({ discount, matches }, i) => [
      discount,
      `${matches} qualifying ${matches === 1 ? "match" : "matches"} for the ${i ? "column" : "row"} cost this pick`,
    ]),
  ];
  const [amount, why] = factors.sort(([a], [b]) => b - a)[0];
  return amount >= 1
    ? `${why} ${points(Number(amount.toFixed(1)))} of raw rarity.`
    : "";
}

function verdict(cell) {
  if (!cell.points) {
    if (cell.answer == null)
      return "This square was still open when the round ended.";
    return cell.answer
      ? `${cell.answer} was revealed. Giving up earned zero and cost no extra points.`
      : "Giving up earned zero and cost no extra points.";
  }
  const { higher, available } = cell;
  if (!available) return "Your pick matched both clues.";
  if (available === 1 && !higher)
    return "You found the only answer listed for both clues.";
  if (!higher) return "You picked a top-scoring answer for this square.";
  if (higher === 1) return "Only one answer scored higher than yours.";
  return `Your pick fit both clues. ${higher} of ${available} answers scored higher.`;
}

function pattern(cells) {
  const counts = new Map();
  cells.forEach(({ clues, misses, approximate }) => {
    if (approximate) return;
    misses.forEach(({ matches }) => {
      matches.forEach((match, i) => {
        if (match === false && matches[1 - i] === true) {
          counts.set(clues[i], (counts.get(clues[i]) ?? 0) + 1);
        }
      });
    });
  });
  const [clue, count] = [...counts].sort((a, b) => b[1] - a[1])[0] ?? [];
  if (count) {
    const subject = count === 1 ? "One guess" : `${count} guesses`;
    return `Check “${clue}” first. ${subject} missed just that clue.`;
  }
  if (cells.some((c) => c.penalty)) {
    return "Before trying a second name, check both clues. Every miss costs points even if you solve the square later.";
  }
  if (cells.some((c) => !c.points)) {
    return "Start with the square that has the fewest options. Save its debaters when you work on easier clues.";
  }
  return "When two names fit, try the debater with fewer qualifying results. Repeat matches reduce rarity.";
}

function overview({ cells, maximum, rarity, penalty, peers, score }) {
  const view = element("div", "coach-overview");
  const solved = cells.filter((c) => c.points);
  const clean = solved.filter((c) => !c.penalty).length;
  const misses = cells.reduce((sum, c) => sum + c.misses.length, 0);
  view.append(
    element("h3", "", `${solved.length}/9 solved`),
    element(
      "p",
      "coach-muted",
      `${clean} on the first try · ${misses} ${misses === 1 ? "miss" : "misses"}${penalty ? ` (−${penalty} pts)` : ""}`,
    ),
  );
  if (maximum > 0) {
    const meter = element("progress", "");
    meter.max = maximum;
    meter.value = rarity;
    const percent = Math.round((rarity / maximum) * 1000) / 10;
    const label = `${percent}% of possible rarity`;
    meter.setAttribute("aria-label", "Rarity earned before penalties");
    meter.setAttribute("aria-valuetext", `${rarity} of ${points(maximum)}`);
    view.append(
      element(
        "div",
        "coach-progress",
        element("strong", "", label),
        element("span", "coach-muted", `${rarity} / ${maximum} pts`),
        meter,
      ),
    );
  }
  if (peers) {
    const diff = score - peers.median;
    const comparison = diff
      ? `${points(Math.abs(diff))} ${diff > 0 ? "above" : "below"}`
      : "level with";
    view.append(
      element(
        "p",
        "coach-compare",
        `You finished ${comparison} the median of ${peers.median} among ${peers.count} other finishers.`,
      ),
    );
  }
  function highlight(label, cell, text) {
    const i = cells.indexOf(cell);
    view.append(insight(i, `${label} · ${coordinate(i)}`, text));
  }
  const standout = solved.sort(
    (a, b) => b.net - a.net || b.points - a.points,
  )[0];
  if (standout) {
    const how = standout.penalty
      ? `after ${standout.misses.length} ${standout.misses.length === 1 ? "miss" : "misses"}`
      : "on your first try";
    highlight(
      "Best square",
      standout,
      `${standout.answer} earned ${points(standout.points)} ${how}.`,
    );
  }
  const gain = (c) => c.swap.score - c.points;
  const upgrade = cells
    .filter((c) => c.swap)
    .sort((a, b) => gain(b) - gain(a))[0];
  if (upgrade) {
    highlight(
      "Biggest single gain",
      upgrade,
      `${upgrade.swap.name} would add ${points(gain(upgrade))} without changing your other answers.`,
    );
  } else if (maximum != null && maximum > rarity) {
    view.append(
      insight(
        "best",
        "Try a different order",
        `Moving debaters between squares could add ${points(maximum - rarity)}. See the coach’s grid.`,
      ),
    );
  }
  const perfect = maximum === rarity && !penalty && solved.length === 9;
  view.append(
    element(
      "p",
      "coach-tip",
      element("strong", "coach-label", perfect ? "Top marks" : "Next time"),
      perfect
        ? "You reached the highest possible rarity total without a single miss."
        : pattern(cells),
    ),
  );
  return view;
}

function missedClues({ matches, details, elsewhere }) {
  let message = "Neither clue matched.";
  if (matches.includes(null)) {
    message = matches
      .map((match, i) => {
        const status = match ? "matched" : "missed";
        return `${i ? "Column" : "Row"} ${match == null ? "unknown" : status}.`;
      })
      .join(" ");
  } else if (matches.every(Boolean)) {
    message =
      "Both clues match the available records. The saved guess was marked incorrect.";
  } else if (matches[0]) message = "Matched the row. Missed the column.";
  else if (matches[1]) message = "Matched the column. Missed the row.";
  const notes = (details ?? []).filter(Boolean).map((text) => `${text}.`);
  if (elsewhere) {
    const fit = elsewhere.recovered
      ? "You used this pick correctly in"
      : "This pick fit";
    notes.push(
      `${fit} ${coordinate(elsewhere.cell)} for ${points(elsewhere.points)}.`,
    );
  }
  return [message, ...notes].join(" ");
}

function square({ cells, peers }, i) {
  const c = cells[i];
  const view = element("div", "coach-square");
  const clueList = element("dl", "coach-clues");
  c.clues.forEach((clue, index) => {
    clueList.append(
      element("dt", "", index ? "Column" : "Row"),
      element("dd", "", clue),
    );
  });
  view.append(
    element(
      "span",
      "coach-label",
      `${coordinate(i)} · Square ${i + 1} of 9${c.points ? ` · ${outcome(c)}` : ""}`,
    ),
    element(
      "h3",
      "",
      c.points ? c.answer : outcome(c),
      element("span", "coach-net", `${c.net} pts`),
    ),
    clueList,
  );
  if (c.penalty || c.tier) {
    const terms = [`${c.tier?.label ?? "No solve"} · ${c.points} rarity`];
    if (c.penalty) terms.push(` − ${c.penalty} penalty = ${c.net} net`);
    view.append(element("p", "coach-math", ...terms));
  }
  view.append(
    element("p", "", [verdict(c), rarityNote(c)].filter(Boolean).join(" ")),
  );
  if (c.misses.length) {
    const list = element("ul", "coach-misses");
    c.misses.forEach((miss) => {
      list.append(
        element(
          "li",
          "",
          element("strong", "", miss.name),
          " · ",
          missedClues(miss),
        ),
      );
    });
    view.append(element("h4", "coach-label", "Where you lost points"), list);
    if (c.approximate)
      view.append(
        element(
          "p",
          "coach-muted",
          "Clue matches are estimates from currently available results.",
        ),
      );
  }
  if (c.swap) {
    const { name, school, score } = c.swap;
    view.append(
      element(
        "p",
        "coach-tip",
        element(
          "strong",
          "coach-label",
          `${c.points ? "Best single swap" : "Best available pick"} · +${score - c.points} pts`,
        ),
        element("strong", "", name),
        school ? ` (${school})` : "",
        ` fits both clues for ${points(score)} without changing your other picks.`,
      ),
    );
  }
  const to = cells.findIndex((other) => other.optimal?.moved_from === i);
  const from = c.optimal?.moved_from;
  if (to >= 0 || from != null) {
    const move = to >= 0 ? cells[to].optimal : c.optimal;
    const source = to >= 0 ? i : from;
    const destination = to >= 0 ? to : i;
    const fill = cells[source].optimal;
    view.append(
      insight(
        "best",
        "How the coach rearranges the grid",
        `Move ${move.name} to ${coordinate(destination)} for ${points(move.score)}. ` +
          `Use ${fill.name} in ${coordinate(source)} for ${points(fill.score)}.`,
      ),
    );
  } else if (!c.swap && c.higher && c.points) {
    view.append(
      element(
        "p",
        "coach-tip",
        "Every higher-scoring choice was already used elsewhere on your grid.",
      ),
    );
  }
  if (peers) {
    const same = peers.same_pick[i]
      ? ` ${peers.same_pick[i]} chose the same debater.`
      : " You were the only one to choose this debater.";
    view.append(
      element(
        "p",
        "coach-muted",
        `${peers.solved[i]} of ${peers.count} other finishers solved this square.`,
        c.points ? same : "",
      ),
    );
  }
  return view;
}

function lineup({ cells, maximum, rarity }) {
  const list = element("div", "coach-lineup");
  cells.forEach(({ optimal }, i) => {
    let note = optimal.selected ? "Your pick" : "";
    if (optimal.moved_from != null)
      note = `From ${coordinate(optimal.moved_from)}`;
    list.append(
      jump(
        i,
        "",
        element("b", "coach-label", coordinate(i)),
        optimal.name,
        element("span", "coach-muted", note),
        element("strong", "", optimal.score),
      ),
    );
  });
  return element(
    "div",
    "",
    element(
      "h3",
      "",
      "Coach’s grid",
      element("span", "coach-net", `${maximum} pts`),
    ),
    element(
      "p",
      "coach-muted",
      maximum === rarity
        ? "Your picks earned the highest possible rarity total with nine different debaters."
        : `These nine distinct picks beat your rarity total by ${points(maximum - rarity)} before penalties.`,
      " Select a pick to review its clues.",
    ),
    list,
  );
}

function scorecard(dialog, report) {
  const { score, rarity, penalty, time_penalty: time, maximum, cells } = report;
  const scoreBox = dialog.querySelector("[data-coach-score]");
  scoreBox.replaceChildren(
    element("span", "coach-label", "Your score"),
    element("strong", "", score, element("small", "", " pts")),
    element(
      "p",
      "coach-muted",
      `${rarity} rarity − ${penalty} penalty${time ? ` − ${time} for time` : ""}`,
    ),
  );
  const map = dialog.querySelector("[data-coach-map]");
  cells.forEach((cell, i) => {
    const style = cell.tier ? `immaculate-rarity-${cell.tier.key}` : "";
    const button = jump(
      i,
      style,
      element("small", "", coordinate(i)),
      element("strong", "", cell.net),
    );
    button.setAttribute(
      "aria-label",
      `${coordinate(i)}, ${cell.clues.join(" and ")}, ${outcome(cell)}, ${cell.net} net points`,
    );
    map.append(button);
  });
  const best = dialog.querySelector("[data-coach-best]");
  if (maximum != null) {
    best.hidden = false;
    best.dataset.coachGo = "best";
    best.append("Coach’s grid", element("strong", "", `${maximum} pts ›`));
  }
}

export default function initCoach(grid) {
  const dialog = grid.querySelector("#grid-coach");
  if (!dialog) return;
  const report = dialog.querySelector("[data-coach-report]");
  const loading = dialog.querySelector("[data-coach-loading]");
  const retry = dialog.querySelector("[data-coach-retry]");
  const page = dialog.querySelector("[data-coach-page]");
  const previous = dialog.querySelector("[data-coach-prev]");
  const next = dialog.querySelector("[data-coach-next]");
  const summary = dialog.querySelector("[data-coach-summary]");
  const answers = dialog.querySelector("[data-review-cell]");
  let data;
  let target;
  let opener;
  let pending;

  function show(destination) {
    const i = Number(destination);
    const detail = Number.isInteger(i);
    const best = destination === "best";
    const content = () => (best ? lineup(data) : overview(data));
    page.replaceChildren(detail ? square(data, i) : content());
    dialog.dataset.view = detail ? "square" : destination;
    dialog.querySelectorAll("aside [data-coach-go]").forEach((button) => {
      if (button.dataset.coachGo === String(destination))
        button.setAttribute("aria-current", "true");
      else button.removeAttribute("aria-current");
    });
    summary.hidden = !detail && !best;
    answers.hidden = !detail;
    answers.dataset.reviewCell = detail ? i : 0;
    previous.hidden = !detail || i === 0;
    previous.dataset.coachGo = i - 1;
    next.dataset.coachGo = detail ? i + 1 : 0;
    let label = detail ? "Next" : "Review squares";
    if (i === 8) {
      next.dataset.coachGo = data.maximum == null ? "summary" : "best";
      label = data.maximum == null ? "Finish" : "Best grid";
    }
    next.setAttribute("aria-label", label === "Next" ? "Next square" : label);
    next.replaceChildren(element("span", "", label), " →");
    dialog.querySelector(".coach-body").scrollTop = 0;
    if (
      !dialog.contains(document.activeElement) ||
      !document.activeElement.getClientRects().length
    )
      next.focus();
  }

  async function open() {
    if (data) {
      show(target);
      return;
    }
    retry.hidden = true;
    const status = loading.querySelector("[role=status]");
    status.textContent = "Reviewing your grid…";
    const url = new URL(grid.dataset.answersUrl, window.location.href);
    url.searchParams.set("day", grid.dataset.day);
    url.searchParams.set("board", grid.dataset.board);
    url.searchParams.set("view", "coach");
    const request = new AbortController();
    pending = request;
    try {
      const response = await fetch(url, { signal: request.signal });
      if (response.redirected || !response.ok) throw new Error();
      const result = await response.json();
      if (pending !== request) return;
      scorecard(dialog, result);
      data = result;
      loading.hidden = true;
      report.hidden = false;
      show(target);
    } catch {
      if (pending !== request) return;
      status.textContent =
        "The review is unavailable. Try again or refresh the grid.";
      retry.hidden = false;
    }
  }

  grid.querySelectorAll("[data-coach-open]").forEach((button) => {
    button.removeAttribute("disabled");
    button.addEventListener("click", () => {
      opener = button;
      target = button.dataset.coachOpen;
      dialog.showModal();
      open();
    });
  });
  dialog.addEventListener("click", (event) => {
    const button = event.target.closest("[data-coach-go]");
    if (button) show(button.dataset.coachGo);
  });
  dialog.addEventListener("keydown", (event) => {
    if (event.altKey || event.metaKey || event.ctrlKey || report.hidden) return;
    if (event.key === "ArrowRight") next.click();
    else if (event.key === "ArrowLeft") {
      if (!previous.hidden) previous.click();
      else if (!summary.hidden) summary.click();
    } else return;
    event.preventDefault();
  });
  summary.addEventListener("click", () => show("summary"));
  retry.addEventListener("click", open);
  dialog
    .querySelector("[data-coach-close]")
    .addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => {
    pending?.abort();
    pending = null;
    opener?.focus();
  });
}
