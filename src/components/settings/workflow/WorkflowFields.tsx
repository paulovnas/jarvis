import { useId } from "react";
import { Label } from "@/components/ui/label";
import { Select, SelectTrigger, SelectValue, SelectContent, SelectItem } from "@/components/ui/select";


export function ChoiceField({ label, value, options, onChange, disabled = false }: { label: string; value: string; options: { value: string; label: string }[]; onChange: (value: string) => void; disabled?: boolean }) {
  const id = useId();
  return <div className="min-w-0 space-y-1.5"><Label htmlFor={id} className="text-xs">{label}</Label><Select value={value} onValueChange={next => { if (next !== null) onChange(next); }} disabled={disabled} items={options}>
    <SelectTrigger id={id} className="w-full cursor-pointer text-xs"><SelectValue /></SelectTrigger><SelectContent>{options.map(option => <SelectItem key={option.value} value={option.value} className="cursor-pointer text-xs">{option.label}</SelectItem>)}</SelectContent>
  </Select></div>;
}
