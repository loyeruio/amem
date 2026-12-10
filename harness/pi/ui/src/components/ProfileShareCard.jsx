import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { Check, Copy, X } from "../icons.js";
import { DownloadSimpleIcon } from "@phosphor-icons/react/dist/csr/DownloadSimple";
import { ShuffleIcon } from "@phosphor-icons/react/dist/csr/Shuffle";
import { useT } from "../i18n/index.js";
import { daemonRequest } from "../api.js";
import OptionMenu from "./OptionMenu.jsx";
import ShareCardPreview, { FRONT_POSE } from "./ShareCardPreview.jsx";
import { drawShareArtwork, drawShareCard, loadShareCardImages } from "./profileShareCanvas.js";
import { foilFromSeed } from "./profileShareFoil.js";

const FOIL_PATH = "/v1/personal/share-foil";

function pngBlob(artwork, theme, pose, finish) {
  return new Promise((resolve, reject) => {
    if (!artwork) {
      reject(new Error("Preview is unavailable"));
      return;
    }
    const canvas = document.createElement("canvas");
    canvas.width = artwork.width;
    canvas.height = artwork.height;
    drawShareCard(canvas, theme, artwork, pose, finish);
    canvas.toBlob((blob) => {
      if (blob) resolve(blob);
      else reject(new Error("PNG encoding failed"));
    }, "image/png");
  });
}

