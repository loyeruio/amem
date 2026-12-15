import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n/index.js";
import { drawShareArtwork, drawShareCard, loadShareCardImages, SHARE_HEIGHT, SHARE_WIDTH } from "./profileShareCanvas.js";
import { foilFromSeed } from "./profileShareFoil.js";

export default function FirstImpression({ hasSessions, modelReady, onSettings, onGenerate, blocked }) {
  const { t, language } = useT();
  const zh = language === "zh-CN";
  const canvas = useRef(null);
  const [copied, setCopied] = useState("");
  const prompt = zh
    ? "请根据咱俩实际聊过的事，用第一人称写一句你对我的印象。有把握就附一个 MBTI 协作类型，没把握可以不填。一起给我确认后，用 Amem 的 memory_submit_impression 保存，类型填 mbti_code。如果没加载这个工具，提醒我重连 MCP。"
    : "Write one first-person impression based on our actual conversation. Include a tentative collaboration mbti_code only if supported. Show both together. After my approval use Amem memory_submit_impression. Ask me to reconnect if the tool is absent.";
  useEffect(() => {
    const review = { agent: "codex", role: zh ? "示例卡片" : "Example card",
      quote: zh ? "我记得你问我，第一次打开的人，能看出下一步点哪儿吗？" :
        "You asked me if someone opening the page for the first time would know where to click.",
      archetype: { code: "ENFP", title: zh ? "习惯替别人试一次" : "Tries it from another angle" } };
    let disposed = false;
    loadShareCardImages({ agents: [], reviews: [review], rules: [] }).then(images => {
      if (disposed) return;
      const artwork = document.createElement("canvas");
      artwork.width = SHARE_WIDTH * 2;
      artwork.height = SHARE_HEIGHT * 2;
      const foil = foilFromSeed("48f78370af0e3f8b3d5f51170445f669", review.agent);
      drawShareArtwork(artwork, "foil", "impressions", { review, images, t, language, generated: zh ? "示例" : "Example" }, foil);
      drawShareCard(canvas.current, "foil", artwork, { pitch: 0, yaw: 0 }, foil, review);
    }).catch(() => { if (canvas.current) canvas.current.hidden = true; });
    return () => { disposed = true; };
  }, [language, t, zh]);
  return <div className="persona-card first-impression">
    <canvas width={SHARE_WIDTH * 2} height={SHARE_HEIGHT * 2} ref={canvas} role="img"
      aria-label={zh ? "协作类型卡示例，非个人结果" : "Illustrative card only"} />
    <div>
      <small>{zh ? "示例 · 仅供预览" : "Example · preview only"}</small>
      <h3>{zh ? "拿到你的第一张印象卡" : "Get your first impression card"}</h3>
      <p>{zh ? "把这句话发给已接入 MCP 的 Agent。它可以署名写短评，选填 MBTI 协作类型。无需在 Amem 配模型。" :
        "An Agent connected via MCP can sign a card with an optional MBTI style. No Amem model required."}</p>
      <button type="button" className="primary-button" onClick={async () => {
        try { await navigator.clipboard.writeText(prompt); setCopied("done"); }
        catch { setCopied("manual"); }
      }}>{copied === "done" ? t("Copied") : t("Copy prompt for my agent")}</button>
      {copied === "manual" && <p>{prompt}</p>}
      <button type="button" className="text-button" onClick={() => onSettings("mcp")}>
        {zh ? "接入 MCP" : "Connect MCP"}</button>
      <p className="first-alternative">{zh ? "想看综合画像？先确认本机能读到会话，再用语言模型整理。" :
        "For a combined portrait, use a language model on readable local history."}</p>
      {modelReady && hasSessions ? <button type="button" className="secondary-button" disabled={!!blocked}
        onClick={event => onGenerate(event)}>{zh ? "预览生成用量" : "Preview usage"}</button> :
        <button type="button" className="secondary-button" onClick={() => onSettings(hasSessions ? "models" : "sources")}>
          {hasSessions ? t("Configure model") : t("Agent sources")}</button>}
    </div>
  </div>;
}
