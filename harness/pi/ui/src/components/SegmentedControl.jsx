import * as ToggleGroup from "@radix-ui/react-toggle-group";

export default function SegmentedControl({ label, value, items, onChange, className = "" }) {
  const active = items.findIndex((item) => item.value === value);
  return <ToggleGroup.Root type="single" value={value} className={`segmented-control ${className}`}
    aria-label={label} style={{ "--segments": items.length, "--active-segment": Math.max(active, 0) }}
    onValueChange={(next) => { if (next) onChange(next); }}>
    {items.map(({ value: key, label: text, icon: Icon }) => <ToggleGroup.Item key={key} value={key}>
      {Icon && <Icon size={15} />}{text}
    </ToggleGroup.Item>)}
  </ToggleGroup.Root>;
}