export default function ProfileShareCard({ data, initialMode, onClose, triggerRef }) {
  const { t, language } = useT();
  const [canvas, setCanvas] = useState(null);
  const [selection, setSelection] = useState(null);
  const [supply, setSupply] = useState(null);
  const [drawError, setDrawError] = useState(false);
  const [drawing, setDrawing] = useState(false);
  const drawInFlight = useRef(false);
  const supplyRevision = useRef(0);
  const [foilPose, setFoilPose] = useState(FRONT_POSE);
  const [images, setImages] = useState(null);
  const [mode, setMode] = useState(initialMode);
  const [feedback, setFeedback] = useState("");
  const [copied, setCopied] = useState(false);
  const [ready, setReady] = useState(false);
  const [busy, setBusy] = useState(false);
  const skin = selection ?? supply?.cards.at(-1) ?? "light";
  const seed = /^(?:[0-9a-f]{32})$/.test(skin) ? skin : null;
  const theme = seed ? "foil" : skin;
  const finish = useMemo(() => foilFromSeed(seed), [seed]);
  const cards = supply?.cards ?? [];
  const selectableCards = seed && !cards.includes(seed) ? [...cards, seed] : cards;

  useEffect(() => {
    let active = true;
    let midnightTimer;
    async function refreshSupply() {
      if (drawInFlight.current) return;
      const revision = ++supplyRevision.current;
      try {
        const saved = await daemonRequest(FOIL_PATH);
        if (active && revision === supplyRevision.current) {
          setSupply(saved);
          setDrawError(false);
        }
      } catch {
        if (active && revision === supplyRevision.current) setDrawError(true);
      }
    }
    function monitorMidnight() {
      const next = new Date();
      next.setHours(24, 0, 0, 150);
      midnightTimer = setTimeout(() => {
        refreshSupply();
        monitorMidnight();
      }, next.getTime() - Date.now());
    }
    refreshSupply();
    monitorMidnight();
    window.addEventListener("focus", refreshSupply);
    return () => {
      active = false;
      clearTimeout(midnightTimer);
      window.removeEventListener("focus", refreshSupply);
    };
  }, []);

  useEffect(() => {
    let current = true;
    loadShareCardImages(data).then((loaded) => {
      if (current) setImages(loaded);
    });
    return () => { current = false; };
  }, [data]);

  useLayoutEffect(() => {
    if (!canvas || !images) return;
    try {
      drawShareArtwork(canvas, theme, mode, { ...data, images, language, t }, finish);
      setReady(true);
    } catch {
      setReady(false);
      setFeedback(t("Could not render the share card."));
    }
  }, [canvas, theme, mode, data, images, language, t, finish]);

  const updateOption = (setter, next) => {
    setFeedback("");
    setCopied(false);
    setter(next);
  };

  const chooseSkin = (next) => {
    updateOption(setSelection, next);
    setFoilPose(FRONT_POSE);
  };

  const drawAgain = async () => {
    if (drawInFlight.current || supply?.remaining === 0 || busy) return;
    drawInFlight.current = true;
    ++supplyRevision.current;
    setDrawing(true);
    setDrawError(false);
    try {
      const saved = await daemonRequest(FOIL_PATH, { method: "POST" });
      setSupply(saved);
      if (saved.drawn) chooseSkin(saved.cards.at(-1));
    } catch {
      setDrawError(true);
    } finally {
      drawInFlight.current = false;
      setDrawing(false);
    }
  };

  const drawLabel = supply?.remaining === 0
    ? t("Today’s three foil draws are used")
    : supply ? t("Draw a foil card · {0} left today", [supply.remaining]) : t("Draw a foil card");


  const download = async () => {
    setBusy(true);
    setFeedback("");
    try {
      const blob = await pngBlob(canvas, theme, foilPose, finish);
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      link.download = "amem-" + (mode === "impressions" ? "persona" : "guidelines") + "-" + theme + (seed ? "-" + seed : "") + ".png";
      document.body.append(link);
      link.click();
      link.remove();
      setTimeout(() => URL.revokeObjectURL(url), 30000);
    } catch {
      setFeedback(t("Could not download the PNG."));
    } finally {
      setBusy(false);
    }
  };

  const copy = async () => {
    setBusy(true);
    setFeedback("");
    setCopied(false);
    try {
      if (!navigator.clipboard?.write || typeof ClipboardItem === "undefined") throw new Error("PNG clipboard unavailable");
      await navigator.clipboard.write([new ClipboardItem({ "image/png": pngBlob(canvas, theme, foilPose, finish) })]);
      setCopied(true);
      setFeedback(t("Image copied"));
    } catch {
      setFeedback(t("Could not copy the image. You can download the PNG."));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="persona-share-backdrop" />
        <Dialog.Content className="persona-share-dialog"
          onCloseAutoFocus={(event) => { event.preventDefault(); triggerRef.current?.focus(); }}>
          <header className="persona-share-top">
            <div>
              <Dialog.Title>{t("Export PNG card")}</Dialog.Title>
              <Dialog.Description>{t("Portrait PNG · 4:5 · 1440 × 1800")}</Dialog.Description>
            </div>
            <Dialog.Close asChild>
              <button type="button" className="persona-icon-button" aria-label={t("Close")}><X size={19} /></button>
            </Dialog.Close>
          </header>
          <div className="persona-share-body">
            <ShareCardPreview key={seed ?? "print"} theme={theme} finish={finish} canvasRef={setCanvas} pose={foilPose} onPoseChange={setFoilPose}
              label={t(mode === "impressions" ? "AI eyes on me" : "My AI collaboration guardrails")} />
            <div className="persona-share-toolbar">
              <div className="persona-share-selects">
                <OptionMenu menuClassName="persona-share-menu" label={t("Card content")} value={mode}
                  options={[
                    { value: "impressions", label: t("AI eyes on me") },
                    { value: "guidelines", label: t("My AI collaboration guardrails") },
                  ]} onChange={(next) => updateOption(setMode, next)} />
                <OptionMenu menuClassName="persona-share-menu" label={t("Card theme")} value={skin}
                  options={[
                    ...selectableCards.map((id) => ({ value: id, label: t("Foil · {0}", [id.slice(0, 8).toUpperCase()]) })),
                    { value: "light", label: t("Editorial Light") },
                    { value: "dark", label: t("Obsidian Dark") },
                  ]} onChange={chooseSkin} />
              </div>
              <div className="persona-share-buttons">
                <button type="button" className="persona-icon-button persona-share-draw"
                  title={drawLabel} aria-label={drawLabel} aria-busy={drawing || undefined}
                  disabled={busy || drawing || (!supply && !drawError) || supply?.remaining === 0} onClick={drawAgain}>
                  <ShuffleIcon size={17} aria-hidden="true" />
                  {supply && <span aria-hidden="true">{supply.remaining}/{supply.limit}</span>}
                </button>
                <button type="button" className="persona-icon-button" title={t("Download PNG · 2×")}
                  aria-label={t("Download PNG · 2×")} disabled={!ready || busy || drawing} onClick={download}>
                  <DownloadSimpleIcon size={17} aria-hidden="true" />
                </button>
                <button type="button" className="persona-icon-button"
                  title={t(copied ? "Image copied" : "Copy image")} aria-label={t(copied ? "Image copied" : "Copy image")}
                  disabled={!ready || busy || drawing} onClick={copy}>
                  {copied ? <Check size={17} aria-hidden="true" /> : <Copy size={17} aria-hidden="true" />}
                </button>
              </div>
            </div>
            {drawError && <p className="persona-share-feedback" role="status">{t("Could not access foil draws. Try again.")}</p>}
            {feedback && <p className={copied ? "persona-share-announcement" : "persona-share-feedback"} role="status">{feedback}</p>}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
