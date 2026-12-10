import * as Menu from "@radix-ui/react-dropdown-menu";
import { Check, ChevronDown } from "../icons.js";

export default function OptionMenu({ label, value, options, onChange, placeholder, disabled, icon: Icon, className = "", menuClassName = "" }) {
  const selected = options.find((option) => option.value === value);
  return <div className={`option-menu ${className}`}>
    <Menu.Root modal={false}>
      <Menu.Trigger asChild>
        <button type="button" className="option-trigger" aria-label={label} disabled={disabled}>
          {Icon && <Icon size={15} />}
          <span>{selected?.label ?? placeholder ?? options[0]?.label}</span>
          <ChevronDown size={13} />
        </button>
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content className={("option-list " + menuClassName).trim()} aria-label={label} align="start" sideOffset={5} collisionPadding={8}>
          <Menu.RadioGroup value={value} onValueChange={onChange}>
            {options.map((option) => <Menu.RadioItem value={option.value} className="option-item" key={option.value}>
              <span>{option.label}</span>
              {option.meta != null && <small>{option.meta}</small>}
              <Menu.ItemIndicator className="option-check" forceMount><Check size={13} /></Menu.ItemIndicator>
            </Menu.RadioItem>)}
          </Menu.RadioGroup>
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  </div>;
}
