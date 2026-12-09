import { tr, useT } from "../i18n/index.js";
import { BookOpen, Terminal } from "../icons.js";
import SegmentedControl from "./SegmentedControl.jsx";

const modes = [
  { value: "memory", get label() { return tr("问答"); }, icon: BookOpen },
  { value: "execution", get label() { return tr("执行"); }, icon: Terminal },
];

export default function DeskMode({ value, onChange }) {
  useT();
  return <SegmentedControl className="desk-mode" label={tr("对话模式")} value={value} items={modes} onChange={onChange} />;
}
