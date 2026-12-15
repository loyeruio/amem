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

const TAU = Math.PI * 2;
const cache = new WeakMap();

// A continuous fret and ruyi clouds, or a rose window and fan-shaped tracery.
// Engrave the margins more deeply than the text field on both sides of the card.
function engrave(random, cloud) {
  const path = new Path2D();
  const petals = 8 + 2 * Math.floor(random() * 4);
  const repeat = cloud ? 2 : 3;
  for (let corner = 0; corner < 2; corner++) {
    const motif = new Path2D();
    if (cloud) {
      for (let k = 0; k < 8; k++) {
        const x = k * 28 + 440;
        motif.moveTo(x, 41);
        for (const [dx, dy] of [[0,16],[21,16],[21,5],[7,5],[7,11],[15,11]])
          motif.lineTo(x + dx, 41 + dy);
        motif.moveTo(x + 21, 41);
        motif.lineTo(x + 28, 41);
      }
      for (let i = 0; i < repeat; i++) {
        const wisp = new Path2D();
        for (let k = 0; k < 6; k++) {
          const d = k * 4.4;
          wisp.moveTo(-202 - d, 34 + d);
          wisp.bezierCurveTo(-126, 42 + d, -120 - d, -10 - d, -64 - d, -9 - d);
          wisp.bezierCurveTo(-52 - d, -88 - d, 41 + d, -88 - d, 51 + d, -16 - d);
          wisp.bezierCurveTo(135 + d, -35 - d, 147 + d, 61 + d, 76, 46 + d);
          wisp.bezierCurveTo(21, 36 + d, 15 - d, 73 + d, -49 - d, 81 + d);
        }
        for (const [cx, cy, r] of [[-7,-15,49],[85,14,28],[-77,15,23]]) {
          for (let j = 0; j < 160; j++) {
            const a = TAU * j / 58, radius = r * (1 - j / 160);
            const x = cx + radius * Math.cos(a), y = cy + radius * .83 * Math.sin(a);
            if (j === 0) wisp.moveTo(x,y); else wisp.lineTo(x,y);
          }
        }
        motif.addPath(wisp, new DOMMatrix().translate(582 - i * 108, 155 + i * 78)
          .scale(i ? .45 : .87));
      }
    } else {
      for (let i = 0; i < petals; i++) {
        const petal = new Path2D();
        for (let k = 0; k < repeat; k++) {
          const r = 121 - 8 * k, w = 134 / petals * (2.35 - k * .32);
          petal.moveTo(0, -18);
          petal.bezierCurveTo(w, -62, w, -98, 0, -r);
          petal.bezierCurveTo(-w, -98, -w, -62, 0, -18);
          petal.moveTo(0, -133 - k * 4);
          petal.lineTo(0, -212 + k * 14);
        }
        motif.addPath(petal, new DOMMatrix().translate(589, 121).rotate(360 * i / petals));
      }
      for (const r of [10,14,20,126,131,136,157,160,190,194]) {
        motif.moveTo(589 + r, 121);
        motif.arc(589, 121, r, 0, TAU);
      }
    }
    path.addPath(motif, corner ? new DOMMatrix().translate(720,900).rotate(180) : new DOMMatrix());
  }
  return path;
}

function weave(random) {
  const path = new Path2D();
  const phase = between(random, 0, TAU);
  const frequency = between(random, 1.0, 2.9);
  const reach = between(random, 125, 250);
  const slant = between(random, -.64, .75);
  for (let ribbon = 0; ribbon < 30; ribbon += 1) {
    for (let step = 0; step <= 135; step += 1) {
      const t = step / 135;
      const x = -18 + t * 756;
      const y = 155 + slant * (x - 360) + ribbon * 19 +
        Math.sin(t * TAU * frequency + phase + ribbon * .106) * reach;
      if (step === 0) path.moveTo(x, y);
      else path.lineTo(x, y);
    }
  }
  return path;
}

