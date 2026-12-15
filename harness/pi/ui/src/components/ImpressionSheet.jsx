import { useId, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { ChevronDown, X } from "../icons.js";
import { useT } from "../i18n/index.js";

export function PortraitDetails({ children }) {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  const id = useId();
  return <div className="persona-summary-details">
    <button type="button" aria-controls={id} aria-expanded={open} onClick={() => setOpen(!open)}>
      {t(open ? "Collapse portrait" : "Read the full portrait")}<ChevronDown size={14} aria-hidden="true" />
    </button>
    <div id={id} className="portrait-reveal" inert={!open || undefined}>
      <div className="portrait-reading">{children}</div>
    </div>
  </div>;
}

export function ImpressionSheet({ trigger, title, lead, children, onOpenSource }) {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  const goToSource = source => {
    setOpen(false);
    onOpenSource?.(source);
  };
  return <Dialog.Root open={open} onOpenChange={setOpen}>
    <Dialog.Trigger asChild>{trigger}</Dialog.Trigger>
    <Dialog.Portal>
      <Dialog.Overlay className="impression-veil" />
      <Dialog.Content className="impression-sheet" data-deck-native-scroll=""
        onOpenAutoFocus={event => {
          event.preventDefault();
          event.target.focus({ preventScroll: true });
        }}>
        <header>
          <Dialog.Title>{title}</Dialog.Title>
          <Dialog.Close className="persona-icon-button" aria-label={t("Close")}><X size={18} /></Dialog.Close>
        </header>
        <div className="impression-scroll">
          <Dialog.Description className="impression-lead">{lead}</Dialog.Description>
          {children(goToSource)}
        </div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
