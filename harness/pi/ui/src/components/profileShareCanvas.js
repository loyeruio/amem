import { harnessBrand } from "./harnessBrands.js";

export const SHARE_WIDTH = 720;
export const SHARE_HEIGHT = 900;
export const SHARE_SCALE = 2;

const FONT = '"Aptos", "Helvetica Neue", "PingFang SC", "Microsoft YaHei", sans-serif';
const MONO = '"Cascadia Mono", "SFMono-Regular", "Consolas", "Microsoft YaHei", monospace';
const LEFT = 55;
const WIDTH = SHARE_WIDTH - LEFT * 2;
const PALETTES = {
  light: {
    background: "#f8f3e9", ink: "#262b27", muted: "#62685e", accent: "#476251",
    line: "rgba(63,70,55,.18)", glow: "rgba(213,192,143,.28)",
    secondaryGlow: "rgba(165,190,166,.22)", guardrail: "#9b4637",
  },
  dark: {
    background: "#18191f", ink: "#f7f3ed", muted: "#b8b9c4", accent: "#c6e4d1",
    line: "rgba(225,225,250,.21)", glow: "rgba(119,103,216,.23)",
    secondaryGlow: "rgba(70,160,158,.17)", guardrail: "#f0a697",
  },
  foil: {
    background: "#f5f3ee", ink: "#232830", muted: "#555b64", accent: "#4c516a",
    line: "rgba(57,65,81,.20)", glow: "rgba(204,185,236,.38)",
    secondaryGlow: "rgba(169,220,214,.30)", guardrail: "#9d4856",
  },
};

function paint(ctx, value, x, y, size, color, weight = 500, family = FONT) {
  ctx.fillStyle = color;
  ctx.font = weight + " " + size + "px " + family;
  ctx.fillText(String(value), x, y);
}

function rounded(ctx, x, y, width, height, radius, fill, stroke) {
  ctx.beginPath();
  ctx.roundRect(x, y, width, height, radius);
  if (fill) {
    ctx.fillStyle = fill;
    ctx.fill();
  }
  if (stroke) {
    ctx.strokeStyle = stroke;
    ctx.stroke();
  }
}

function textBlock(ctx, value, x, y, width, { size, line, limit, color, weight = 500, language }) {
  const text = String(value || "").replace(/\s+/gu, " ").trim();
  if (!text) return 0;
  ctx.font = weight + " " + size + "px " + FONT;
  ctx.fillStyle = color;
  const segments = typeof Intl.Segmenter === "function"
    ? Array.from(new Intl.Segmenter(language, { granularity: "word" }).segment(text), ({ segment }) => segment)
    : Array.from(text);
  const tokens = [];
  for (const segment of segments) {
    if (tokens.length && /^[”’、。，！？；：）】》％…,.!?;:]+$/u.test(segment)) {
      tokens[tokens.length - 1] += segment;
    } else {
      tokens.push(segment);
    }
  }
  const lines = [];
  let current = "";
  for (const token of tokens) {
    const next = (current + token).trimStart();
    if (ctx.measureText(next).width <= width) {
      current = next;
      continue;
    }
    if (current) lines.push(current.trimEnd());
    if (lines.length >= limit) {
      current = token;
      break;
    }
    current = token.trimStart();
    // A long identifier can be wider than a complete row.
    if (ctx.measureText(current).width > width) {
      const characters = Array.from(current);
      current = "";
      for (const char of characters) {
        if (current && ctx.measureText(current + char).width > width) {
          lines.push(current);
          current = "";
          if (lines.length >= limit) break;
        }
        current += char;
      }
      if (lines.length >= limit) {
        current = token;
        break;
      }
    }
  }
  if (current.trim()) lines.push(current.trimEnd());
  const visible = lines.slice(0, limit);
  if (lines.length > limit) {
    const last = Array.from(visible[limit - 1]);
    while (last.length && ctx.measureText(last.join("") + "…").width > width) last.pop();
    visible[limit - 1] = last.join("").trimEnd() + "…";
  }
  visible.forEach((row, index) => ctx.fillText(row, x, y + index * line));
  return visible.length;
}

