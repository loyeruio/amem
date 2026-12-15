import { useLayoutEffect, useRef, useState } from "react";
import { useT } from "../i18n/index.js";
import amemMark from "../assets/amem-mark.svg?url";
import { createIntroScene } from "./introScene.js";

const duration = 3750;
const stillDuration = 700;

export default function PersonalIntro({ onClose }) {
  const { t } = useT();
  const canvas = useRef(null);
  const stage = useRef(null);
  const [still] = useState(() => matchMedia("(prefers-reduced-motion: reduce)").matches);
  const playTime = still ? stillDuration : duration;

  useLayoutEffect(() => {
    stage.current.focus({ preventScroll: true });
    const scene = createIntroScene(canvas.current);
    const start = performance.now();
    let frame;
    const draw = (now) => {
      const elapsed = now - start;
      scene?.draw(still ? 2.9 : elapsed / 1000);
      if (elapsed < playTime && !still && scene) frame = requestAnimationFrame(draw);
    };
    draw(start);
    const timeout = setTimeout(onClose, playTime);
    return () => {
      cancelAnimationFrame(frame);
      clearTimeout(timeout);
      scene?.dispose();
    };
  }, [onClose, still, playTime]);

  return <section className="personal-intro" data-still={still} style={{ "--intro-duration": `${playTime}ms` }}
    ref={stage} role="dialog" aria-modal="true" tabIndex={-1} aria-label={t("Memory constellation")} onDoubleClick={onClose}
    onKeyDown={(event) => { if (event.key === "Escape") onClose(); }}>
    <canvas className="intro-canvas" ref={canvas} aria-hidden="true" />
    <div className="intro-lockup">
      <img src={amemMark} width="46" height="46" alt="" />
      <h1>Amem</h1>
      <p>{t("Memory across agents")}</p>
    </div>
    {!still && <button type="button" className="intro-skip" onClick={onClose}>{t("跳过开场")}</button>}
  </section>;
}
