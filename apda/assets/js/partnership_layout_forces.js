const ALPHA_DECAY = 1 - 0.001 ** (1 / 300);
const VELOCITY_KEPT = 0.35;
const CHARGE = -70;
const REACH = 180;
const SPACING = 28;
const SCHOOL_PULL = 0.035;
const NUDGE = 1e-6;

// Sorts points into square cells, then calls visit(from, to, otherFrom, otherTo)
// for every pair of nearby cells once, including each cell with itself.
function createGrid(count, reach, divisions) {
  let size = reach / divisions;
  const order = new Int32Array(count);
  const cellOf = new Int32Array(count);
  const offsets = [];
  for (let row = 0; row <= divisions; row += 1) {
    for (let column = -divisions; column <= divisions; column += 1) {
      if (row > 0 || column > 0) offsets.push([column, row]);
    }
  }
  let starts = new Int32Array(0);
  let columns = 0;
  let rows = 0;
  const begin = (cell) => starts[cell + 1];
  const end = (cell) => (cell + 1 < columns * rows ? starts[cell + 2] : count);
  return {
    order,
    around(point, visit) {
      const cell = cellOf[point];
      const column = cell % columns;
      const row = (cell - column) / columns;
      for (let r = Math.max(0, row - 1); r <= row + 1 && r < rows; r += 1) {
        const first = r * columns + Math.max(0, column - 1);
        const last = r * columns + Math.min(columns - 1, column + 1);
        visit(begin(first), end(last));
      }
    },
    sort(x, y) {
      let left = Infinity;
      let top = Infinity;
      let right = -Infinity;
      let bottom = -Infinity;
      for (let i = 0; i < count; i += 1) {
        if (x[i] < left) left = x[i];
        if (x[i] > right) right = x[i];
        if (y[i] < top) top = y[i];
        if (y[i] > bottom) bottom = y[i];
      }
      // Larger cells still cover the reach, and keep a sparse layout's grid small.
      size = Math.max(
        reach / divisions,
        Math.sqrt(((right - left) * (bottom - top)) / (8 * count)),
      );
      columns = Math.floor((right - left) / size) + 1;
      rows = Math.floor((bottom - top) / size) + 1;
      const cells = columns * rows;
      if (starts.length < cells + 1) starts = new Int32Array(cells + 1);
      else starts.fill(0, 0, cells + 1);
      for (let i = 0; i < count; i += 1) {
        const cell =
          Math.floor((y[i] - top) / size) * columns +
          Math.floor((x[i] - left) / size);
        cellOf[i] = cell;
        starts[cell + 1] += 1;
      }
      for (let cell = 0; cell < cells; cell += 1)
        starts[cell + 1] += starts[cell];
      for (let i = count - 1; i >= 0; i -= 1) {
        const cell = cellOf[i];
        starts[cell + 1] -= 1;
        order[starts[cell + 1]] = i;
      }
    },
    each(visit) {
      for (let row = 0; row < rows; row += 1) {
        for (let column = 0; column < columns; column += 1) {
          const cell = row * columns + column;
          const from = begin(cell);
          const to = end(cell);
          if (from < to) {
            visit(from, to, from, to);
            for (let k = 0; k < offsets.length; k += 1) {
              const otherColumn = column + offsets[k][0];
              const otherRow = row + offsets[k][1];
              if (
                otherColumn >= 0 &&
                otherColumn < columns &&
                otherRow < rows
              ) {
                const other = otherRow * columns + otherColumn;
                const otherFrom = begin(other);
                const otherTo = end(other);
                if (otherFrom < otherTo) visit(from, to, otherFrom, otherTo);
              }
            }
          }
        }
      }
    },
  };
}

