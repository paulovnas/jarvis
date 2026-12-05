import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { artifactChangeSchema, type Artifact } from "@/core/artifacts";

export type ArtifactTab = { artifact: Artifact; revision?: number };

export function useArtifactWorkspace(conversationId: string, projectId: string | undefined, cache: Map<string, ArtifactTab[]>) {
  const key = projectId ?? conversationId;
  const [tabs, setTabs] = useState<ArtifactTab[]>(() => cache.get(key) ?? []);
  const [activeId, select] = useState<string | null>(null);
  const [libraryRevision, setLibraryRevision] = useState(0);

  useEffect(() => {
    if (tabs.length) cache.set(key, tabs);
    else cache.delete(key);
  }, [cache, key, tabs]);

  const open = useCallback((artifact: Artifact, revision?: number) => {
    setTabs(current => {
      const existing = current.find(tab => tab.artifact.id === artifact.id);
      if (!existing) return [...current, { artifact, revision }];
      const latest = existing.artifact.revision > artifact.revision ? existing.artifact : artifact;
      return current.map(tab => tab === existing ? { artifact: latest, revision } : tab);
    });
    select(artifact.id);
  }, []);

  const close = useCallback((id: string) => {
    setTabs(current => current.filter(tab => tab.artifact.id !== id));
    select(active => active === id ? null : active);
  }, []);

  useEffect(() => {
    let mounted = true;
    const subscription = listen<unknown>("artifacts:changed", ({ payload }) => {
      if (!mounted) return;
      const event = artifactChangeSchema.safeParse(payload);
      if (!event.success) return;
      const { conversationId: source, projectId: group, artifact, saved, open: reveal } = event.data;
      const current = source === conversationId;
      if (!current && (!projectId || projectId !== group)) return;
      if (saved) {
        setLibraryRevision(revision => revision + 1);
        setTabs(currentTabs => currentTabs.map(tab => tab.artifact.id === artifact.id && tab.artifact.revision < artifact.revision ? { ...tab, artifact } : tab));
      }
      if (current && reveal) open(artifact, saved ? undefined : artifact.revision);
    });
    return () => { mounted = false; void subscription.then(stop => stop()).catch(() => {}); };
  }, [conversationId, open, projectId]);

  return { conversationId, tabs, activeId, libraryRevision, select, open, close };
}

export type ArtifactWorkspaceController = ReturnType<typeof useArtifactWorkspace>;
