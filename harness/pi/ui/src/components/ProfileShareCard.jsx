import { useEffect, useMemo, useRef, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { Check, Copy, History, X } from "../icons.js";
import { DownloadSimpleIcon } from "@phosphor-icons/react/dist/csr/DownloadSimple";
import { ShuffleIcon } from "@phosphor-icons/react/dist/csr/Shuffle";
import { useT } from "../i18n/index.js";
import { daemonRequest } from "../api.js";
import OptionMenu from "./OptionMenu.jsx";
import ProfileCardDeck from "./ProfileCardDeck.jsx";
import { harnessBrand } from "./harnessBrands.js";
import ShareCardPreview, { FRONT_POSE } from "./ShareCardPreview.jsx";
import { drawShareArtwork, drawShareCard, loadShareCardImages, SHARE_HEIGHT, SHARE_SCALE, SHARE_WIDTH } from "./profileShareCanvas.js";
import { foilFromSeed } from "./profileShareFoil.js";

const FOIL_PATH = "/v1/personal/share-foil";
const SHARE_SKIN_KEY = "amem-share-skin";
const FOIL_SEED = /^[0-9a-f]{32}$/;

function pngBlob(theme, mode, data, pose, finish) {
  return new Promise((resolve, reject) => {
    const createCanvas = () => Object.assign(document.createElement("canvas"), {
      width: SHARE_WIDTH * SHARE_SCALE, height: SHARE_HEIGHT * SHARE_SCALE,
    });
    const artwork = createCanvas();
    drawShareArtwork(artwork, theme, mode, data, finish);
    const canvas = createCanvas();
    drawShareCard(canvas, theme, artwork, pose, finish, mode === "impressions" ? data.review : null);
    canvas.toBlob((blob) => {
      if (blob) resolve(blob);
      else reject(new Error("PNG encoding failed"));
    }, "image/png");
  });
}

export default function ProfileShareCard({ data, initialMode, initialReviewKey, onClose, triggerRef }) {
  const { t, language } = useT();
  const [selection, setSelection] = useState(() => {
    try {
      const saved = localStorage.getItem(SHARE_SKIN_KEY);
      return saved === "light" || saved === "dark" || FOIL_SEED.test(saved ?? "") ? saved : null;
    } catch {
      return null;
    }
  });
  const [supply, setSupply] = useState(null);
  const [drawError, setDrawError] = useState(false);
  const [drawing, setDrawing] = useState(false);
  const drawInFlight = useRef(false);
  const supplyRevision = useRef(0);
  const [poses, setPoses] = useState({});
  const [reviewKey, setReviewKey] = useState(initialReviewKey);
  const [images, setImages] = useState(null);
  const [mode, setMode] = useState(initialMode);
  const [includeType, setIncludeType] = useState(true);
  const [feedback, setFeedback] = useState("");
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const skin = selection ?? supply?.cards.at(-1) ?? "light";
  const seed = FOIL_SEED.test(skin) ? skin : null;
  const theme = seed ? "foil" : skin;
  const finish = useMemo(() => foilFromSeed(seed), [seed]);
  const artwork = useMemo(() => {
    const card = (review) => {
      const key = review?.agent ?? (mode === "guidelines" ? "guidelines" : "empty");
      const visible = review && !includeType ? { ...review, archetype: null } : review;
      return { key, finish, data: { ...data, review: visible, images, language, t } };
    };
    return mode === "impressions" && data.reviews.length ? data.reviews.map(card) : [card(null)];
  }, [data, images, language, mode, finish, t, includeType]);
  const active = artwork.find(({ key }) => key === reviewKey) ?? artwork[0];
  const hasType = Boolean(data.reviews.find(review => review.agent === active.key)?.archetype);
  const pose = poses[active.key] ?? FRONT_POSE;
  const ready = Boolean(images && (mode === "guidelines" || active.data.review));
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
          if (saved.cards.length) setSelection((current) => current ?? saved.cards.at(-1));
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
    if (!selection) return;
    try { localStorage.setItem(SHARE_SKIN_KEY, selection); } catch { /* Private browsing can disable storage. */ }
  }, [selection]);

  useEffect(() => {
    let current = true;
    loadShareCardImages(data).then((loaded) => {
      if (current) setImages(loaded);
    });
    return () => { current = false; };
  }, [data]);

  const updateOption = (setter, next) => {
    setFeedback("");
    setCopied(false);
    setter(next);
  };

  const chooseSkin = (next) => {
    updateOption(setSelection, next);
    setPoses({});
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


  const setPose = (key, next) => setPoses((previous) => ({ ...previous, [key]: next }));

  const chooseMode = (next) => {
    updateOption(setMode, next);
  };

  const download = async () => {
    setBusy(true);
    setFeedback("");
    try {
      const blob = await pngBlob(theme, mode, active.data, pose, active.finish);
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      const slug = active.key.toLowerCase().replace(/[^a-z0-9-]+/g, "-");
      link.download = `amem-${slug}-${theme}${seed ? "-" + seed.slice(0, 8) : ""}.png`;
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
      await navigator.clipboard.write([new ClipboardItem({ "image/png": pngBlob(theme, mode, active.data, pose, active.finish) })]);
      setCopied(true);
      setFeedback(t("Image copied"));
    } catch {
      setFeedback(t("Could not copy the image. You can download the PNG."));
    } finally {
      setBusy(false);
    }
  };

  const renderPreview = ({ key, finish, data: cardData }) => {
    const review = cardData.review;
    const name = review && harnessBrand(review.agent).label;
    const description = name ? [
      t("In {0}’s eyes", [name]), review.quote, review.archetype?.code, review.archetype?.title,
    ].filter(Boolean).join(" · ") : t(mode === "guidelines" ? "My AI collaboration guardrails" : "No shareable Agent impressions yet");
    return <ShareCardPreview key={key} data-deck-id={key} data-deck-label={name} theme={theme} finish={finish} mode={mode}
      data={cardData} pose={poses[key] ?? FRONT_POSE} onPoseChange={(next) => setPose(key, next)} label={description} />;
  };

  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="persona-share-backdrop" />
        <Dialog.Content className="persona-share-dialog"
          onOpenAutoFocus={event => {
            event.preventDefault();
            event.target.querySelector(".persona-share-top .persona-icon-button")?.focus({ preventScroll: true });
          }}
          onCloseAutoFocus={(event) => { event.preventDefault(); triggerRef.current?.focus({ preventScroll: true }); }}>
          <header className="persona-share-top">
            <div>
              <Dialog.Title>{t("Share cards")}</Dialog.Title>
              <Dialog.Description>{t("Portrait PNG · 4:5 · 1440 × 1800")}</Dialog.Description>
            </div>
            {mode === "impressions" && active.data.review && (hasType ?
              <button type="button" className="share-type-switch" role="switch" aria-checked={includeType}
                aria-label={language === "zh-CN" ? "分享卡显示 MBTI" : "Show MBTI on share cards"}
                disabled={busy} onClick={() => updateOption(setIncludeType, !includeType)}>
                MBTI <span aria-hidden="true" />
              </button> :
              <span className="share-no-type" role="status" tabIndex={0}>
                {language === "zh-CN" ? "暂无 MBTI" : "No MBTI"}
                <span>{language === "zh-CN"
                  ? "这位 AI 没有留下可用的类型判断。重新提炼此卡时会再看会话依据，依据不足时仍会留空。"
                  : "This AI has no usable type estimate. Refresh its card to check the evidence again. With too little evidence, the type stays blank."}</span>
              </span>)}
            <Dialog.Close asChild>
              <button type="button" className="persona-icon-button" aria-label={t("Close")}><X size={19} /></button>
            </Dialog.Close>
          </header>
          <div className="persona-share-body">
            <div className="persona-preview-stage" data-skin={theme} data-foil-dark={active.finish?.dark || undefined}
              style={active.finish ? { "--foil-stage": active.finish.base } : undefined}>
              {mode === "impressions" ? <ProfileCardDeck wheel label={t("Agent impressions")} selectedId={active.key}
                onSelect={(key) => updateOption(setReviewKey, key)}>
                {artwork.map(renderPreview)}
              </ProfileCardDeck> : renderPreview(active)}
              {theme === "foil" && <div className="persona-preview-tools">
                <span>{t(artwork.length > 1 ? "Scroll to flip · drag to tilt" : "Drag to tilt · arrow keys also work")}</span>
                <button type="button" className="persona-icon-button" title={t("Reset angle")} aria-label={t("Reset angle")}
                  disabled={!pose.pitch && !pose.yaw} onClick={() => setPose(active.key, FRONT_POSE)}>
                  <History size={16} aria-hidden="true" />
                </button>
              </div>}
            </div>
            <div className="persona-share-toolbar">
              <div className="persona-share-selects">
                <OptionMenu menuClassName="persona-share-menu" label={t("Card content")} value={mode}
                  options={[
                    { value: "impressions", label: t("AI eyes on me") },
                    { value: "guidelines", label: t("My AI collaboration guardrails") },
                  ]} onChange={chooseMode} />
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
