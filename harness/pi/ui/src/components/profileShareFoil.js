// Keep the renderer deterministic so the same draw survives refresh and export.
function seededRandom(seed) {
  let [a, b, c, d] = seed.match(/.{8}/g).map((part) => Number.parseInt(part, 16) | 0);
  return () => {
    const next = (a + b + d) | 0;
    d = (d + 1) | 0;
    a = b ^ (b >>> 9);
    b = (c + (c << 3)) | 0;
    c = (((c << 21) | (c >>> 11)) + next) | 0;
    return (next >>> 0) / 4294967296;
  };
}

const between = (random, low, high) => low + (high - low) * random();

const engravers = [
  (path, n, width, flow) => {
    const radius = 25 + n * width;
    path.moveTo(720 + radius, 18);
    path.ellipse(720, 18, radius, radius * flow, 0, 0, Math.PI * 2);
    path.moveTo(-20 + radius, 905);
    path.ellipse(-20, 905, radius, radius / flow, 0, 0, Math.PI * 2);
  },
  (path, n, width, flow) => {
    path.moveTo(110 + n * width, -20);
    path.bezierCurveTo(680 - flow * 220, 150, 460 * flow, 490 + n * width, 750, 320 + n * width);
    path.moveTo(-30, 420 + n * width);
    path.bezierCurveTo(flow * 255, 430, 312, 690 + n * width, 350 + n * width, 935);
  },
  (path, n, width, flow) => {
    path.moveTo(235 + n * width, -40);
    path.lineTo(375 + flow * n * width, 110 + n * width);
    path.lineTo(745, 41 + n * width * 1.22);
    path.moveTo(-40, 490 + n * width);
    path.lineTo(130 + n * width, 716 - n * width * .35);
    path.lineTo(74 + n * width * flow, 935);
  },
  (path, n, width, flow) => {
    path.moveTo(-40, n * width - 90);
    path.lineTo(760, n * width + 470 * flow);
    path.moveTo(760, n * width + 550);
    path.lineTo(-40, n * width + 850 * flow);
  },
  (path, n, width, flow) => {
    const radius = 42 + n * width;
    const waves = 3 + Math.round(flow * 3);
    for (let point = 0; point <= 84; point += 1) {
      const angle = point / 84 * Math.PI * 2;
      const r = radius * (1 + .14 * Math.sin(waves * angle + n * .22));
      const x = 674 + Math.cos(angle) * r;
      const y = 116 + Math.sin(angle) * r;
      if (point === 0) path.moveTo(x, y);
      else path.lineTo(x, y);
    }
  },
];

function engrave(random, draw, count) {
  const path = new Path2D();
  const spacing = between(random, 7, 17);
  const flow = between(random, .55, 1.5);
  for (let index = 0; index < count; index += 1) draw(path, index, spacing, flow);
  return path;
}

export function foilFromSeed(seed) {
  if (!seed) return null;
  const random = seededRandom(seed);
  const hue = between(random, 0, 360);
  const secondary = hue + between(random, 32, 226);
  const dark = random() < .31;
  const saturation = between(random, 28, 63);
  const primary = Math.floor(random() * engravers.length);
  const secondaryPattern = (primary + 1 + Math.floor(random() * (engravers.length - 1))) % engravers.length;
  const engraving = engrave(random, engravers[primary], Math.round(between(random, 17, 29)));
  const underlay = engrave(random, engravers[secondaryPattern], Math.round(between(random, 10, 18)));
  const grain = new Path2D();
  for (let row = 0; row < 150; row += 1) {
    const y = 34 + row * 5.65;
    grain.moveTo(between(random, 18, 99), y);
    grain.lineTo(between(random, 620, 702), y + between(random, -1.7, 1.7));
  }
  const flecks = new Path2D();
  for (let index = 0; index < 94; index += 1) {
    const x = index % 2 ? between(random, 44, 208) : between(random, 489, 682);
    const y = index % 2 ? between(random, 686, 861) : between(random, 36, 251);
    const size = between(random, .35, 1.65);
    flecks.moveTo(x + size, y);
    flecks.arc(x, y, size, 0, Math.PI * 2);
  }
  return {
    seed, dark, hue, secondary, saturation,
    base: `hsl(${hue} ${saturation * .6}% ${dark ? 12 : 91}%)`,
    angle: between(random, -180, 180),
    offset: between(random, -108, 108),
    rise: between(random, -100, 100),
    split: between(random, .39, .59),
    beam: between(random, .035, .1),
    metal: between(random, 4, 8),
    radius: between(random, 17, 31),
    engraving, underlay, grain, flecks,
  };
}

