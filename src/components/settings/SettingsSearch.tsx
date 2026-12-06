import { useState } from "react";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from "@/components/ui/command";

export type SettingsSection = "general" | "terminal" | "browser" | "tools" | "providers" | "skills" | "mcps" | "hooks" | "plugins";
export type SettingsDestination = { section: SettingsSection; anchor?: string; label: string; terms?: string };

const destinations: SettingsDestination[] = [
  { section: "general", anchor: "app-appearance", label: "Cor de destaque", terms: "aparência tema logo marca cor verde pera personalizar" },
  { section: "general", anchor: "user-display-name", label: "Seu nome", terms: "perfil usuário identidade nome de exibição apelido marcação grupo" },
  { section: "general", anchor: "operation-mode", label: "Modo de operação", terms: "yolo supervisionado permissões autonomia aprovações" },
  { section: "general", anchor: "close-behavior", label: "Ao fechar a janela", terms: "bandeja sair" },
  { section: "general", anchor: "prevent-sleep", label: "Impedir repouso", terms: "energia suspensão" },
  { section: "general", anchor: "system-notifications", label: "Notificações" },
  { section: "general", anchor: "desktop-companion", label: "Dock dos bots", terms: "atalhos ilha flutuante" },
  { section: "general", anchor: "response-language", label: "Idioma das respostas", terms: "conversas português tradução" },
  { section: "general", anchor: "ask-user-timeout", label: "Tempo para respostas recomendadas", terms: "perguntas perguntar ask user" },
  { section: "general", anchor: "settings-prompt-refinement", label: "Refinar prompt", terms: "editor mensagem melhorar" },
  { section: "general", anchor: "message-predictions", label: "Previsão de mensagens", terms: "sugestões autocomplete" },
  { section: "general", anchor: "settings-global-directory", label: "Pasta de trabalho", terms: "pasta global tarefas sem projeto" },
  { section: "general", anchor: "settings-cleanup", label: "Limpeza de conversas", terms: "histórico armazenamento liberar espaço" },
  { section: "general", anchor: "settings-backup", label: "Backup e restauração", terms: "exportar importar dados recuperação" },
  { section: "terminal", anchor: "terminal-shell", label: "Shell do terminal", terms: "zsh bash executável" },
  { section: "terminal", anchor: "terminal-arguments", label: "Argumentos do terminal" },
  { section: "terminal", anchor: "terminal-font", label: "Fonte do terminal", terms: "aparência tamanho fonte tipografia" },
  { section: "browser", label: "Navegador e extensões", terms: "browser chrome firefox integrado extensão externa" },
  { section: "tools", anchor: "settings-computer", label: "Uso do computador", terms: "controle desktop mouse tela acessibilidade" },
  { section: "tools", anchor: "settings-core", label: "Recursos do Core", terms: "comfyui beads ponytail lsp context7 context-mode verificação atualização" },
  { section: "providers", anchor: "settings-provider-accounts", label: "Contas e modelos", terms: "conectar credenciais api chave chatgpt codex claude muse opencode custom" },
  { section: "providers", anchor: "settings-image_generation", label: "Gerar imagens", terms: "imagem gpt image geração editar foto ilustração" },
  { section: "providers", anchor: "settings-web_search", label: "Web Search", terms: "pesquisa na web busca internet" },
  { section: "providers", anchor: "settings-vision", label: "Vision", terms: "visão ler imagem analisar anexos" },
  { section: "skills", label: "Skills", terms: "instruções especializadas marketplace agents skills" },
  { section: "mcps", label: "Servidores MCP", terms: "servidor integração conectar ferramentas" },
  { section: "hooks", label: "Hooks", terms: "eventos automáticos comandos gatilhos" },
  { section: "plugins", label: "Plugins e marketplaces", terms: "store loja apps pacotes" },
];

const sectionLabels: Record<SettingsSection, string> = {
  general: "Geral", terminal: "Terminal", browser: "Navegador", tools: "Ferramentas",
  providers: "Provedores", skills: "Skills", mcps: "MCPs", hooks: "Hooks", plugins: "Plugins",
};
const commonWords = new Set(["a", "as", "de", "da", "das", "do", "dos", "e", "o", "os", "para"]);

function normalize(value: string) {
  return value.normalize("NFD").replace(/\p{M}/gu, "").toLocaleLowerCase("pt-BR");
}

export function SettingsSearch({ disabled, onNavigate }: { disabled: boolean; onNavigate: (destination: SettingsDestination) => void }) {
  const [query, setQuery] = useState("");
  const [focused, setFocused] = useState(false);
  const terms = normalize(query.trim()).split(/\s+/).filter(term => term && !commonWords.has(term));
  const open = focused && !disabled && terms.length > 0;
  const results = open ? destinations.filter(item => {
    const searchable = normalize(`${item.label} ${sectionLabels[item.section]} ${item.terms ?? ""}`);
    return terms.every(term => searchable.includes(term));
  }) : [];
  return <div className="shrink-0 border-b border-border px-3 py-2 sm:px-5">
    <Command label="Pesquisar configurações" shouldFilter={false} loop onFocus={() => setFocused(true)}
      onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget)) setFocused(false); }}
      onKeyDown={event => { if (event.key === "Escape" && open) { event.stopPropagation(); setQuery(""); } }}
      className="relative z-20 h-auto w-full max-w-xl overflow-visible bg-transparent p-0 sm:w-96">
      <CommandInput aria-label="Pesquisar configurações" placeholder="Pesquisar configurações…" value={query} onValueChange={setQuery} disabled={disabled} />
      <CommandList label="Resultados das configurações" hidden={!open} className="absolute inset-x-1 top-full mt-1 rounded-xl border border-border bg-popover p-1 shadow-lg">
        {open && (results.length ? <CommandGroup>{results.map(item => <CommandItem key={item.label} value={item.label} className="cursor-pointer gap-3"
          onMouseDown={event => event.preventDefault()} onSelect={() => { setQuery(""); onNavigate(item); }}>
          <span className="min-w-0 flex-1 truncate">{item.label}</span><span className="shrink-0 text-xs text-muted-foreground">{sectionLabels[item.section]}</span>
        </CommandItem>)}</CommandGroup> : <CommandEmpty>Nenhuma configuração encontrada.</CommandEmpty>)}
      </CommandList>
    </Command>
  </div>;
}
