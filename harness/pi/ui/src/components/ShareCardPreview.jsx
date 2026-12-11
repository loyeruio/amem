import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useT } from "../i18n/index.js";
import { drawShareArtwork, drawShareMaterial, SHARE_HEIGHT, SHARE_SCALE, SHARE_WIDTH } from "./profileShareCanvas.js";
import { foilReflectionMask } from "./profileShareFoil.js";

export const FRONT_POSE = { pitch: 0, yaw: 0 };

function limitPose(pitch, yaw) {
  return {
    pitch: Math.max(-12, Math.min(12, pitch)),
    yaw: Math.max(-15, Math.min(15, yaw)),
  };
}

function poseStyle({ pitch, yaw }) {
  return {
    "--card-pitch": pitch + "deg",
    "--card-yaw": yaw + "deg",
  };
}

export default function ShareCardPreview({ theme, finish, mode, data, label, pose, onPoseChange }) {
  const { t } = useT();
  const artwork = useRef(null);
  const drag = useRef(null);
  const material = useRef(null);
  const frame = useRef(null);
  const idleTimer = useRef(null);
  const [dragging, setDragging] = useState(false);
  const foil = theme === "foil";
  const review = mode === "impressions" ? data.review : null;

  useEffect(() => () => clearTimeout(idleTimer.current), []);

  useLayoutEffect(() => {
    if (data.images) drawShareArtwork(artwork.current, theme, mode, data, finish);
  }, [data, theme, mode, finish]);

  useLayoutEffect(() => {
    drawShareMaterial(material.current, theme, pose, finish, review);
    return () => {
      if (frame.current !== null) {
        cancelAnimationFrame(frame.current);
        frame.current = null;
      }
    };
  }, [theme, pose, finish, review]);

  function deferIdleSweep(viewport) {
    viewport.dataset.pointerActive = "";
    clearTimeout(idleTimer.current);
    idleTimer.current = setTimeout(() => {
      delete viewport.dataset.pointerActive;
      idleTimer.current = null;
    }, 1050);
  }

  function startDrag(event) {
    if (!event.isPrimary || event.button !== 0) return;
    event.stopPropagation();
    const target = event.currentTarget;
    drag.current = {
      id: event.pointerId, x: event.clientX, y: event.clientY, pose,
      width: target.clientWidth, height: target.clientHeight, next: pose,
    };
    target.setPointerCapture(event.pointerId);
    setDragging(true);
  }

  function moveDrag(event) {
    const state = drag.current;
    if (!state) {
      if (event.isPrimary && event.pointerType !== "touch") deferIdleSweep(event.currentTarget);
      return;
    }
    if (state.id !== event.pointerId) return;
    state.next = limitPose(
      state.pose.pitch - (event.clientY - state.y) * 39 / state.height,
      state.pose.yaw + (event.clientX - state.x) * 42 / state.width,
    );
    for (const [property, value] of Object.entries(poseStyle(state.next))) {
      event.currentTarget.style.setProperty(property, value);
    }
    if (frame.current === null) {
      frame.current = requestAnimationFrame(() => {
        frame.current = null;
        drawShareMaterial(material.current, theme, state.next, finish, review);
      });
    }
  }

  function stopDrag(event) {
    const state = drag.current;
    if (!state || state.id !== event.pointerId) return;
    drag.current = null;
    deferIdleSweep(event.currentTarget);
    setDragging(false);
    onPoseChange(state.next);
  }

  function tiltWithKeys(event) {
    if (drag.current) return;
    const pitch = { ArrowUp: 3, ArrowDown: -3 }[event.key];
    const yaw = { ArrowLeft: -3, ArrowRight: 3 }[event.key];
    if (!pitch && !yaw && event.key !== "Home") return;
    event.preventDefault();
    deferIdleSweep(event.currentTarget);
    onPoseChange(event.key === "Home" ? FRONT_POSE : limitPose(pose.pitch + (pitch || 0), pose.yaw + (yaw || 0)));
  }

  return <div className="persona-preview-viewport" tabIndex={foil ? 0 : undefined}
      role={foil ? "group" : undefined} aria-label={foil ? t("Tilt card preview") : undefined}
      data-dragging={dragging || undefined}
      style={foil ? {
        ...poseStyle(pose),
        "--foil-sweep-angle": finish.angle + 90 + "deg",
        "--foil-engraving-mask": foilReflectionMask(finish),
      } : undefined}
      onPointerDown={foil ? startDrag : undefined} onPointerMove={foil ? moveDrag : undefined}
      onPointerUp={foil ? stopDrag : undefined} onPointerCancel={foil ? stopDrag : undefined}
      onLostPointerCapture={foil ? (event) => {
        if (event.target === event.currentTarget) stopDrag(event);
      } : undefined} onKeyDown={foil ? tiltWithKeys : undefined}>
      <div className="persona-preview-card">
        <canvas ref={material} className="persona-preview-material" width={SHARE_WIDTH} height={SHARE_HEIGHT}
          aria-hidden="true" />
        <canvas ref={artwork} className="persona-preview-artwork" width={SHARE_WIDTH * SHARE_SCALE} height={SHARE_HEIGHT * SHARE_SCALE}
          role="img" aria-label={label} />
      </div>
    </div>;
}
