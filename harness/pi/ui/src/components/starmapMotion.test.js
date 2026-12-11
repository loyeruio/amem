import test from "node:test";
import assert from "node:assert/strict";
import {
  buildIsolatedOrbit,
  computeConstellationCore,
  evaluateOrbit,
  pullWeight,
  resistStarPull,
  starReleasePoint,
} from "./starmapMotion.js";

test("resistStarPull applies smooth bounded tanh harp tension and starReleasePoint returns home", () => {
  const home = [0, 0, 0];
  const range = 128;
  const near = resistStarPull([40, 0, 0], home, range);
  const far = resistStarPull([400, 0, 0], home, range);
  assert.ok(near[0] > 35 && near[0] < 40, `expected smooth yield near home, got ${near[0]}`);
  assert.ok(far[0] > 120 && far[0] < range, `expected bounded tanh pull < ${range}, got ${far[0]}`);

  const released = starReleasePoint(far, home, range, [4, 0, 0]);
  assert.deepEqual(released, home);
  assert.ok(pullWeight(1) >= 0.35);
});

test("buildIsolatedOrbit guarantees continuity at t0 and produces true swoop-and-return radius variation", () => {
  const nodes = new Map([
    ["c1", { id: "c1", x: 10, y: 0, z: 0 }],
    ["c2", { id: "c2", x: -10, y: 20, z: 0 }],
    ["iso", { id: "iso", x: 165, y: 42, z: -88 }],
  ]);
  const adjacent = new Map([
    ["c1", new Map()],
    ["c2", new Map()],
  ]);
  const core = computeConstellationCore(nodes, adjacent);
  const iso = nodes.get("iso");
  const t0 = 12.75;
  const orbit = buildIsolatedOrbit(iso, core, t0, [0, 2.5, 1.5]);
  const startPos = evaluateOrbit(orbit, t0);

  const err = Math.hypot(startPos[0] - iso.x, startPos[1] - iso.y, startPos[2] - iso.z);
  assert.ok(err < 1e-4, `expected continuous start position error < 1e-4, got ${err}`);

  const period = (2 * Math.PI) / orbit.speed;
  let minR = Infinity;
  let maxR = 0;
  for (let i = 0; i < 64; i += 1) {
    const p = evaluateOrbit(orbit, t0 + (period * i) / 64);
    const r = Math.hypot(p[0] - orbit.focus[0], p[1] - orbit.focus[1], p[2] - orbit.focus[2]);
    minR = Math.min(minR, r);
    maxR = Math.max(maxR, r);
  }
  assert.ok(maxR / minR >= 1.5, `expected eccentric swoop-and-return ratio >= 1.5, got ${maxR / minR}`);
});