export async function loadShareCardImages({ agents, reviews, rules }) {
  const sources = new Set(
    [...agents, ...reviews.map(({ agent }) => agent), ...rules.flatMap(({ source_agents }) => source_agents || [])]
      .flatMap((agent) => {
        const { mark } = harnessBrand(agent);
        return [mark?.image, mark?.darkImage].filter(Boolean);
      }),
  );
  const loaded = await Promise.all(Array.from(sources, async (source) => {
    const image = new Image();
    image.src = source;
    try {
      await image.decode();
      return [source, image];
    } catch {
      return null;
    }
  }));
  return new Map(loaded.filter(Boolean));
}

function badge(ctx, agent, x, y, size, theme, images) {
  const { ink, darkInk, initials, mark } = harnessBrand(agent);
  const color = theme === "dark" ? darkInk : ink;
  rounded(ctx, x, y, size, size, size * .25, color + "17", color + "39");
  const source = theme === "dark" ? mark?.darkImage ?? mark?.image : mark?.image;
  const image = source && images?.get(source);
  if (image) {
    const inset = size * .12;
    const extent = size - 2 * inset;
    ctx.drawImage(image, x + inset, y + inset, extent, extent);
    return;
  }
  if (mark?.paths?.length) {
    const [left, top, width, height] = mark.box;
    const ratio = size * (mark.tile ? .76 : .61) / Math.max(width, height);
    ctx.save();
    ctx.translate(x + (size - width * ratio) / 2, y + (size - height * ratio) / 2);
    ctx.scale(ratio, ratio);
    ctx.translate(-left, -top);
    if (mark.tile) {
      rounded(ctx, left, top, width, height, width * mark.tile.radius, mark.tile.fill);
      ctx.clip();
    }
    ctx.fillStyle = mark.tile ? "#fff" : color;
    for (const path of mark.paths) ctx.fill(new Path2D(path), mark.fillRule || "nonzero");
    ctx.restore();
    return;
  }
  ctx.save();
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  paint(ctx, initials, x + size / 2, y + size / 2 + .5, size * .35, color, 700, MONO);
  ctx.restore();
}

function glow(ctx, palette, x, y, radius, tint) {
  const gradient = ctx.createRadialGradient(x, y, 0, x, y, radius);
  gradient.addColorStop(0, tint);
  gradient.addColorStop(1, palette.background + "00");
  ctx.fillStyle = gradient;
  ctx.fillRect(0, 0, SHARE_WIDTH, SHARE_HEIGHT);
}

function ruleLine(ctx, x, y, toX, toY, color) {
  ctx.strokeStyle = color;
  ctx.beginPath();
  ctx.moveTo(x, y);
  ctx.lineTo(toX, toY);
  ctx.stroke();
}

let foilEngraving;

function drawFoilEngraving(ctx, side, rise) {
  if (!foilEngraving) {
    const grain = new Path2D();
    for (let row = 0; row < 163; row += 1) {
      const y = 24 + row * 5.25 + (row % 3) * .34;
      grain.moveTo(18 + (row * 29) % 59, y);
      grain.lineTo(704 - (row * 37) % 77, y + .22);
    }
    const rings = new Path2D();
    for (let ring = 0; ring < 20; ring += 1) {
      const radius = 38 + ring * 12;
      rings.moveTo(697 + radius, 72);
      rings.ellipse(697, 72, radius, radius * .72, 0, 0, 2 * Math.PI);
      if (ring < 13) {
        rings.moveTo(18 + radius, 884);
        rings.ellipse(18, 884, radius, radius * .81, 0, 0, 2 * Math.PI);
      }
    }
    foilEngraving = { grain, rings };
  }

  ctx.save();
  ctx.beginPath();
  ctx.roundRect(20, 20, SHARE_WIDTH - 40, SHARE_HEIGHT - 40, 20);
  ctx.clip();

  const grainShade = ctx.createLinearGradient(24, 0, SHARE_WIDTH - 24, 0);
  grainShade.addColorStop(0, "rgba(64,67,86,.13)");
  grainShade.addColorStop(.34, "rgba(64,67,86,.038)");
  grainShade.addColorStop(.67, "rgba(64,67,86,.044)");
  grainShade.addColorStop(1, "rgba(64,67,86,.12)");
  ctx.lineWidth = .56;
  ctx.strokeStyle = grainShade;
  ctx.stroke(foilEngraving.grain);

  const grooves = ctx.createLinearGradient(19 + side * .25, 837 + rise * .25, 676, 39);
  grooves.addColorStop(0, "rgba(64,107,107,.21)");
  grooves.addColorStop(.48, "rgba(71,75,90,.055)");
  grooves.addColorStop(1, "rgba(83,79,120,.24)");
  ctx.lineWidth = .78;
  ctx.strokeStyle = grooves;
  ctx.stroke(foilEngraving.rings);
  ctx.translate(0, 1.4);
  ctx.strokeStyle = "rgba(255,255,255,.63)";
  ctx.stroke(foilEngraving.rings);
  ctx.restore();
}