function engravingLayers(finish) {
  if (cache.has(finish)) return cache.get(finish);
  const canvas = () => Object.assign(document.createElement("canvas"), { width: 720, height: 900 });
  const base = canvas();
  const mask = canvas();
  const reflection = canvas();
  const ctx = base.getContext("2d");
  const cut = mask.getContext("2d");
  for (const layer of [ctx, cut]) {
    layer.beginPath();
    layer.roundRect(21, 21, 678, 858, finish.radius);
    layer.clip();
  }

  ctx.lineWidth = .64;
  ctx.strokeStyle = finish.dark ? "rgba(218,231,255,.10)" : "rgba(42,46,81,.065)";
  ctx.stroke(finish.grain);
  ctx.lineWidth = .68;
  ctx.strokeStyle = `hsl(${finish.secondary} 33% ${finish.dark ? 71 : 35}% / .14)`;
  ctx.stroke(finish.underlay);
  ctx.lineWidth = 1.15;
  ctx.strokeStyle = `hsl(${finish.hue} 44% ${finish.dark ? 76 : 28}% / .48)`;
  ctx.stroke(finish.engraving);
  ctx.translate(0, 1.2);
  ctx.strokeStyle = finish.dark ? "rgba(3,5,10,.58)" : "rgba(255,255,255,.73)";
  ctx.stroke(finish.engraving);
  ctx.fillStyle = `hsl(${finish.secondary} 52% ${finish.dark ? 86 : 35}% / .35)`;
  ctx.fill(finish.flecks);
  cut.lineWidth = 1.28;
  cut.strokeStyle = "#fff";
  cut.stroke(finish.engraving);
  cut.lineWidth = .84;
  cut.stroke(finish.underlay);
  cut.fillStyle = "#fff";
  cut.fill(finish.flecks);

  const result = { base, mask, reflection, brush: reflection.getContext("2d"), url: null };
  cache.set(finish, result);
  return result;
}

export function foilReflectionMask(finish) {
  const layers = engravingLayers(finish);
  if (!layers.url) layers.url = `url("${layers.mask.toDataURL()}")`;
  return layers.url;
}

export function foilFromSeed(seed, agent = "") {
  if (!seed) return null;
  let hash = 2166136261;
  for (const character of agent) hash = Math.imul(hash ^ character.codePointAt(0), 16777619);
  const variant = ((Number.parseInt(seed.slice(24), 16) ^ hash) >>> 0).toString(16).padStart(8, "0");
  const random = seededRandom(seed.slice(0, 24) + variant);
  const hue = between(random, 0, 360);
  const secondary = hue + between(random, 32, 226);
  const dark = random() < .31;
  const saturation = between(random, 28, 63);
  const engraving = engrave(random, random() < .5);
  const underlay = weave(random);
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
    seed, id: (seed.slice(0, 6) + '·' + variant.slice(0, 6)).toUpperCase(), dark, hue, secondary, saturation,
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
  sheen.addColorStop(split, finish.dark ? "rgba(247,247,255,.20)" : "rgba(255,255,250,.61)");
  sheen.addColorStop(split + beam, `hsl(${hue} 61% ${finish.dark ? 56 : 76}% / .43)`);
  sheen.addColorStop(split + beam * 2.5, "transparent");
  sheen.addColorStop(1, "transparent");
  ctx.fillStyle = sheen;
  ctx.fillRect(0, 0, width, height);

  const { base, mask, reflection, brush } = engravingLayers(finish);
  ctx.drawImage(base, 0, 0, width, height);
  const glint = brush.createLinearGradient(cx - dx, cy - dy, cx + dx, cy + dy);
  glint.addColorStop(split - beam * 1.8, "transparent");
  glint.addColorStop(split - beam * .62, `hsl(${secondary} 62% 82% / .55)`);
  glint.addColorStop(split, "rgba(255,254,243,.94)");
  glint.addColorStop(split + beam * .65, `hsl(${hue} 67% 85% / .64)`);
  glint.addColorStop(split + beam * 1.8, "transparent");
  brush.globalCompositeOperation = "copy";
  brush.drawImage(mask, 0, 0);
  brush.globalCompositeOperation = "source-in";
  brush.fillStyle = glint;
  brush.fillRect(0, 0, width, height);
  ctx.drawImage(reflection, 0, 0, width, height);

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
