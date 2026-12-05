import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { ProviderAccount } from "@/core/provider-accounts";
import { providerReferencesSchema, type ModelBinding } from "@/core/provider-references";

const emptyBindings: ModelBinding[] = [];
const bindingsSchema = providerReferencesSchema.pick({ bindings: true });

export function useProviderReferences(accounts: ProviderAccount[], ready: boolean) {
  const [bindings, setBindings] = useState(emptyBindings);
  const [settledAccounts, setSettledAccounts] = useState<ProviderAccount[] | null>(null);
  useEffect(() => {
    if (!ready) return;
    let active = true; let request = 0;
    const disposers: (() => void)[] = [];
    const refresh = async () => {
      const version = ++request;
      try {
        const next = bindingsSchema.parse(await invoke("get_provider_model_references"));
        if (active && version === request) setBindings(next.bindings);
      } catch {
        // Keep confirmed bindings available when a refresh fails.
      } finally {
        if (active && version === request) setSettledAccounts(accounts);
      }
    };
    void Promise.all(["provider-model-bindings:changed", "agent-models:changed", "chat-agent-models:changed", "workflow-catalog:changed"].map(event => listen(event, () => { if (active) void refresh(); }).then(stop => { if (active) disposers.push(stop); else stop(); }))).then(() => { if (active) void refresh(); }).catch(() => { if (active) void refresh(); });
    return () => { active = false; disposers.forEach(stop => stop()); };
  }, [accounts, ready]);
  return { bindings, loading: settledAccounts !== accounts };
}
