export const legendTransitionMs = 200;

export function lensGlow(lens, id, base) {
  return !lens ? base : lens.ids.has(id) ? Math.max(base, 1.16) : Math.min(base, 0.16);
}

export function lensLine(lens, source, target, base, peak) {
  return !lens ? base : lens.ids.has(source) || lens.ids.has(target) ? Math.max(base, peak) : base * 0.2;
}

export function lensProgress(now, start, motion) {
  if (!motion) return 1;
  const elapsed = Math.min(1, Math.max(0, (now - start) / legendTransitionMs));
  return 1 - (1 - elapsed) ** 3;
}

export function mixLens(from, to, progress) {
  return from + (to - from) * progress;
}