function foilFinish(ctx, { pitch, yaw }) {
  const side = yaw * 14;
  const rise = -pitch * 14;
  const hueShift = yaw * 2.4 - pitch * 1.8;
  const sheen = ctx.createLinearGradient(171 + side, 675 + rise, 563 + side, 129 + rise);
  sheen.addColorStop(0, "rgba(255,255,255,.11)");
  sheen.addColorStop(.31, "rgba(209,224,246,.17)");
  sheen.addColorStop(.46, `hsl(${271 + hueShift} 47% 85% / .40)`);
  sheen.addColorStop(.513, "rgba(255,255,251,.93)");
  sheen.addColorStop(.565, `hsl(${170 + hueShift} 47% 79% / .45)`);
  sheen.addColorStop(.69, "rgba(244,222,225,.17)");
  sheen.addColorStop(1, "rgba(255,255,255,.13)");
  ctx.fillStyle = sheen;
  ctx.fillRect(0, 0, SHARE_WIDTH, SHARE_HEIGHT);

  const glintX = SHARE_WIDTH * (.58 + yaw * .02);
  const glintY = SHARE_HEIGHT * (.43 - pitch * .025);
  const highlight = ctx.createRadialGradient(glintX, glintY, 0, glintX, glintY, 240);
  highlight.addColorStop(0, "rgba(255,253,255,.73)");
  highlight.addColorStop(.24, "rgba(255,255,255,.26)");
  highlight.addColorStop(1, "rgba(255,255,255,0)");
  ctx.fillStyle = highlight;
  ctx.fillRect(0, 0, SHARE_WIDTH, SHARE_HEIGHT);

  drawFoilEngraving(ctx, side, rise);

  const metal = ctx.createLinearGradient(31 + side, 35 + rise, 668 + side, 851 + rise);
  metal.addColorStop(0, "#b1b9ca");
  metal.addColorStop(.18, "#eff6f5");
  metal.addColorStop(.32, "#abc6cc");
  metal.addColorStop(.49, "#c3afd5");
  metal.addColorStop(.57, "#fffdf9");
  metal.addColorStop(.73, "#d9c5e2");
  metal.addColorStop(.87, "#b4d1cd");
  metal.addColorStop(1, "#aeb6c8");
  ctx.save();
  ctx.lineWidth = 7;
  rounded(ctx, 14, 14, SHARE_WIDTH - 28, SHARE_HEIGHT - 28, 24, null, metal);
  ctx.restore();
  rounded(ctx, 20, 20, SHARE_WIDTH - 40, SHARE_HEIGHT - 40, 20, null, "rgba(255,255,255,.86)");
}

function background(ctx, palette, theme, pose) {
  ctx.fillStyle = palette.background;
  ctx.fillRect(0, 0, SHARE_WIDTH, SHARE_HEIGHT);
  glow(ctx, palette, 660, 12, 355, palette.glow);
  glow(ctx, palette, 4, 814, 390, palette.secondaryGlow);
  if (theme === "foil") foilFinish(ctx, pose);
  else rounded(ctx, 20, 20, SHARE_WIDTH - 40, SHARE_HEIGHT - 40, 23, null, palette.line);
}

