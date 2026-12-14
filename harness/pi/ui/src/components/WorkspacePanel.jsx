import { tr, useT } from "../i18n/index.js";
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { PanelLeft, X } from "../icons.js";

const narrowScreen = matchMedia("(max-width: 850px)");

function subscribeToWidth(notify) {
  narrowScreen.addEventListener("change", notify);
  return () => narrowScreen.removeEventListener("change", notify);
}

export function useWorkspaceSidebar() {
  const narrow = useSyncExternalStore(subscribeToWidth, () => narrowScreen.matches);
  const [desktopOpen, setDesktopOpen] = useState(true);
  const [mobileOpen, setMobileOpen] = useState(false);
  const triggerRef = useRef(null);
  const changeOpen = narrow ? setMobileOpen : setDesktopOpen;
  return {
    narrow,
    open: narrow ? mobileOpen : desktopOpen,
    triggerRef,
    setOpen: changeOpen,
    toggle: () => changeOpen((open) => !open),
    close: () => changeOpen(false),
    closeOverlay: () => setMobileOpen(false),
  };
}

export function useResizableWidth(storageKey, defaultWidth, minWidth, maxWidth) {
  const clamp = useCallback(
    (value) => Math.round(Math.min(maxWidth, Math.max(minWidth, value))),
    [minWidth, maxWidth]
  );
  const [width, setWidth] = useState(() => {
    try {
      const saved = Number(localStorage.getItem(storageKey));
      if (Number.isFinite(saved) && saved >= minWidth && saved <= maxWidth) return Math.round(saved);
    } catch {
      // Ignore storage failures in restricted contexts.
    }
    return defaultWidth;
  });
  const [resizing, setResizing] = useState(false);

  const update = useCallback((next) => {
    setWidth((current) => {
      const resolved = clamp(typeof next === "function" ? next(current) : next);
      try {
        localStorage.setItem(storageKey, String(resolved));
      } catch {
        // Ignore storage failures.
      }
      return resolved;
    });
  }, [clamp, storageKey]);

  const reset = useCallback(() => update(defaultWidth), [defaultWidth, update]);

  return { width, setWidth: update, reset, resizing, setResizing, minWidth, maxWidth };
}

export function ResizeHandle({ side, width, minWidth, maxWidth, onChange, onReset, onResizingChange, onOpenChange, label = tr("拖动调整面板宽度") }) {
  useT();
  const dragState = useRef(null);

  const startDrag = (event) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    dragState.current = { startX: event.clientX, startWidth: width, pointerId: event.pointerId, folded: false, settleUntil: 0 };
    onResizingChange?.(true);
    document.body.classList.add("is-resizing-pane");
  };

  const moveDrag = (event) => {
    const state = dragState.current;
    if (!state || event.pointerId !== state.pointerId) return;
    const delta = event.clientX - state.startX;
    const next = side === "left" ? state.startWidth + delta : state.startWidth - delta;
    if (onOpenChange) {
      if ((state.folded && next >= state.startWidth) || (!state.folded && next <= state.startWidth / 2)) {
        state.folded = !state.folded;
        state.settleUntil = performance.now() + 270;
        onChange(state.startWidth);
        onResizingChange?.("snap");
        onOpenChange(!state.folded);
      }
      if (state.folded || performance.now() < state.settleUntil) return;
      onResizingChange?.(true);
    }
    onChange(next);
  };

  const endDrag = (event) => {
    const state = dragState.current;
    if (!state || event.pointerId !== state.pointerId) return;
    dragState.current = null;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    onResizingChange?.(false);
    document.body.classList.remove("is-resizing-pane");
  };

  return (
    <div
      role="separator"
      tabIndex={0}
      aria-orientation="vertical"
      aria-label={label}
      aria-valuemin={minWidth}
      aria-valuemax={maxWidth}
      aria-valuenow={width}
      title={tr("拖动调整宽度 · 双击复位")}
      className="panel-resize-handle"
      data-side={side}
      onPointerDown={startDrag}
      onPointerMove={moveDrag}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
      onDoubleClick={onReset}
      onKeyDown={(event) => {
        const step = event.shiftKey ? 32 : 16;
        if (event.key === "ArrowLeft") {
          event.preventDefault();
          onChange(side === "left" ? width - step : width + step);
        } else if (event.key === "ArrowRight") {
          event.preventDefault();
          onChange(side === "left" ? width + step : width - step);
        } else if (event.key === "Home") {
          event.preventDefault();
          onReset();
        }
      }}
    />
  );
}

export function SidebarToggle({ id, open, triggerRef, onClick }) {
  useT();
  const label = open ? tr("收起会话侧栏") : tr("展开会话侧栏");
  return <button type="button" className="icon-button panel-toggle" ref={triggerRef}
    aria-expanded={open} aria-controls={id} aria-label={label} title={label} onClick={onClick}>
    <PanelLeft size={19} weight={open ? "duotone" : "regular"} />
  </button>;
}

export function WorkspaceScrim({ visible, onClick }) {
  useT();
  return <button type="button" className="sidebar-scrim" data-visible={visible}
    aria-label={tr("关闭侧栏抽屉")} aria-hidden={!visible} inert={!visible} tabIndex={-1} onClick={onClick} />;
}

export default function WorkspacePanel({
  id, side, open, modal, title, label, className, triggerRef, onClose, resize, onOpenChange, singleToggle = false, inert = false, children,
}) {
  useT();
  const closeButton = useRef(null);
  const closeLabel = side === "left" ? tr("收起会话侧栏") : tr("收起{0}", [label]);

  useEffect(() => {
    if (open && modal) closeButton.current?.focus({ preventScroll: true });
  }, [modal, open]);

  const dismiss = () => {
    onClose();
    requestAnimationFrame(() => triggerRef.current?.focus({ preventScroll: true }));
  };

  return <div className="workspace-panel-slot" data-side={side} data-expanded={open} inert={inert}>
    <aside id={id} className={`workspace-panel ${className}`} aria-label={label}
      aria-hidden={!open} inert={!open} role={modal && open ? "dialog" : undefined}
      aria-modal={modal && open ? true : undefined} onKeyDown={(event) => {
        if (event.defaultPrevented || !event.currentTarget.contains(event.target)) return;
        if (event.key === "Escape") {
          event.stopPropagation();
          dismiss();
        } else if (modal && event.key === "Tab") {
          const items = [...event.currentTarget.querySelectorAll("button, input, textarea, summary, a[href], [tabindex='0']")]
            .filter((item) => item.tabIndex >= 0 && !item.disabled && !item.closest("[inert]") && item.getClientRects().length);
          const destination = event.shiftKey ? items.at(-1) : items[0];
          const boundary = event.shiftKey ? items[0] : items.at(-1);
          if (destination && event.target === boundary) {
            event.preventDefault();
            destination.focus();
          }
        }
      }}>
      <header className="workspace-panel-heading">
        {title}
        {(!singleToggle || modal) && <button type="button" className="icon-button panel-dismiss" ref={closeButton} title={closeLabel}
          aria-label={closeLabel} onClick={dismiss}><X size={17} /></button>}
      </header>
      {children}
    </aside>
    {!modal && resize && (open || resize.resizing) && (
      <ResizeHandle
        side={side}
        width={resize.width}
        minWidth={resize.minWidth}
        maxWidth={resize.maxWidth}
        onChange={resize.setWidth}
        onReset={resize.reset}
        onResizingChange={resize.setResizing}
        onOpenChange={onOpenChange}
        label={tr("拖动调整{0}宽度", [label])}
      />
    )}
  </div>;
}
