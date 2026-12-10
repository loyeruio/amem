import { forceSimulation, forceLink, forceManyBody, forceX, forceY, forceZ, forceCollide } from "d3-force-3d";

self.onmessage = ({ data: { positions, nodeSizes, layers, endpoints, kinds } }) => {
  const nodes = Array.from(nodeSizes, (size, index) => ({
    x: positions[index * 3], y: positions[index * 3 + 1], z: positions[index * 3 + 2],
    size, wiki: layers[index] === 1,
  }));
  const links = Array.from(kinds, (kind, index) => ({
    source: endpoints[index * 2], target: endpoints[index * 2 + 1], kind,
  }));
  const simulation = forceSimulation(nodes, 3).stop()
    .alphaDecay(.032).velocityDecay(.28)
    .force("charge", forceManyBody().strength(-180).distanceMax(380))
    .force("link", forceLink(links).distance(({ kind }) => [58, 50, 74, 78, 62, 62][kind])
      .strength(({ kind }) => kind === 5 ? .1 : kind === 0 ? .4 : .28))
    .force("toward-x", forceX(0).strength(.055))
    .force("toward-y", forceY((node) => node.wiki ? 44 : -8).strength(.055))
    .force("toward-z", forceZ(0).strength(.055))
    .force("separation", forceCollide((node) => node.size + 1.8).strength(.45));
  const steps = nodes.length > 6000 ? 16 : 24;
  for (let index = 0; index < steps; index += 1) {
    simulation.tick();
    if ((index + 1) % 4 === 0 && index + 1 < steps) self.postMessage({ progress: (index + 1) / steps });
  }
  nodes.forEach(({ x, y, z }, index) => {
    positions[index * 3] = x;
    positions[index * 3 + 1] = y;
    positions[index * 3 + 2] = z;
  });
  self.postMessage({ positions }, [positions.buffer]);
};
