import "../css/partnership_network.scss";

import {
  attendanceRadius,
  partnershipWidth,
} from "./partnership_network_styles";
import setupSelection from "./partnership_network_selection";
import setupMotion from "./partnership_network_motion";
import setupAxes from "./partnership_network_axes";
import resizeInPlace from "./partnership_network_resize";

async function initPartnershipNetwork() {
  const root = document.getElementById("partnership-network");
  if (!root) return;
  const status = root.querySelector("[data-network-status]");
  const canvas = root.querySelector(".partnership-network-canvas");
  const pause = root.querySelector("[data-network-pause]");
  try {
    const [response, { Network, DataSet }] = await Promise.all([
      fetch(root.dataset.url),
      import("vis-network/standalone/esm/vis-network.js"),
    ]);
    if (!response.ok) throw new Error("Unable to load network");
    const data = await response.json();
    const peopleCount = data.nodes.length.toLocaleString();
    const pairCount = data.edges.length.toLocaleString();
    status.textContent = `${peopleCount} people · ${pairCount} partnerships`;
    if (!data.nodes.length) {
      root.querySelector("[data-network-details]").textContent =
        "No partnerships match these filters. Try a wider season range or fewer filters.";
      canvas.hidden = true;
      return;
    }
    const schools = [...new Set(data.nodes.map((node) => node.school_id))].sort(
      (a, b) => a - b,
    );
    const colors = new Map(
      schools.map((school, index) => [
        school,
        `hsl(${(index * 137.508) % 360}, 66%, 44%)`,
      ]),
    );
    const maximumAttendance = Math.max(
      1,
      ...data.nodes.map((node) => node.tournaments),
    );
    const maximumPartnerships = Math.max(
      1,
      ...data.edges.map((edge) => edge.tournaments),
    );
    const radii = new Map(
      data.nodes.map((node) => [
        node.id,
        attendanceRadius(node.tournaments, maximumAttendance),
      ]),
    );
    const getTheme = () => {
      const styles = window.getComputedStyle(canvas);
      return {
        label: styles.getPropertyValue("--network-label").trim(),
        outline: styles.getPropertyValue("--network-outline").trim(),
        edge: styles.getPropertyValue("--network-edge").trim(),
        strongEdge: styles.getPropertyValue("--network-strong-edge").trim(),
      };
    };
    let theme = getTheme();
    const edgeColor = (edge) => {
      const opacity = 0.2 + Math.min(4, edge.tournaments) * 0.16;
      return edge.tournaments >= 5
        ? theme.strongEdge
        : `rgba(${theme.edge}, ${opacity})`;
    };
    const nodes = new DataSet(
      data.nodes.map((node) => ({
        id: node.id,
        label: node.label,
        color: {
          background: colors.get(node.school_id),
          border: theme.outline,
        },
      })),
    );
    const edges = new DataSet(
      data.edges.map((edge, index) => ({
        id: index,
        from: edge.from,
        to: edge.to,
        color: { color: edgeColor(edge), inherit: false },
        width: partnershipWidth(edge.tournaments, maximumPartnerships),
      })),
    );
    const network = new Network(
      canvas,
      { nodes, edges },
      {
        nodes: {
          shape: "dot",
          size: 4,
          borderWidth: 1.2,
          font: {
            size: 12,
            color: theme.label,
            strokeWidth: 1.4,
            strokeColor: theme.outline,
          },
        },
        edges: { smooth: false, selectionWidth: 2 },
        layout: { improvedLayout: false },
        physics: false,
        interaction: {
          hover: true,
          hoverConnectedEdges: false,
          selectConnectedEdges: false,
          hideEdgesOnDrag: true,
          keyboard: { enabled: true, bindToWindow: false },
        },
      },
    );
    const labels = root.querySelector("[data-network-labels]");
    let selectionState = null;
    let motion = null;
    let axes = null;
    let freePositions = null;
    let worker = null;
    const getSizes = () => {
      const scale = Math.max(0.02, network.getScale());
      return {
        font: { size: 12 / scale, strokeWidth: 1.4 / scale },
        edge: { selectionWidth: 1 / scale, hoverWidth: 0.6 / scale },
        nodeSize: (id) => radii.get(id) / scale,
        edgeWidth: (edge) =>
          Math.max(
            partnershipWidth(edge.tournaments, maximumPartnerships),
            selectionState?.isPathEdge(edge) ? 3.5 : 0,
          ) / scale,
      };
    };
    const refreshSizes = () => {
      const sizes = getSizes();
      network.setOptions({
        nodes: { borderWidth: 0.7, font: sizes.font },
        edges: sizes.edge,
      });
      nodes.update(
        data.nodes.map((node) => ({
          id: node.id,
          size: sizes.nodeSize(node.id),
          label:
            labels.checked &&
            (!selectionState?.visibleNames ||
              selectionState.visibleNames.has(node.id))
              ? node.label
              : "",
        })),
      );
      edges.update(
        data.edges.map((edge, index) => {
          const highlighted = selectionState?.isPathEdge(edge);
          let color = edgeColor(edge);
          if (selectionState?.pathEdges) color = `rgba(${theme.edge}, 0.15)`;
          if (highlighted) color = "#e86b16";
          return {
            id: index,
            width: sizes.edgeWidth(edge),
            color: { color, highlight: color, hover: color, inherit: false },
          };
        }),
      );
    };
    // Zooming changes sizes but never colors or labels.
    const resize = () => {
      if (!resizeInPlace(network, data, getSizes())) refreshSizes();
    };
    root
      .querySelector("[data-network-zoom-in]")
      .addEventListener("click", () => {
        network.moveTo({ scale: network.getScale() * 1.5 });
        resize();
      });
    root
      .querySelector("[data-network-zoom-out]")
      .addEventListener("click", () => {
        network.moveTo({ scale: network.getScale() / 1.5 });
        resize();
      });
    const fit = (overridePositions = null) => {
      const base =
        overridePositions ||
        (motion?.getPositions().length
          ? motion.getPositions()
          : Object.values(network.getPositions()));
      const positions = [...base, ...(axes?.extent() || [])];
      const gutters = axes?.gutters() || { left: 0, right: 0, bottom: 0 };
      const left = Math.min(...positions.map((point) => point.x));
      const right = Math.max(...positions.map((point) => point.x));
      const top = Math.min(...positions.map((point) => point.y));
      const bottom = Math.max(...positions.map((point) => point.y));
      const scale =
        Math.min(
          (canvas.clientWidth - gutters.left - gutters.right) /
            (right - left + 80),
          (canvas.clientHeight - gutters.bottom) / (bottom - top + 80),
        ) * 0.9;
      network.moveTo({
        position: {
          x: (left + right) / 2 - (gutters.left - gutters.right) / (2 * scale),
          y: (top + bottom) / 2 + gutters.bottom / (2 * scale),
        },
        scale,
        animation: false,
      });
      resize();
    };
    axes = setupAxes(
      network,
      data,
      () => theme,
      () => {
        if (!freePositions || worker !== null) return;
        motion.suspend();
        axes.setBase(freePositions);
        const positions = axes.project(freePositions);
        nodes.update(positions);
        fit(positions);
        motion.start(positions, axes.constraints());
        pause.textContent = "Rearrange";
        pause.disabled = false;
        status.textContent = `${peopleCount} people · ${pairCount} partnerships`;
      },
    );
    document.addEventListener("standings:themechange", () => {
      theme = getTheme();
      network.setOptions({
        nodes: { font: { color: theme.label, strokeColor: theme.outline } },
      });
      nodes.update(
        data.nodes.map((node) => ({
          id: node.id,
          color: {
            background: colors.get(node.school_id),
            border: theme.outline,
          },
        })),
      );
      refreshSizes();
    });
    network.on("zoom", resize);
    selectionState = setupSelection(root, network, data, refreshSizes, radii);
    motion = setupMotion(root, network, nodes, resize);
    root
      .querySelector("[data-network-fit]")
      .addEventListener("click", () => fit());
    labels.addEventListener("change", refreshSizes);
    let interrupted = false;
    let seed = 0;
    const arrange = () => {
      motion.suspend();
      pause.disabled = true;
      status.textContent = "Arranging connections…";
      worker = new Worker(
        new URL("./partnership_layout_worker.js", import.meta.url),
      );
      worker.onmessage = ({ data: { frames: rawFrames } }) => {
        worker.terminate();
        worker = null;
        freePositions = rawFrames[rawFrames.length - 1];
        axes.setBase(freePositions);
        const finalPositions = axes.project(freePositions);
        nodes.update(finalPositions);
        fit(finalPositions);
        refreshSizes();
        motion.start(finalPositions, axes.constraints());
        status.textContent = `${peopleCount} people · ${pairCount} partnerships`;
        pause.disabled = false;
      };
      worker.onerror = () => {
        worker.terminate();
        worker = null;
        status.textContent =
          "Could not arrange the network. Reload to try again.";
      };
      worker.postMessage({ ...data, seed });
      seed += 0.2;
    };
    pause.addEventListener("click", arrange);
    window.addEventListener("pagehide", () => {
      interrupted = worker !== null;
      if (worker) worker.terminate();
      worker = null;
    });
    window.addEventListener("pageshow", (event) => {
      if (event.persisted && interrupted) {
        interrupted = false;
        arrange();
      }
    });
    arrange();
  } catch {
    status.textContent = "Could not load the network. Reload to try again.";
    canvas.hidden = true;
  }
}

export default initPartnershipNetwork;
