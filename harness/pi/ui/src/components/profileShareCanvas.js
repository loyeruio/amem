import { harnessBrand } from "./harnessBrands.js";
import { paintFoil } from "./profileShareFoil.js";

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

function textBlock(ctx, value, x, y, width, { size, line, limit, color, weight = 500, language, measureOnly = false }) {
  const text = String(value || "").replace(/\s+/gu, " ").trim();
  if (!text) return 0;
  ctx.font = weight + " " + size + "px " + FONT;
  ctx.fillStyle = color;
  const segments = typeof Intl.Segmenter === "function"
    ? Array.from(new Intl.Segmenter(language, { granularity: "word" }).segment(text), ({ segment }) => segment)
    : Array.from(text);
  const tokens = [];
  let opening = "";
  for (const segment of segments) {
    if (/^[“‘「『（【《〈]+$/u.test(segment) || (opening && !segment.trim())) {
      opening += segment;
      continue;
    }
    if (!opening && tokens.length && /^[”’」』、。，！？；：）】》〉％…,.!?;:]+$/u.test(segment)) {
      tokens[tokens.length - 1] += segment;
    } else {
      tokens.push(opening + segment);
    }
    opening = "";
  }
  if (opening) tokens.push(opening);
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
  if (!measureOnly) visible.forEach((row, index) => ctx.fillText(row, x, y + index * line));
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

function background(ctx, palette, pose, foil) {
  ctx.fillStyle = palette.background;
  ctx.fillRect(0, 0, SHARE_WIDTH, SHARE_HEIGHT);
  if (foil) {
    paintFoil(ctx, SHARE_WIDTH, SHARE_HEIGHT, pose, foil);
    return;
  }
  glow(ctx, palette, 660, 12, 355, palette.glow);
  glow(ctx, palette, 4, 814, 390, palette.secondaryGlow);
  rounded(ctx, 20, 20, SHARE_WIDTH - 40, SHARE_HEIGHT - 40, 23, null, palette.line);
}

function oneLine(ctx, text, x, y, width, maxSize, minSize, color, weight = 600) {
  if (!text) return;
  let size = maxSize;
  ctx.font = weight + " " + size + "px " + FONT;
  while (size > minSize && ctx.measureText(text).width > width) {
    size -= 1;
    ctx.font = weight + " " + size + "px " + FONT;
  }
  ctx.fillStyle = color;
  ctx.fillText(text, x, y, width);
}

function footer(ctx, agents, palette, theme, images, seed, t) {
  ruleLine(ctx, LEFT, 792, LEFT + WIDTH, 792, palette.line);
  const stride = 24;
  const visible = Math.floor(WIDTH / stride) - 1;
  agents.slice(0, visible).forEach((agent, index) => badge(ctx, agent, LEFT + index * stride, 806, 17, theme, images));
  if (agents.length > visible) paint(ctx, "+" + (agents.length - visible), LEFT + visible * stride, 819, 11, palette.muted, 550, MONO);
  ctx.save();
  if (seed) paint(ctx, seed.toUpperCase(), LEFT, 852, 9, palette.muted, 550, MONO);
  ctx.textAlign = "right";
  paint(ctx, t("Amem · Your cross-AI memory portrait"), SHARE_WIDTH - LEFT, 852, 12, palette.muted, 550);
  ctx.restore();
}

function drawImpressions(ctx, data, palette, theme, foil) {
  const { review, images, language, t } = data;
  if (!review) {
    textBlock(ctx, t("No shareable Agent impressions yet"), LEFT, 280, WIDTH, {
      size: 40, line: 52, limit: 3, color: palette.ink, weight: 620, language,
    });
    return;
  }
  const { agent, role, quote, archetype } = review;
  badge(ctx, agent, LEFT, 127, 66, theme, images);
  oneLine(ctx, harnessBrand(agent).label, LEFT + 83, 158, WIDTH - 83, 37, 22, palette.ink, 650);
  oneLine(ctx, role, LEFT + 83, 184, WIDTH - 83, 17, 13, palette.muted, 550);
  ruleLine(ctx, LEFT, 226, LEFT + WIDTH, 226, palette.line);

  if (!foil) paint(ctx, "“", LEFT - 4, 324, 96, palette.accent, 500, "Georgia, serif");
  const body = quote.replace(/^[“「『]|[”」』]$/gu, "");
  const baseline = 374;
  const bottom = archetype ? 632 : 758;
  const style = { size: 57, line: 69, limit: Infinity, color: palette.ink, weight: 610, language };
  const lineCount = () => textBlock(ctx, body, LEFT, baseline, WIDTH, { ...style, measureOnly: true });
  let rows = lineCount();
  while (style.size > 24 && baseline + (rows - 1) * style.line > bottom) {
    style.size -= 2;
    style.line = style.size * 1.34;
    rows = lineCount();
  }
  style.limit = Math.floor((bottom - baseline) / style.line) + 1;
  textBlock(ctx, body, LEFT, baseline, WIDTH, style);

  if (archetype) {
    ruleLine(ctx, LEFT, 664, LEFT + WIDTH, 664, palette.line);
    paint(ctx, t("MBTI archetype"), LEFT, 697, 14, palette.accent, 640);
    if (!foil) paint(ctx, archetype.code, LEFT - 1, 755, 55, palette.ink, 650, MONO);
    oneLine(ctx, archetype.title, LEFT + 163, 751, WIDTH - 163, 24, 16, palette.muted, 550);
  }
  ruleLine(ctx, LEFT, 803, LEFT + WIDTH, 803, palette.line);
  if (foil) paint(ctx, foil.id, LEFT, 847, 13, palette.muted, 550, MONO);
  ctx.save();
  ctx.textAlign = "right";
  paint(ctx, "Amem", LEFT + WIDTH, 847, 16, palette.ink, 660);
  ctx.restore();
}

function drawRules(ctx, data, palette, theme) {
  const { rules, ruleCount, language, t, images } = data;
  oneLine(ctx, t("My AI collaboration guardrails"), LEFT, 166, WIDTH, 54, 30, palette.ink, 690);
  paint(ctx, t("{0} active guidelines", [ruleCount]), LEFT, 212, 15, palette.accent, 620);
  if (!rules.length) {
    paint(ctx, t(ruleCount ? "No shareable guidelines" : "No active guidelines yet"), LEFT, 288, 19, palette.muted);
    return;
  }

  const visible = rules.slice(0, 4);
  const count = visible.length;
  const stride = count === 1 ? 0 : count === 2 ? 210 : count === 3 ? 158 : 125;
  const bodyLimit = count === 1 ? 8 : count === 2 ? 4 : count === 3 ? 3 : 2;
  const bodySize = count === 1 ? 17 : count === 2 ? 16 : 15;
  const bodyLine = count === 1 ? 26 : count === 2 ? 22 : 20;

  visible.forEach((rule, index) => {
    const y = 270 + index * stride;
    const tone = rule.severity === "must" ? palette.guardrail : palette.accent;
    const title = rule.title || rule.rule;
    const showText = rule.rule && rule.title && rule.rule !== rule.title;
    const sources = (rule.source_agents || []).slice(0, 4);
    ruleLine(ctx, LEFT, y, LEFT + WIDTH, y, palette.line);
    paint(ctx, String(index + 1).padStart(2, "0"), LEFT, y + 24, 13, tone, 630, MONO);
    paint(ctx, t(rule.severity === "must" ? "Guardrail" : "Preference"), LEFT + 31, y + 24, 12, tone, 600);
    sources.forEach((agent, i) => badge(ctx, agent, LEFT + WIDTH - (sources.length - i) * 22, y + 9, 17, theme, images));
    const lines = textBlock(ctx, title, LEFT, y + 53, WIDTH, {
      size: 24, line: 26, limit: showText ? 1 : 2, color: palette.ink, weight: 640, language,
    });
    if (showText) textBlock(ctx, rule.rule, LEFT, y + 60 + lines * 24, WIDTH, {
      size: bodySize, line: bodyLine, limit: bodyLimit, color: palette.muted, language,
    });
  });
}

function foilLettering(ctx, review, foil, { pitch, yaw }) {
  const offset = yaw * 6 - pitch * 3;
  const hue = foil.hue + pitch;
  const shade = `hsl(${hue} 23% ${foil.dark ? 76 : 24}%)`;
  ctx.save();
  const stamp = (value, x, y, size, weight, family) => {
    const shine = ctx.createLinearGradient(x + offset - 74, y - size, x + offset + 180, y);
    shine.addColorStop(0, shade);
    shine.addColorStop(.38, shade);
    shine.addColorStop(.52, `hsl(${foil.secondary} 38% ${foil.dark ? 97 : 49}%)`);
    shine.addColorStop(.64, shade);
    shine.addColorStop(1, shade);
    paint(ctx, value, x, y, size, shine, weight, family);
  };
  stamp("“", LEFT - 4, 324, 96, 500, "Georgia, serif");
  if (review.archetype) stamp(review.archetype.code, LEFT - 1, 755, 55, 650, MONO);
  ctx.restore();
}

export function drawShareMaterial(canvas, theme, pose, foil, review) {
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  ctx.setTransform(canvas.width / SHARE_WIDTH, 0, 0, canvas.height / SHARE_HEIGHT, 0, 0);
  ctx.lineWidth = 1;
  background(ctx, PALETTES[theme], pose, theme === "foil" ? foil : null);
  if (theme === "foil" && foil && review) foilLettering(ctx, review, foil, pose);
  return ctx;
}

export function drawShareArtwork(canvas, theme, mode, data, foil) {
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("Canvas 2D is unavailable");
  const artworkTheme = theme === "foil" && foil?.dark ? "dark" : theme;
  const palette = PALETTES[artworkTheme];
  ctx.setTransform(SHARE_SCALE, 0, 0, SHARE_SCALE, 0, 0);
  ctx.textBaseline = "alphabetic";
  ctx.textAlign = "left";
  ctx.lineWidth = 1;
  ctx.imageSmoothingQuality = "high";
  ctx.clearRect(0, 0, SHARE_WIDTH, SHARE_HEIGHT);

  paint(ctx, mode === "impressions" && data.review
    ? data.t("In {0}’s eyes", [harnessBrand(data.review.agent).label])
    : mode === "impressions" ? data.t("Agent impressions") : "AI COLLABORATION CHARTER",
    LEFT, 77, 14, palette.accent, 700, MONO);
  const date = data.review?.submittedAt ?? data.review?.generatedAt;
  const stamp = date
    ? new Intl.DateTimeFormat(data.language, { year: "numeric", month: "short", day: "numeric" })
      .format(new Date(date * 1000))
    : data.generated;
  if (stamp) {
    ctx.save();
    ctx.textAlign = "right";
    paint(ctx, stamp, LEFT + WIDTH, 77, 13, palette.muted, 500, MONO);
    ctx.restore();
  }
  if (mode === "impressions") {
    drawImpressions(ctx, data, palette, artworkTheme, foil);
  } else {
    drawRules(ctx, data, palette, artworkTheme);
    footer(ctx, data.agents, palette, artworkTheme, data.images, foil?.seed, data.t);
  }
}

export function drawShareCard(canvas, theme, artwork, pose, foil, review) {
  const ctx = drawShareMaterial(canvas, theme, pose, foil, review);
  if (!ctx) throw new Error("Canvas 2D is unavailable");
  ctx.drawImage(artwork, 0, 0, SHARE_WIDTH, SHARE_HEIGHT);
}
