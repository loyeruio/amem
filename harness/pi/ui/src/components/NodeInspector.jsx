import { currentLanguage, tr, useT } from "../i18n/index.js";
import { useState } from "react";
import { daemonRequest } from "../api.js";
import { X } from "../icons.js";
import { WikiNodePreview } from "./WikiBrowser.jsx";
import MemoryCard from "./MemoryCard.jsx";
import ContentActions from "./ContentActions.jsx";

const shortId = (id) => (id.length > 25 ? `${id.slice(0, 12)}…${id.slice(-8)}` : id);
const dateLabel = (timestamp) => timestamp ? new Date(timestamp * 1000).toLocaleString(currentLanguage()) : tr("持续有效");

export default function NodeInspector({ node, onClose, onMutated, onContentChange, onOpenSource, machineName }) {
  useT();
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState("");

  if (!node) {
    return null;
  }
  if (node.node_type === "wiki" && node.slug) {
    return <WikiNodePreview node={node} onClose={onClose} onOpenSource={onOpenSource}
      onContentChange={onContentChange} revision={node.label} />;
  }

  const rawId = node.id.slice(node.node_type.length + 1);

  const reinforce = async (signal) => {
    setBusy(true);
    setFeedback("");
    try {
      const result = await daemonRequest("/v1/reinforce", {
        method: "POST",
        body: {
          target_type: node.node_type,
          target_id: rawId,
          signal,
          source_agent: "pi-observatory",
        },
      });
      setFeedback(tr("已{0}：新基线 {1}，更新 {2} 条边", [signal === "positive" ? tr("增强") : tr("削弱"), result.new_base_activation.toFixed(3), result.updated_edges]));
      onMutated?.();
    } catch (cause) {
      setFeedback(cause.message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="node-inspector expanded">
      <div className="inspector-heading"><strong>{tr("节点详情")}</strong><div className="content-edit-buttons">
        {node.node_type === "memory" && <ContentActions kind="memory" id={rawId} title={node.label} onChange={onContentChange} />}
        <button className="icon-button" onClick={onClose} aria-label={tr("关闭节点详情")}><X size={15} /></button>
      </div></div>
      {node.node_type === "memory" ? <MemoryCard key={node.id} id={rawId} value={node.label} compact /> : null}
      {node.node_type !== "memory" ? <b>{node.label}</b> : null}
      <code>{shortId(node.id)}</code>
      <div className="inspector-facts"><span>{node.layer}</span><span>{tr("连接度")} {node.degree}</span><span>{tr("基线")} {node.base_activation.toFixed(3)}</span></div>
      {node.source_agent ? <small>{tr("来源 Agent：")}{node.source_agent}</small> : null}
      {machineName ? <small>{tr("来源机器：")}{machineName}</small> : null}
      {node.node_type === "memory" ? (
        <small>{tr("有效窗口：")}{dateLabel(node.valid_from)} → {node.valid_to ? dateLabel(node.valid_to) : tr("现在")}</small>
      ) : null}
      {["memory", "wiki"].includes(node.node_type) ? (
        <div className="inspector-actions">
          <button disabled={busy} onClick={() => reinforce("positive")}>{tr("↑ 增强")}</button>
          <button disabled={busy} onClick={() => reinforce("negative")}>{tr("↓ 削弱")}</button>
        </div>
      ) : null}
      {feedback ? <p className="inspector-feedback">{feedback}</p> : null}
    </div>
  );
}