export function paintFoil(ctx, width, height, { pitch, yaw }, finish) {
  const side = yaw * 14;
  const rise = -pitch * 14;
  const hueShift = yaw * 2.4 - pitch * 1.8;
  const hue = finish.hue + hueShift;
  const secondary = finish.secondary + hueShift;
  const angle = finish.angle * Math.PI / 180;
  const dx = Math.cos(angle) * 440;
  const dy = Math.sin(angle) * 440;
  const cx = width / 2 + side + finish.offset;
  const cy = height / 2 + rise + finish.rise;

  const field = ctx.createRadialGradient(cx, cy, 0, cx, cy, height * .82);
  field.addColorStop(0, `hsl(${hue} ${finish.saturation}% ${finish.dark ? 23 : 94}%)`);
  field.addColorStop(1, `hsl(${secondary} ${finish.saturation * .65}% ${finish.dark ? 8 : 81}%)`);
  ctx.fillStyle = field;
  ctx.fillRect(0, 0, width, height);

  const sheen = ctx.createLinearGradient(cx - dx, cy - dy, cx + dx, cy + dy);
  const { split, beam } = finish;
  sheen.addColorStop(0, "transparent");
  sheen.addColorStop(split - beam * 2.5, "transparent");
  sheen.addColorStop(split - beam, `hsl(${secondary} 58% ${finish.dark ? 55 : 75}% / .47)`);
  sheen.addColorStop(split, finish.dark ? "rgba(247,247,255,.27)" : "rgba(255,255,250,.89)");
  sheen.addColorStop(split + beam, `hsl(${hue} 61% ${finish.dark ? 56 : 76}% / .43)`);
  sheen.addColorStop(split + beam * 2.5, "transparent");
  sheen.addColorStop(1, "transparent");
  ctx.fillStyle = sheen;
  ctx.fillRect(0, 0, width, height);

  ctx.save();
  ctx.beginPath();
  ctx.roundRect(19, 19, width - 38, height - 38, finish.radius);
  ctx.clip();
  ctx.lineWidth = .56;
  ctx.strokeStyle = finish.dark ? "rgba(218,231,255,.10)" : "rgba(42,46,81,.064)";
  ctx.stroke(finish.grain);
  ctx.lineWidth = .8;
  ctx.strokeStyle = `hsl(${secondary} 42% ${finish.dark ? 77 : 36}% / .23)`;
  ctx.stroke(finish.underlay);
  ctx.strokeStyle = `hsl(${hue} 46% ${finish.dark ? 84 : 35}% / .27)`;
  ctx.stroke(finish.engraving);
  ctx.translate(0, 1.15);
  ctx.strokeStyle = finish.dark ? "rgba(5,7,13,.35)" : "rgba(255,255,255,.57)";
  ctx.stroke(finish.engraving);
  ctx.fillStyle = `hsl(${secondary} 55% ${finish.dark ? 84 : 38}% / .35)`;
  ctx.fill(finish.flecks);
  ctx.restore();

  const metal = ctx.createLinearGradient(cx - dx, cy - dy, cx + dx, cy + dy);
  metal.addColorStop(0, `hsl(${secondary} 27% 62%)`);
  metal.addColorStop(.24, `hsl(${hue} 65% 82%)`);
  metal.addColorStop(.37, `hsl(${hue} 30% 52%)`);
  metal.addColorStop(.52, "rgba(255,253,248,.87)");
  metal.addColorStop(.71, `hsl(${secondary} 50% 71%)`);
  metal.addColorStop(1, `hsl(${hue} 24% 55%)`);
  ctx.save();
  ctx.beginPath();
  ctx.roundRect(13, 13, width - 26, height - 26, finish.radius);
  ctx.lineWidth = finish.metal;
  ctx.strokeStyle = metal;
  ctx.stroke();
  ctx.restore();
}
