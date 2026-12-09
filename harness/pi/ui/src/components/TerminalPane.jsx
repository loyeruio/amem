import { forwardRef, useEffect, useImperativeHandle, useRef } from "react";
import { useXTerm } from "react-xtermjs";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";

const XTERM_OPTIONS = {
  cursorBlink: true,
  fontFamily: '"Cascadia Code", "Consolas", monospace',
  fontSize: 12,
  scrollback: 3000,
  theme: { background: "#09111f", foreground: "#cbd5e1" },
};

const TerminalPane = forwardRef(function TerminalPane(_props, forwardedRef) {
  const containerRef = useRef(null);
  const fitRef = useRef(null);
  const { instance, ref } = useXTerm({ options: XTERM_OPTIONS });

  useImperativeHandle(forwardedRef, () => ({
    write: (text) => instance?.write(text),
    writeln: (text) => instance?.writeln(text),
    clear: () => instance?.clear(),
    focus: () => instance?.focus(),
  }), [instance]);

  useEffect(() => {
    if (!instance || !containerRef.current) return undefined;
    const fit = new FitAddon();
    fitRef.current = fit;
    instance.loadAddon(fit);
    const fitTerminal = () => {
      if (containerRef.current?.clientWidth) fit.fit();
    };
    const observer = new ResizeObserver(fitTerminal);
    observer.observe(containerRef.current);
    fitTerminal();
    return () => {
      observer.disconnect();
      fit.dispose();
      fitRef.current = null;
    };
  }, [instance]);

  return <div className="terminal-mount" ref={containerRef}><div ref={ref} /></div>;
});

export default TerminalPane;
