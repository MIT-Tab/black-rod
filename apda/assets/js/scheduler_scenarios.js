// Finds the best scenario in a range without solving each one from scratch.
// Scenarios are visited as a tree: those that agree on some weekends share the
// matching for them, and each further slot is added with one repair.

function largest(slots) {
  let most = 0;
  slots.forEach((weights) =>
    weights.forEach((weight) => {
      if (weight !== -Infinity) most = Math.max(most, Math.abs(weight));
    }),
  );
  return most;
}

// A slot is an array with one weight per school, or -Infinity where that
// school cannot host. `flexible` holds [slots for one tournament, slots for
// two] for each flexible weekend, starting with the scenario's lowest bit.
// Returns null if the weights are too large to add up exactly.
export default function createScenarioSearch(schoolCount, fixed, flexible) {
  const slotCount =
    fixed.length + flexible.reduce((sum, [, two]) => sum + two.length, 0);
  // Filling one more slot outweighs every difference between weights, so the
  // best matching fills as many slots as it can.
  const fill =
    2 *
      Math.min(schoolCount, slotCount) *
      largest(fixed.concat(...flexible.flat())) +
    1;
  if (!(fill * (slotCount + 1) * 4 <= Number.MAX_SAFE_INTEGER)) return null;

  // Two extra columns: where each search starts, and leaving a slot empty.
  const start = schoolCount;
  const empty = schoolCount + 1;
  const levels = Array.from({ length: flexible.length + 1 }, () => ({
    rows: 0,
    slotPrice: new Float64Array(slotCount),
    schoolPrice: new Float64Array(schoolCount + 2),
    slotOf: new Int32Array(schoolCount + 2).fill(-1),
  }));
  const slots = new Array(slotCount);
  const distance = new Float64Array(schoolCount + 2);
  const previous = new Int32Array(schoolCount + 2);
  const used = new Uint8Array(schoolCount + 2);
  const path = new Int32Array(schoolCount + 2);

  // One step of the Hungarian algorithm: a shortest path makes room for the slot.
  const add = (level, weights) => {
    const { slotPrice, schoolPrice, slotOf } = level;
    slots[level.rows] = weights;
    slotPrice[level.rows] = 0;
    slotOf[start] = level.rows;
    level.rows += 1; // eslint-disable-line no-param-reassign
    distance.fill(Infinity);
    used.fill(0);
    let column = start;
    let length = 0;
    do {
      used[column] = 1;
      path[length] = column;
      length += 1;
      const slot = slotOf[column];
      const options = slots[slot];
      const base = fill + slotPrice[slot];
      let nearest = -slotPrice[slot];
      if (nearest < distance[empty]) {
        distance[empty] = nearest;
        previous[empty] = column;
      }
      nearest = distance[empty];
      let next = empty;
      for (let school = 0; school < schoolCount; school += 1) {
        if (!used[school]) {
          const cost = -options[school] - base - schoolPrice[school];
          if (cost < distance[school]) {
            distance[school] = cost;
            previous[school] = column;
          }
          if (distance[school] < nearest) {
            nearest = distance[school];
            next = school;
          }
        }
      }
      for (let k = 0; k < length; k += 1) {
        slotPrice[slotOf[path[k]]] += nearest;
        schoolPrice[path[k]] -= nearest;
      }
      for (let school = 0; school < schoolCount; school += 1) {
        if (!used[school]) distance[school] -= nearest;
      }
      distance[empty] -= nearest;
      column = next;
    } while (column !== empty && slotOf[column] !== -1);
    while (column !== start) {
      const from = previous[column];
      slotOf[column] = slotOf[from];
      column = from;
    }
    slotOf[empty] = -1;
    schoolPrice[start] = 0;
  };

  const total = ({ slotOf }) => {
    let sum = 0;
    let filled = 0;
    for (let school = 0; school < schoolCount; school += 1) {
      if (slotOf[school] !== -1) {
        sum += slots[slotOf[school]][school];
        filled += 1;
      }
    }
    return filled > 0 ? sum : null;
  };

  fixed.forEach((weights) => add(levels[0], weights));

  // The first scenario from `from` up to `to` with the highest total. A
  // scenario where no school can host anywhere counts as the best.
  return (from, to) => {
    let best = null;
    const visit = (depth, first) => {
      const bit = flexible.length - depth;
      const size = 2 ** bit;
      if (first >= to || first + size <= from) return;
      const level = levels[depth];
      if (bit === 0) {
        const sum = total(level) ?? Infinity;
        if (!best || sum > best.total) best = { seed: first, total: sum };
        return;
      }
      const child = levels[depth + 1];
      flexible[bit - 1].forEach((weekend, two) => {
        child.rows = level.rows;
        child.slotPrice.set(level.slotPrice);
        child.schoolPrice.set(level.schoolPrice);
        child.slotOf.set(level.slotOf);
        weekend.forEach((weights) => add(child, weights));
        visit(depth + 1, first + (two * size) / 2);
      });
    };
    visit(0, 0);
    return best;
  };
}