function metricRow(ctx, metrics, y, palette) {
  const width = WIDTH / metrics.length;
  ruleLine(ctx, LEFT, y, LEFT + WIDTH, y, palette.line);
  ruleLine(ctx, LEFT, y + 75, LEFT + WIDTH, y + 75, palette.line);
  metrics.forEach(({ value, label }, index) => {
    const divider = LEFT + index * width;
    const x = divider + (index ? 23 : 0);
    if (index) ruleLine(ctx, divider, y + 14, divider, y + 61, palette.line);
    paint(ctx, value, x, y + 37, 29, palette.ink, 650, MONO);
    paint(ctx, label, x, y + 56, 13, palette.muted, 540);
  });
}

function footer(ctx, agents, palette, theme, images) {
  ruleLine(ctx, LEFT, 792, LEFT + WIDTH, 792, palette.line);
  const stride = 27;
  const visible = Math.floor(WIDTH / stride) - 1;
  agents.slice(0, visible).forEach((agent, index) => badge(ctx, agent, LEFT + index * stride, 807, 21, theme, images));
  if (agents.length > visible) paint(ctx, "+" + (agents.length - visible), LEFT + visible * stride, 822, 12, palette.muted, 550, MONO);
  ctx.save();
  ctx.textAlign = "right";
  paint(ctx, "Generated by Amem · Local-First AI Memory", SHARE_WIDTH - LEFT, 852, 12, palette.muted, 550);
  ctx.restore();
}

function drawImpressions(ctx, data, palette, theme) {
  const { title, summary, reviews, metrics, traits, language, t, images } = data;
  const titleLines = textBlock(ctx, title, LEFT, 158, WIDTH, {
    size: 52, line: 56, limit: 2, color: palette.ink, weight: 730, language,
  });
  const summaryY = titleLines > 1 ? 267 : 213;
  const summaryLines = textBlock(ctx, summary, LEFT, summaryY, WIDTH - 12, {
    size: 21, line: 28, limit: titleLines > 1 ? 3 : 4, color: palette.muted, language,
  });
  if (traits.length) textBlock(ctx, traits.slice(0, 3).join("  ·  "), LEFT,
    summaryY + Math.max(0, summaryLines - 1) * 28 + 29, WIDTH, {
      size: 14, line: 18, limit: 1, color: palette.accent, weight: 620, language,
    });

  metricRow(ctx, metrics, 380, palette);
  paint(ctx, t("AI highlights"), LEFT, 495, 16, palette.accent, 700);
  if (!reviews.length) {
    textBlock(ctx, t("No AI impressions yet"), LEFT, 545, WIDTH, {
      size: 20, line: 28, limit: 2, color: palette.muted, language,
    });
    return;
  }

  const visible = reviews.slice(0, 4);
  const gap = 32;
  const column = (WIDTH - gap) / 2;
  visible.forEach(({ agent, quote }, index) => {
    const x = LEFT + (index % 2) * (column + gap);
    const y = 527 + Math.floor(index / 2) * 121;
    const width = index === visible.length - 1 && index % 2 === 0 ? WIDTH : column;
    ruleLine(ctx, x, y - 9, x + width, y - 9, palette.line);
    badge(ctx, agent, x, y + 3, 23, theme, images);
    textBlock(ctx, harnessBrand(agent).label, x + 31, y + 19, width - 31, {
      size: 14, line: 18, limit: 1, color: palette.muted, weight: 650, language,
    });
    textBlock(ctx, "“" + quote + "”", x, y + 56, width, {
      size: 19, line: 24, limit: 3, color: palette.ink, weight: 620, language,
    });
  });
}

