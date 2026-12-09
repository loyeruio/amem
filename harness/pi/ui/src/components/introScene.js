import { starTints } from "./starmapPaths.js";

const tau = Math.PI * 2;
const colors = [starTints.cue, starTints.wiki, "#8fddcb", starTints.memory, "#9ab2ff"];
const clamp = (value) => Math.max(0, Math.min(1, value));
const mix = (from, to, amount) => from + (to - from) * amount;
const ramp = (time, start, end) => {
  const progress = clamp((time - start) / (end - start));
  return progress * progress * (3 - 2 * progress);
};

function seededRandom() {
  let seed = 731019;
  return () => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return seed / 4294967296;
  };
}

function glowSprite(color) {
  const image = document.createElement("canvas");
  image.width = image.height = 96;
  const brush = image.getContext("2d");
  const gradient = brush.createRadialGradient(48, 48, 0, 48, 48, 48);
  gradient.addColorStop(0, "#f8fbff");
  gradient.addColorStop(.085, color);
  gradient.addColorStop(.27, color + "65");
  gradient.addColorStop(.55, color + "17");
  gradient.addColorStop(1, color + "00");
  brush.fillStyle = gradient;
  brush.fillRect(0, 0, 96, 96);
  return image;
}

function createConstellation() {
  const random = seededRandom();
  const points = [];
  const branches = [];
  const orbits = [];
  for (let branch = 0; branch < colors.length; branch++) {
    const angle = branch * tau / colors.length - Math.PI * .48;
    const height = Math.sin(branch * 2.6 + .7) * .53;
    const reach = [1.04, .89, 1.07, .86, 1.2][branch];
    const color = colors[branch];
    const route = [];
    for (let step = 0; step <= 5; step++) {
      const radius = step / 5 * reach;
      const bend = angle + (1 - radius) * .68;
      route.unshift({ x: Math.cos(bend) * radius, y: Math.sin(bend) * radius, z: height * radius + Math.sin(radius * 5) * .13 });
    }
    branches.push({ route, color, sprite: branch });
    // Keep denser dust close to each branch, with enough depth for visible parallax.
    for (let index = 0; index < 48; index++) {
      const distance = (.17 + .97 * Math.pow(random(), .86)) * reach;
      const offset = (random() - .5) * (.26 + distance * .95);
      const orbit = angle + (1 - distance) * .68 + offset;
      points.push({
        x: Math.cos(orbit) * distance,
        y: Math.sin(orbit) * distance,
        z: height * distance + (random() - .5) * (.32 + distance * .45),
        sprite: branch,
        size: mix(.55, 1.78, Math.pow(random(), 2)),
        brightness: mix(.32, .96, random()),
        delay: random() * .44,
      });
    }
  }
  for (let index = 0; index < 140; index++) {
    const angle = random() * tau;
    const radius = .87 + Math.pow(random(), .6) * .79;
    points.push({
      x: Math.cos(angle) * radius, y: Math.sin(angle) * radius * .82, z: (random() - .5) * .94,
      sprite: index % colors.length, size: mix(.34, .83, random()), brightness: mix(.12, .43, random()), delay: random() * .63,
    });
  }
  for (let index = 0; index < 4; index++) {
    const tilt = [-.7, .34, 1, .05][index];
    const extent = [1.49, 1.32, 1.38, 1.64][index];
    const arc = [];
    for (let step = 0; step <= 68; step++) {
      const angle = step / 68 * tau;
      const x = Math.cos(angle) * extent;
      const y = Math.sin(angle) * .53;
      arc.push({ x: x * Math.cos(tilt) - y * Math.sin(tilt), y: x * Math.sin(tilt) + y * Math.cos(tilt), z: Math.sin(angle) * .52 });
    }
    orbits.push(arc);
  }
  const sky = Array.from({ length: 230 }, (_, index) => ({
    x: random() * 1.16 - .08, y: random() * 1.12 - .06,
    depth: random(), size: .38 + random() * .71,
    color: index % 7 === 0 ? "#c0a6c9" : "#9eafe0", bright: .10 + random() * .31,
  }));
  return { points, branches, orbits, sky };
}

