export default function setupMotion(root, network, nodes, onDragEnd) {
  const button = root.querySelector("[data-network-motion]");
  let anchors = [];
  let handle = null;
  let dragging = false;
  let locked = { x: false, y: false };
  let active = false;
  let lastDraw = 0;

  function cancel() {
    if (handle !== null) window.cancelAnimationFrame(handle);
    handle = null;
  }

  function tick(time) {
    const interval = anchors.length > 2000 ? 100 : 33;
    if (!dragging && time - lastDraw >= interval) {
      const scale = Math.max(0.02, network.getScale());
      nodes.update(
        anchors.map((node) => ({
          id: node.id,
          x:
            node.x +
            (locked.x
              ? 0
              : (Math.sin(time / 1400 + node.id * 1.7) * 2.2) / scale),
          y:
            node.y +
            (locked.y
              ? 0
              : (Math.cos(time / 1700 + node.id * 2.3) * 2.2) / scale),
        })),
      );
      lastDraw = time;
    }
    handle = window.requestAnimationFrame(tick);
  }

  function schedule() {
    cancel();
    const fixed = locked.x && locked.y;
    const reduced = window.matchMedia(
      "(prefers-reduced-motion: reduce)",
    ).matches;
    if (active && anchors.length && !fixed && !reduced)
      handle = window.requestAnimationFrame(tick);
    button.hidden = fixed || reduced;
    button.disabled = fixed || reduced;
    button.textContent = active ? "Pause motion" : "Enable motion";
    button.title = "";
  }

  button.addEventListener("click", () => {
    active = !active;
    schedule();
  });
  network.on("dragStart", () => {
    dragging = true;
  });
  network.on("dragEnd", (event) => {
    if (event.nodes.length) {
      const positions = network.getPositions(event.nodes);
      anchors = anchors.map((node) =>
        positions[node.id]
          ? {
              id: node.id,
              x: locked.x ? node.x : positions[node.id].x,
              y: locked.y ? node.y : positions[node.id].y,
            }
          : node,
      );
    }
    if (locked.x || locked.y) {
      const dragged = new Set(event.nodes);
      nodes.update(anchors.filter((node) => dragged.has(node.id)));
    }
    dragging = false;
    onDragEnd();
  });
  window.addEventListener("pagehide", cancel);
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) {
      dragging = false;
      schedule();
    }
  });
  return {
    getPositions: () => anchors,
    suspend: () => {
      cancel();
      button.disabled = true;
    },
    start: (positions, constraints = { x: false, y: false }) => {
      anchors = positions;
      locked = constraints;
      button.disabled = false;
      schedule();
    },
  };
}