function drawRules(ctx, data, palette, theme) {
  const { rules, ruleCount, metrics, language, t, images } = data;
  const titleLines = textBlock(ctx, t("My AI collaboration guardrails"), LEFT, 157, WIDTH, {
    size: 48, line: 53, limit: 2, color: palette.ink, weight: 730, language,
  });
  const metricY = titleLines > 1 ? 251 : 218;
  metricRow(ctx, metrics, metricY, palette);
  const sectionY = metricY + 111;
  paint(ctx, t("{0} active guidelines", [ruleCount]), LEFT, sectionY, 16, palette.accent, 650);
  if (!rules.length) {
    textBlock(ctx, t("No active guidelines yet"), LEFT, sectionY + 50, WIDTH, {
      size: 20, line: 25, limit: 2, color: palette.muted, language,
    });
    return;
  }

  const visible = rules.slice(0, 4);
  const top = sectionY + 25;
  const height = (775 - top) / visible.length;
  const spacious = visible.length < 3;
  visible.forEach((rule, index) => {
    const y = top + index * height;
    const color = rule.severity === "must" ? palette.guardrail : palette.accent;
    const severity = t(rule.severity === "must" ? "Guardrail" : "Preference");
    const sources = (rule.source_agents || []).slice(0, 4);
    const distinctTitle = rule.title && rule.title !== rule.rule;
    const x = LEFT + (spacious ? 0 : 83);
    const width = LEFT + WIDTH - x;
    const titleY = y + (spacious ? 81 : 28);
    const titleLine = spacious ? 35 : 23;

    ruleLine(ctx, LEFT, y, LEFT + WIDTH, y, palette.line);
    paint(ctx, String(index + 1).padStart(2, "0"), LEFT, y + 29, spacious ? 22 : 19, color, 670, MONO);
    paint(ctx, severity, LEFT + (spacious ? 42 : 0), y + (spacious ? 28 : 49), 13, color, 650);
    const lines = textBlock(ctx, rule.title || rule.rule, x, titleY, width - (spacious ? 0 : sources.length * 25), {
      size: spacious ? 32 : 20, line: titleLine,
      limit: distinctTitle ? (spacious ? 2 : 1) : (visible.length === 1 ? 6 : spacious ? 3 : 2),
      color: palette.ink, weight: 680, language,
    });
    if (distinctTitle) {
      textBlock(ctx, rule.rule, x, titleY + lines * titleLine + (spacious ? 0 : 1), width, {
        size: spacious ? 21 : 16, line: spacious ? 30 : 20,
        limit: visible.length === 1 ? 7 : 2, color: palette.muted, language,
      });
    }
    sources.forEach((agent, i) => badge(ctx, agent, LEFT + WIDTH - (sources.length - i) * 25, y + 10, 21, theme, images));
  });
}

export function drawShareMaterial(canvas, theme, pose) {
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  ctx.setTransform(canvas.width / SHARE_WIDTH, 0, 0, canvas.height / SHARE_HEIGHT, 0, 0);
  ctx.lineWidth = 1;
  background(ctx, PALETTES[theme], theme, pose);
  return ctx;
}

export function drawShareArtwork(canvas, theme, mode, data) {
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("Canvas 2D is unavailable");
  const palette = PALETTES[theme];
  ctx.setTransform(SHARE_SCALE, 0, 0, SHARE_SCALE, 0, 0);
  ctx.textBaseline = "alphabetic";
  ctx.textAlign = "left";
  ctx.lineWidth = 1;
  ctx.imageSmoothingQuality = "high";
  ctx.clearRect(0, 0, SHARE_WIDTH, SHARE_HEIGHT);

  paint(ctx, mode === "impressions" ? "CROSS-AI PERSONA" : "AI COLLABORATION CHARTER",
    LEFT, 77, 14, palette.accent, 700, MONO);
  if (data.generated) {
    ctx.save();
    ctx.textAlign = "right";
    paint(ctx, data.generated, LEFT + WIDTH, 77, 13, palette.muted, 500, MONO);
    ctx.restore();
  }
  if (mode === "impressions") drawImpressions(ctx, data, palette, theme);
  else drawRules(ctx, data, palette, theme);
  footer(ctx, data.agents, palette, theme, data.images);
}

export function drawShareCard(canvas, theme, artwork, pose) {
  const ctx = drawShareMaterial(canvas, theme, pose);
  if (!ctx) throw new Error("Canvas 2D is unavailable");
  ctx.drawImage(artwork, 0, 0, SHARE_WIDTH, SHARE_HEIGHT);
}
