import { useEffect, useLayoutEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { Check, Copy, X } from "../icons.js";
import { useT } from "../i18n/index.js";
import SegmentedControl from "./SegmentedControl.jsx";
import ShareCardPreview, { FRONT_POSE } from "./ShareCardPreview.jsx";
import { drawShareArtwork, drawShareCard, loadShareCardImages } from "./profileShareCanvas.js";

function pngBlob(artwork, theme, pose) {
  return new Promise((resolve, reject) => {
    if (!artwork) {
      reject(new Error("Preview is unavailable"));
      return;
    }
    const canvas = document.createElement("canvas");
    canvas.width = artwork.width;
    canvas.height = artwork.height;
    drawShareCard(canvas, theme, artwork, pose);
    canvas.toBlob((blob) => {
      if (blob) resolve(blob);
      else reject(new Error("PNG encoding failed"));
    }, "image/png");
  });
}

export default function ProfileShareCard({ data, initialMode, onClose, triggerRef }) {
  const { t, language } = useT();
  const [canvas, setCanvas] = useState(null);
  const [theme, setTheme] = useState("foil");
  const [foilPose, setFoilPose] = useState(FRONT_POSE);
  const [images, setImages] = useState(null);
  const [mode, setMode] = useState(initialMode);
  const [feedback, setFeedback] = useState("");
  const [copied, setCopied] = useState(false);
  const [ready, setReady] = useState(false);
  const [busy, setBusy] = useState(false);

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
      drawShareArtwork(canvas, theme, mode, { ...data, images, language, t });
      setReady(true);
    } catch {
      setReady(false);
      setFeedback(t("Could not render the share card."));
    }
  }, [canvas, theme, mode, data, images, language, t]);

  const updateOption = (setter, next) => {
    setFeedback("");
    setCopied(false);
    setter(next);
  };

  const download = async () => {
    setBusy(true);
    setFeedback("");
    try {
      const blob = await pngBlob(canvas, theme, foilPose);
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      link.download = "amem-" + (mode === "impressions" ? "persona" : "guidelines") + "-" + theme + ".png";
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
      await navigator.clipboard.write([new ClipboardItem({ "image/png": pngBlob(canvas, theme, foilPose) })]);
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
            <ShareCardPreview theme={theme} canvasRef={setCanvas} pose={foilPose} onPoseChange={setFoilPose}
              label={t(mode === "impressions" ? "AI eyes on me" : "My AI collaboration guardrails")} />
            <div className="persona-share-settings">
              <fieldset>
                <legend>{t("Card content")}</legend>
                <SegmentedControl label={t("Card content")} className="persona-share-options" value={mode}
                  onChange={(next) => updateOption(setMode, next)} items={[
                    { value: "impressions", label: t("AI eyes on me") },
                    { value: "guidelines", label: t("My AI collaboration guardrails") },
                  ]} />
              </fieldset>
              <fieldset>
                <legend>{t("Card theme")}</legend>
                <SegmentedControl label={t("Card theme")} className="persona-share-options persona-skin-options" value={theme}
                  onChange={(next) => updateOption(setTheme, next)} items={[
                    { value: "light", label: t("Editorial Light") },
                    { value: "dark", label: t("Obsidian Dark") },
                    { value: "foil", label: t("Pearlescent Foil") },
                  ]} />
              </fieldset>
              <div className="persona-share-buttons">
                <button type="button" className="primary-button" disabled={!ready || busy} onClick={download}>
                  {t("Download PNG · 2×")}
                </button>
                <button type="button" className="secondary-button" disabled={!ready || busy} onClick={copy}>
                  {copied ? <Check size={15} /> : <Copy size={15} />}{copied ? t("Image copied") : t("Copy image")}
                </button>
              </div>
              {feedback && <p className={copied ? "persona-share-announcement" : "persona-share-feedback"} role="status">{feedback}</p>}
            </div>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