// Moves people for a fixed number of steps: everyone within REACH pushes apart,
// nobody overlaps, partners pull together and schools gather at their centers.
export default function settle(nodes, links, centers, ticks) {
  const count = nodes.length;
  const x = Float64Array.from(nodes, (node) => node.x);
  const y = Float64Array.from(nodes, (node) => node.y);
  const vx = new Float64Array(count);
  const vy = new Float64Array(count);
  const nextX = new Float64Array(count);
  const nextY = new Float64Array(count);
  const sortedX = new Float64Array(count);
  const sortedY = new Float64Array(count);
  const pushX = new Float64Array(count);
  const pushY = new Float64Array(count);
  const index = new Map(nodes.map((node, position) => [node.id, position]));
  const degree = new Int32Array(count);
  const joined = links.map((link) => {
    const source = index.get(link.from);
    const target = index.get(link.to);
    degree[source] += 1;
    degree[target] += 1;
    return {
      source,
      target,
      distance: 70 / Math.sqrt(Math.max(1, link.tournaments)),
      strength: Math.min(0.65, 0.12 + link.tournaments * 0.035),
    };
  });
  const far = createGrid(count, REACH, 3);
  const near = createGrid(count, SPACING, 1);
  let alpha = 1;

  const repel = (from, to, otherFrom, otherTo) => {
    const reach = REACH * REACH;
    const charge = CHARGE * alpha;
    const same = from === otherFrom;
    for (let i = from; i < to; i += 1) {
      const px = sortedX[i];
      const py = sortedY[i];
      let sumX = 0;
      let sumY = 0;
      for (let j = same ? i + 1 : otherFrom; j < otherTo; j += 1) {
        let dx = sortedX[j] - px;
        let dy = sortedY[j] - py;
        if (dx === 0 && dy === 0) {
          dx = Math.cos(j) * NUDGE;
          dy = Math.sin(j) * NUDGE;
        }
        let squared = dx * dx + dy * dy;
        if (squared < reach) {
          if (squared < 1) squared = Math.sqrt(squared);
          const force = charge / squared;
          sumX += dx * force;
          sumY += dy * force;
          pushX[j] -= dx * force;
          pushY[j] -= dy * force;
        }
      }
      pushX[i] += sumX;
      pushY[i] += sumY;
    }
  };
  // Each person in turn is moved off everyone later in the list.
  const separate = () => {
    for (let i = 0; i < count; i += 1) {
      nextX[i] = x[i] + vx[i];
      nextY[i] = y[i] + vy[i];
    }
    near.sort(nextX, nextY);
    for (let a = 0; a < count; a += 1) {
      const px = x[a] + vx[a];
      const py = y[a] + vy[a];
      near.around(a, (from, to) => {
        for (let k = from; k < to; k += 1) {
          const b = near.order[k];
          if (b > a) {
            let dx = px - x[b] - vx[b];
            let dy = py - y[b] - vy[b];
            if (dx === 0 && dy === 0) {
              dx = Math.cos(b) * NUDGE;
              dy = Math.sin(b) * NUDGE;
            }
            const squared = dx * dx + dy * dy;
            if (squared < SPACING * SPACING) {
              const distance = Math.sqrt(squared);
              const half = ((SPACING - distance) / distance) * 0.5;
              vx[a] += dx * half;
              vy[a] += dy * half;
              vx[b] -= dx * half;
              vy[b] -= dy * half;
            }
          }
        }
      });
    }
  };

  for (let tick = 0; tick < ticks; tick += 1) {
    alpha -= alpha * ALPHA_DECAY;
    pushX.fill(0);
    pushY.fill(0);
    far.sort(x, y);
    for (let i = 0; i < count; i += 1) {
      sortedX[i] = x[far.order[i]];
      sortedY[i] = y[far.order[i]];
    }
    far.each(repel);
    for (let i = 0; i < count; i += 1) {
      vx[far.order[i]] += pushX[i];
      vy[far.order[i]] += pushY[i];
    }
    separate();
    separate();
    for (let k = 0; k < joined.length; k += 1) {
      const { source, target, distance, strength } = joined[k];
      const dx = x[target] + vx[target] - x[source] - vx[source] || NUDGE;
      const dy = y[target] + vy[target] - y[source] - vy[source] || NUDGE;
      const length = Math.sqrt(dx * dx + dy * dy);
      const pull = ((length - distance) / length) * alpha * strength;
      const share = degree[source] / (degree[source] + degree[target]);
      vx[target] -= dx * pull * share;
      vy[target] -= dy * pull * share;
      vx[source] += dx * pull * (1 - share);
      vy[source] += dy * pull * (1 - share);
    }
    for (let i = 0; i < count; i += 1) {
      const center = centers.get(nodes[i].school_id);
      vx[i] += (center.x - x[i]) * SCHOOL_PULL * alpha;
      vy[i] += (center.y - y[i]) * SCHOOL_PULL * alpha;
      vx[i] *= VELOCITY_KEPT;
      vy[i] *= VELOCITY_KEPT;
      x[i] += vx[i];
      y[i] += vy[i];
    }
  }
  return nodes.map((node, i) => ({ id: node.id, x: x[i], y: y[i] }));
}
