import {
  Chart,
  BarController,
  BarElement,
  CategoryScale,
  LinearScale,
  Tooltip,
} from "chart.js";

Chart.register(BarController, BarElement, CategoryScale, LinearScale, Tooltip);
const metric = document.getElementById("season-metric");
const canvas = document.getElementById("debatersChart");
const table = document.querySelector(".season-data table");
const styles = getComputedStyle(document.documentElement);
const color = (token) => styles.getPropertyValue(token).trim();

// Space the labels across the available plot, including both endpoints.
function seasonTick(value, index, ticks) {
  const last = ticks.length - 1;
  const intervals = Math.max(1, Math.floor((this.chart.width - 95) / 78));
  if (last <= intervals) return this.getLabelForValue(value);
  const nearest = Math.round((index / last) * intervals);
  return index === Math.round((nearest / intervals) * last)
    ? this.getLabelForValue(value)
    : "";
}

const chart = new Chart(canvas, {
  type: "bar",
  data: { labels: [], datasets: [] },
  plugins: [
    {
      id: "latestSeason",
      afterDatasetsDraw(plot) {
        const bar = plot.getDatasetMeta(0).data.at(-1);
        const value = plot.data.datasets[0]?.data.at(-1);
        if (!bar || value == null || plot.getActiveElements().length) return;
        const { ctx } = plot;
        ctx.save();
        ctx.font = `600 14px ${styles.getPropertyValue("--site-font")}`;
        ctx.textAlign = "center";
        const text = value.toLocaleString();
        const { width } = ctx.measureText(text);
        const x = Math.min(bar.x, plot.width - width / 2 - 1);
        ctx.fillStyle = color("--page-background");
        ctx.fillRect(x - width / 2 - 2, bar.y - 18, width + 4, 16);
        ctx.fillStyle = color("--heading");
        ctx.fillText(text, x, bar.y - 6);
        ctx.restore();
      },
    },
  ],
  options: {
    responsive: true,
    maintainAspectRatio: false,
    animation: false,
    interaction: { mode: "index", intersect: false },
    layout: { padding: { top: 18 } },
    scales: {
      x: {
        ticks: {
          color: () => color("--muted-ink"),
          maxRotation: 0,
          autoSkip: false,
          callback: seasonTick,
        },
        grid: { display: false },
      },
      y: {
        ticks: {
          color: () => color("--muted-ink"),
          precision: 0,
          maxTicksLimit: 7,
        },
        beginAtZero: true,
        grid: { color: () => color("--line"), drawBorder: false },
      },
    },
  },
});

const { debaters, teams, toty, tournaments, medianStats } = window.statsData;
const coverage = "Before 2025–26, results often omitted non-placing teams.";
const sizes = "Per tournament, for events with a recorded count above zero.";
const measures = {
  debaters: [
    debaters,
    "count",
    `Counts each debater from their first recorded season through their last. ${coverage}`,
  ],
  teams: [
    teams,
    "count",
    `Counts teams with a recorded team result. ${coverage}`,
  ],
  toty: [
    toty,
    "total_points",
    "Total Team of the Year points awarded each season.",
  ],
  tournaments: [
    tournaments,
    "tournament_count",
    "Includes every tournament on record for the season.",
  ],
  median_size: [medianStats, "median_size", sizes],
  median_novices: [medianStats, "median_novices", sizes],
};

function showMeasure() {
  const label = metric.selectedOptions[0].text;
  const [series, field, note] = measures[metric.value];
  const labels = series.map(
    ({ season }) => `${season}–${String(Number(season) + 1).slice(-2)}`,
  );
  // The source returns zero for an empty sample of positive field sizes.
  const values = series.map((item) =>
    series === medianStats && !item[field] ? null : item[field],
  );
  chart.data.labels = labels;
  chart.data.datasets = [
    {
      label,
      data: values,
      backgroundColor: ({ dataIndex }) =>
        color(
          dataIndex === values.length - 1 ? "--section-rule" : "--chart-bar",
        ),
      hoverBackgroundColor: () => color("--heading"),
    },
  ];
  canvas.setAttribute(
    "aria-label",
    `${label} by season. Values in Season data.`,
  );
  canvas.parentElement.hidden = !series.length;
  chart.update();
  document.getElementById("season-note").textContent = series.length
    ? note
    : "No seasons on record.";
  table.closest("details").hidden = !series.length;
  table.tHead.rows[0].cells[1].textContent = label;
  const body = table.tBodies[0];
  body.replaceChildren();
  labels.forEach((season, index) => {
    const row = body.insertRow(0);
    row.insertCell().textContent = season;
    const value = row.insertCell();
    value.textContent = values[index]?.toLocaleString() ?? "No data";
    value.classList.add("text-right");
  });
}
metric.addEventListener("change", showMeasure);
document.addEventListener("standings:themechange", () => chart.update());
showMeasure();
