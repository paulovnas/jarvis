import { useState, useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Palette } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/TextInput";
import { Label } from "@/components/ui/label";
import { accentInk, applyBrandAccent, BRAND_ACCENTS, getBrandAccent, subscribeToBrandAccent } from "@/core/brand-accent";

export function AppearanceSettings() {
  const accent = useSyncExternalStore(subscribeToBrandAccent, getBrandAccent);
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");

  async function save(color: string) {
    setSaving(true);
    setError("");
    try {
      applyBrandAccent(await invoke<string>("save_accent_color", { color }));
      setDraft(null);
    } catch {
      setError("Não foi possível salvar a cor de destaque.");
    } finally {
      setSaving(false);
    }
  }

  return <section id="app-appearance" tabIndex={-1} aria-labelledby="app-appearance-title" className="space-y-3">
    <h2 id="app-appearance-title" className="settings-section-title"><Palette aria-hidden="true" className="size-4" />Aparência</h2>
    <Card size="sm" className="settings-group">
      <div className="settings-row">
        <div className="settings-row-copy">
          <h3 className="text-sm font-medium">Cor de destaque</h3>
          <p className="mt-1 text-xs leading-5 text-muted-foreground">Muda o logo da barra superior, a seleção e os controles do Mutira.</p>
        </div>
        <div className="settings-row-control w-full flex-col items-start sm:w-64 sm:items-end">
          <div role="group" aria-label="Cores de destaque" className="flex flex-wrap gap-1.5">
            {BRAND_ACCENTS.map(([label, color]) => <Button key={color} type="button" variant="outline" size="icon-sm"
              className="cursor-pointer rounded-full p-1 aria-pressed:border-primary" aria-label={label} title={label}
              aria-pressed={accent === color} disabled={saving} onClick={() => void save(color)}>
              <span className="grid size-full place-items-center rounded-full" style={{ backgroundColor: color, color: accentInk(color) }}>
                {accent === color && <Check aria-hidden="true" className="size-3.5" />}
              </span>
            </Button>)}
          </div>
          <form className="flex items-center gap-2" onSubmit={event => { event.preventDefault(); if (draft && accent !== draft) void save(draft); }}>
            <Label htmlFor="app-accent-custom" className="cursor-pointer text-xs">Cor personalizada</Label>
            <Input id="app-accent-custom" type="color" className="h-7 w-9 shrink-0 cursor-pointer px-1 py-0.5"
              value={draft ?? accent} disabled={saving} onChange={event => setDraft(event.target.value)} />
            {draft && draft !== accent && <Button type="submit" size="sm" className="h-7 cursor-pointer" disabled={saving}>Aplicar</Button>}
          </form>
          {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
        </div>
      </div>
    </Card>
  </section>;
}
