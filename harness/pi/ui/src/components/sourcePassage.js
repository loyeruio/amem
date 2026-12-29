// Match only inside the selected message. Markdown links, tables and code can
// split a source passage across text nodes or omit parts of the raw text.
const compact = text => text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");

function findSpan(body, passage) {
  const exact = body.indexOf(passage);
  if (exact >= 0) return [exact, passage.length];
  // A rendered link may have lost its URL. Require a substantial unique run,
  // never just the query word or the beginning of an arbitrary message.
  const size = 24;
  for (let i = 0; i <= passage.length - size; i += 1) {
    const part = passage.slice(i, i + size);
    const pos = body.indexOf(part);
    if (pos < 0 || body.indexOf(part, pos + 1) !== -1) continue;
    let length = size;
    while (length + i < passage.length && body[pos + length] === passage[i + length]) length++;
    return [pos, length];
  }
  return null;
}

export function passageRange(element, text) {
  const root = element.querySelector(".transcript-body");
  if (!root) return null;
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const nodes = [];
  let body = "";
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node.parentElement.closest("button, [aria-hidden=true]")) continue;
    const part = compact(node.data);
    if (part) nodes.push({ node, start: body.length, end: body.length + part.length });
    body += part;
  }
  const passage = compact(text);
  const span = passage && findSpan(body, passage);
  if (!span) return null;
  function point(index, end) {
    const entry = nodes.find(item => item.end > index);
    let offset = 0, position = entry.start;
    for (const char of entry.node.data) {
      position += compact(char).length;
      if (position > index) return [entry.node, offset + (end ? char.length : 0)];
      offset += char.length;
    }
    return [entry.node, offset];
  }
  const range = new Range();
  range.setStart(...point(span[0], false));
  range.setEnd(...point(span[0] + span[1] - 1, true));
  return range.getClientRects().length ? range : null;
}

// Keep the target through sidebar transitions, font and image layout, but
// release it as soon as the reader takes over. Never steal focus on resize.
export function followPassage(scroll, element, range, onVisible) {
  let frame, following = true;
  const locate = () => range?.getClientRects()[0] ?? element.getBoundingClientRect();
  function measure() {
    const rect = locate(), view = scroll.getBoundingClientRect();
    if (!view.height || !rect.height) return;
    const y = rect.top - view.top;
    onVisible(y >= -1 && y < scroll.clientHeight - 1);
  }
  function position() {
    if (!following) return;
    const offset = locate().top - scroll.getBoundingClientRect().top;
    const inset = Math.min(scroll.clientHeight * 0.23, 112);
    if (Math.abs(offset - inset) > 1) {
      scroll.scrollTo({ top: scroll.scrollTop + offset - inset, behavior: "instant" });
    }
    measure();
  }
  const observer = new ResizeObserver(position);
  observer.observe(scroll);
  observer.observe(element.closest(".transcript-track"));
  function stop() {
    following = false;
    observer.disconnect();
    cancelAnimationFrame(frame);
  }
  const inputs = ["wheel", "touchstart", "pointerdown", "keydown"];
  inputs.forEach(type => scroll.addEventListener(type, stop, { passive: true }));
  scroll.addEventListener("scroll", measure, { passive: true });
  if (range && globalThis.CSS?.highlights && globalThis.Highlight) {
    CSS.highlights.set("amem-source", new Highlight(range));
  }
  element.focus({ preventScroll: true });
  position();
  frame = requestAnimationFrame(position);
  return () => {
    stop();
    inputs.forEach(type => scroll.removeEventListener(type, stop));
    scroll.removeEventListener("scroll", measure);
    globalThis.CSS?.highlights?.delete("amem-source");
  };
}
