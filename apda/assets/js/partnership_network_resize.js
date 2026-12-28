const isNumber = (value) => typeof value === "number";

// vis-network has no public way to resize items without parsing every option
// again, which takes most of a zoom frame. This writes the few numbers it draws
// from. Returns false without changing anything if vis-network no longer keeps
// them here, so the caller can use the public calls instead.
export default function resizeInPlace(network, data, sizes) {
  const { nodes, edges } = network.body ?? {};
  const nodeFont = network.nodesHandler?.options?.font;
  const edgeDefaults = network.edgesHandler?.options;
  const node = nodes?.[data.nodes[0].id];
  if (
    !isNumber(nodeFont?.size) ||
    !isNumber(edgeDefaults?.selectionWidth) ||
    !isNumber(node?.options?.size) ||
    !isNumber(node.labelModule?.fontOptions?.size) ||
    typeof node.labelModule.labelDirty !== "boolean" ||
    typeof node.needsRefresh !== "function" ||
    (data.edges.length && !isNumber(edges?.[0]?.options?.width))
  )
    return false;

  Object.assign(nodeFont, sizes.font);
  Object.assign(edgeDefaults, sizes.edge);
  data.nodes.forEach(({ id }) => {
    const { options, labelModule } = nodes[id];
    options.size = sizes.nodeSize(id);
    Object.assign(labelModule.fontOptions, sizes.font);
    // A hidden label must keep its last measured width. Without it, vis-network
    // skips the name when it comes back if the circle is just outside the view.
    if (options.label !== undefined) labelModule.labelDirty = true;
    nodes[id].needsRefresh();
  });
  data.edges.forEach((edge, index) => {
    edges[index].options.width = sizes.edgeWidth(edge);
  });
  return true;
}