export function createIntroScene(canvas) {
  const ctx = canvas.getContext("2d", { alpha: false });
  if (!ctx) return null;
  const { points, branches, orbits, sky } = createConstellation();
  const sprites = [...colors, "#b3c8fc"].map(glowSprite);
  const haze = glowSprite("#354d9e");
  const core = { x: 0, y: 0, z: 0 };
  let width, height, pixelRatio;
  let centerX, centerY, scale, yawCos, yawSin, pitchCos, pitchSin, scatter;
  let currentTime = 0;

  function project(point) {
    const rotationX = point.x * yawCos + point.z * yawSin;
    const rotationZ = point.z * yawCos - point.x * yawSin;
    const rotationY = point.y * pitchCos - rotationZ * pitchSin;
    const depth = point.y * pitchSin + rotationZ * pitchCos;
    const perspective = 3.6 / (3.6 - depth * scatter);
    return {
      x: centerX + rotationX * scale * perspective * scatter,
      y: centerY + rotationY * scale * perspective * scatter,
      perspective,
    };
  }

  function glow(sprite, x, y, radius, opacity) {
    ctx.globalAlpha = clamp(opacity);
    ctx.drawImage(sprite, x - radius, y - radius, radius * 2, radius * 2);
  }

  function cross(x, y, radius, color, opacity, axes = 2) {
    if (opacity <= 0) return;
    const gradient = ctx.createLinearGradient(-radius, 0, radius, 0);
    gradient.addColorStop(0, color + "00");
    gradient.addColorStop(.38, color + "51");
    gradient.addColorStop(.5, "#f4f7ff");
    gradient.addColorStop(.62, color + "51");
    gradient.addColorStop(1, color + "00");
    ctx.save();
    ctx.translate(x, y);
    ctx.globalAlpha = opacity;
    ctx.fillStyle = gradient;
    for (let axis = 0; axis < axes; axis++) {
      ctx.fillRect(-radius, -.6, radius * 2, 1.2);
      ctx.rotate(Math.PI / axes);
    }
    ctx.restore();
  }

  function draw(time) {
    currentTime = time;
    const settle = ramp(time, 1.35, 2.63);
    const formation = ramp(time, 0, .96);
    const entry = ramp(time, 0, .52);
    const mobile = width <= 660 || width / height < 1.03;
    centerX = width * (mobile ? .5 : mix(.515, .71, settle));
    centerY = height * (mobile ? mix(.47, .40, settle) : mix(.50, .495, settle));
    scale = Math.min(width * (mobile ? .31 : .198), height * .281) * mix(1.1, 1, settle);
    scatter = mix(1.66, 1, formation);
    const yaw = mix(-.59, .34, ramp(time, .03, 2.8)) + Math.max(0, time - 2.6) * .045;
    const pitch = mix(.64, .31, ramp(time, .04, 2.3));
    yawCos = Math.cos(yaw);
    yawSin = Math.sin(yaw);
    pitchCos = Math.cos(pitch);
    pitchSin = Math.sin(pitch);

    ctx.globalCompositeOperation = "source-over";
    ctx.globalAlpha = 1;
    ctx.fillStyle = "#070911";
    ctx.fillRect(0, 0, width, height);
    for (const star of sky) {
      const drift = entry * (6 + star.depth * 29) + settle * star.depth * 38;
      ctx.fillStyle = star.color;
      ctx.globalAlpha = star.bright * (.52 + entry * .48);
      ctx.fillRect(star.x * width - drift, star.y * height + drift * .3, star.size, star.size);
    }

    ctx.globalCompositeOperation = "lighter";
    glow(haze, centerX + scale * .08, centerY + scale * .06, scale * 2.28, .12 + entry * .09);
    glow(sprites[2], centerX + scale * .42, centerY + scale * .27, scale * 1.3, formation * .038);
    glow(sprites[1], centerX - scale * .22, centerY - scale * .1, scale * 1.54, formation * .052);

    const orbitLight = ramp(time, .8, 1.75);
    ctx.strokeStyle = "#89a6e8";
    ctx.lineWidth = .62;
    for (let index = 0; index < orbits.length; index++) {
      ctx.globalAlpha = orbitLight * (.075 + index * .013);
      ctx.beginPath();
      for (const [step, point] of orbits[index].entries()) {
        const position = project(point);
        if (step === 0) ctx.moveTo(position.x, position.y);
        else ctx.lineTo(position.x, position.y);
      }
      ctx.stroke();
    }

    for (const point of points) {
      const { x, y, perspective } = project(point);
      const appearing = .19 + .81 * ramp(time, point.delay * .62, .42 + point.delay);
      const opacity = point.brightness * appearing * clamp(perspective * .88);
      const radius = Math.max(1.08, point.size * perspective * 2.35);
      glow(sprites[point.sprite], x, y, radius, opacity);
    }

    branches.forEach(({ route, color, sprite }, index) => {
      const start = .29 + index * .155;
      const lighting = ramp(time, start, start + .84);
      if (lighting === 0) return;
      const vertices = route.map(project);
      const last = route.length - 1;
      const drawn = lighting * last;
      const tip = Math.min(last - 1, Math.floor(drawn));
      const progress = drawn - tip;
      const x = mix(vertices[tip].x, vertices[tip + 1].x, progress);
      const y = mix(vertices[tip].y, vertices[tip + 1].y, progress);
      ctx.beginPath();
      ctx.moveTo(vertices[0].x, vertices[0].y);
      for (let step = 1; step <= tip; step++) ctx.lineTo(vertices[step].x, vertices[step].y);
      ctx.lineTo(x, y);
      const fading = 1 - ramp(time, start + .7, start + 1.5) * .55;
      ctx.strokeStyle = color;
      ctx.lineWidth = 4;
      ctx.globalAlpha = .08 * fading;
      ctx.stroke();
      ctx.lineWidth = .78;
      ctx.globalAlpha = .65 * fading;
      ctx.stroke();
      for (let step = 0; step <= tip; step++) {
        const key = step % 3 === 0;
        const point = vertices[step];
        const amount = clamp(drawn - step) * fading;
        glow(sprites[sprite], point.x, point.y, key ? 13 : 5, amount * .78);
        if (key) cross(point.x, point.y, 12, color, amount * .74, index === 1 ? 3 : 2);
      }
      if (lighting < 1) {
        glow(sprites[sprite], x, y, 19, .83);
        cross(x, y, 12, color, .8);
      }
    });

    const { x, y } = project(core);
    const ignition = .55 + .45 * ramp(time, 0, .26);
    const sync = ramp(time, 1.06, 1.55) * (1 - ramp(time, 1.64, 2.04));
    glow(sprites[5], x, y, 36 + sync * 20, ignition * (.58 + sync * .32));
    glow(sprites[5], x, y, 150 + sync * 37, ignition * (.07 + sync * .11));
    cross(x, y, 26 + 19 * sync, "#b8caff", ignition * .91);
    ctx.globalAlpha = 1;
  }

  function resize() {
    const rect = canvas.getBoundingClientRect();
    width = rect.width;
    height = rect.height;
    pixelRatio = Math.min(window.devicePixelRatio || 1, 1.45, Math.sqrt(1900000 / Math.max(1, width * height)));
    canvas.width = Math.max(1, Math.round(width * pixelRatio));
    canvas.height = Math.max(1, Math.round(height * pixelRatio));
    ctx.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
    draw(currentTime);
  }

  resize();
  const observer = new ResizeObserver(resize);
  observer.observe(canvas);
  return { draw, dispose: () => observer.disconnect() };
}
