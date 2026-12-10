import { useEffect, useId, useRef, useState } from "react";
import { Layers2 } from "../icons.js";
import { useT } from "../i18n/index.js";
import HarnessIcon from "./HarnessIcon.jsx";

const wheelStep = 40;
const stationAngle = 70;
const regionOffsets = [-2, -1, 0, 1, 2];
const dialTicks = Array.from({ length: 36 }, (_, index) => {
  const angle = index * Math.PI / 18;
  const major = index % 3 === 0;
  const radius = major ? 83 : 86;
  const x = Math.cos(angle);
  const y = Math.sin(angle);
  return { x1: 96 + 89 * x, y1: 96 - 89 * y, x2: 96 + radius * x, y2: 96 - radius * y, major };
});

function StationIcon({ value, size }) {
  return value ? <HarnessIcon agent={value} size={size} />
    : <span className="tuner-all-icon" style={{ "--harness-size": size + "px" }} aria-hidden="true"><Layers2 size={size - 7} /></span>;
}

export default function HarnessRotaryTuner({ options, value, onChange, available }) {
  const { t } = useT();
  const id = useId();
  const [open, setOpen] = useState(false);
  const [lastStep, setLastStep] = useState(null);
  const root = useRef(null);
  const floating = useRef(null);
  const trigger = useRef(null);
  const closeTimer = useRef(null);
  const wheel = useRef({ distance: 0, time: -Infinity });
  const index = Math.max(0, options.findIndex((option) => option.value === value));
  const selected = options[index];
  const canSwitch = options.length > 1;
  const expanded = available && open && canSwitch;

  const indexAt = (step) => (step % options.length + options.length) % options.length;
  const previousStep = lastStep ?? index;
  const offset = index - indexAt(previousStep);
  const step = previousStep + (Math.abs(offset) > options.length / 2
    ? offset - Math.sign(offset) * options.length : offset);

  function selectStation(nextStep) {
    const next = options[indexAt(nextStep)];
    if (next.value === value) return;
    setLastStep(nextStep);
    onChange(next.value, Math.sign(nextStep - step));
  }

  function show() {
    clearTimeout(closeTimer.current);
    setOpen(true);
  }

  function scheduleClose() {
    clearTimeout(closeTimer.current);
    closeTimer.current = setTimeout(() => {
      if (!floating.current?.querySelector(":focus-visible")) setOpen(false);
    }, 280);
  }

  useEffect(() => {
    if (!available) {
      clearTimeout(closeTimer.current);
      setOpen(false);
    }
    return () => clearTimeout(closeTimer.current);
  }, [available]);

  useEffect(() => {
    if (!expanded) return;
    const element = root.current;
    const rotate = (event) => {
      if (event.ctrlKey) return;
      event.preventDefault();
      const delta = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
      if (!delta) return;
      const input = wheel.current;
      const now = performance.now();
      if (now - input.time > 140 || Math.sign(delta) !== Math.sign(input.distance)) input.distance = 0;
      input.time = now;
      input.distance += event.deltaMode ? Math.sign(delta) * wheelStep : delta;
      if (Math.abs(input.distance) >= wheelStep) {
        selectStation(step + Math.sign(input.distance));
        input.distance = 0;
      }
    };
    element.addEventListener("wheel", rotate, { passive: false });
    return () => element.removeEventListener("wheel", rotate);
  });

  return <div className="harness-tuner" ref={root} data-open={expanded}
    onPointerEnter={(event) => { if (canSwitch && event.pointerType === "mouse") show(); }}
    onPointerLeave={(event) => { if (event.pointerType === "mouse") scheduleClose(); }}
    onBlur={(event) => { if (!event.currentTarget.contains(event.relatedTarget)) scheduleClose(); }}
    onKeyDown={(event) => {
      if (event.key === "Escape" && expanded) {
        event.preventDefault();
        setOpen(false);
        trigger.current?.focus();
      } else if (canSwitch && ["ArrowLeft", "ArrowUp", "ArrowRight", "ArrowDown", "Home", "End"].includes(event.key)) {
        event.preventDefault();
        show();
        selectStation(event.key === "Home" ? 0 : event.key === "End" ? options.length - 1
          : step + (event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 1));
      }
    }}>
    <button type="button" className="tuner-base" ref={trigger} disabled={!canSwitch}
      aria-expanded={expanded} aria-controls={id} aria-label={t("Filter harnesses") + " · " + selected.label}
      onClick={(event) => {
        if (event.detail === 0 || !matchMedia("(hover: hover) and (pointer: fine)").matches) {
          clearTimeout(closeTimer.current);
          setOpen((previous) => !previous);
        } else show();
      }}>
      <StationIcon value={selected.value} size={21} /><span className="tuner-base-label">{selected.label}</span>
      {canSwitch && <span className="tuner-base-ticks" aria-hidden="true"><i /><i /><i /></span>}
    </button>
    <div id={id} ref={floating} className="tuner-neighbors" role="group" aria-label={t("Filter harnesses")} inert={!expanded}>
      <svg className="tuner-dial" viewBox="0 0 192 96" fill="none" aria-hidden="true">
        <path className="tuner-dial-rim" d="M4 96a92 92 0 0 1 184 0" />
        <g className="tuner-dial-ticks" style={{ transform: "rotate(" + (-step * stationAngle) + "deg)" }}>
          {dialTicks.map(({ x1, y1, x2, y2, major }, index) => <line key={index}
            x1={x1} y1={y1} x2={x2} y2={y2} data-major={major} />)}
        </g>
        <path className="tuner-dial-hand" d="M94.5 96V65L96 43l1.5 22v31Z" />
      </svg>
      {canSwitch && regionOffsets.map((offset) => {
        const position = step + offset;
        const option = options[indexAt(position)];
        const visible = Math.abs(offset) <= 1 && (options.length > 2 || offset >= 0);
        const angle = Math.abs(offset) === 2 ? Math.sign(offset) * 103 : offset * stationAngle;
        return <button key={position} type="button" className="tuner-neighbor" data-visible={visible}
          aria-label={option.label} aria-current={offset === 0 ? "true" : undefined} inert={!visible}
          title={option.meta == null ? option.label : option.label + " · " + option.meta}
          style={{ "--tuner-angle": angle + "deg" }}
          onClick={() => selectStation(position)}>
          <StationIcon value={option.value} size={25} />
        </button>;
      })}
    </div>
  </div>;
}
