import { useCallback, useEffect, useImperativeHandle, useRef, useState, type ReactNode, type Ref } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Extension, Node, EditorContent, NodeViewWrapper, ReactNodeViewRenderer, useEditor, type Editor, type JSONContent, type NodeViewProps } from "@tiptap/react";
import { Plugin } from "@tiptap/pm/state";
import { Fragment, Slice } from "@tiptap/pm/model";
import HardBreak from "@tiptap/extension-hard-break";
import CodeBlock from "@tiptap/extension-code-block";
import { MarkdownManager } from "@tiptap/markdown";
import { BookOpen, X } from "lucide-react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Hint } from "@/components/ui/hint";
import { InputGroup, InputGroupAddon } from "@/components/ui/input-group";
import { Command, CommandItem, CommandList } from "@/components/ui/command";
import { Skeleton } from "@/components/ui/skeleton";
import { BotAvatar } from "@/components/bots/BotAvatar";
import { markdownEditorExtensions, markdownNeedsSource } from "@/components/markdown-editor-extensions";
import type { BotAppearance } from "@/core/bots";
import { draftText, type ChatDraft, type MessagePart } from "@/core/chat";
import { skillError, skillsSnapshotSchema, type Skill } from "@/core/skills";

function SkillNode({ node, deleteNode, editor }: NodeViewProps) {
  const name = typeof node.attrs.name === "string" ? node.attrs.name : "Skill";
  return <NodeViewWrapper as="span" className="inline" contentEditable={false}>
    <Badge variant="outline" className="mx-0.5 inline-flex gap-1 border-onedark-purple/30 bg-onedark-purple/10 align-baseline text-onedark-purple">
      <BookOpen aria-hidden="true" />{name}
      <Hint content={`Remover ${name}`}><Button type="button" variant="ghost" size="icon" className="size-4 cursor-pointer rounded-full p-0 text-current hover:bg-onedark-purple/20" aria-label={`Remover skill ${name}`} disabled={!editor.isEditable} onClick={() => { if (editor.isEditable) { deleteNode(); editor.view.focus(); } }}><X /></Button></Hint>
    </Badge>
  </NodeViewWrapper>;
}
const SkillToken = Node.create({
  name: "skill", group: "inline", inline: true, atom: true, selectable: true,
  addAttributes: () => ({ id: { default: "" }, name: { default: "" } }),
  // Pasted HTML is deliberately not interpreted as an explicit skill invocation.
  parseHTML: () => [],
  renderHTML: ({ node }) => ["span", {}, `/${String(node.attrs.name)}`],
  renderText: ({ node }) => `/${String(node.attrs.name)}`,
  addNodeView: () => ReactNodeViewRenderer(SkillNode),
});

// AppKit navigation keys can leak through WKWebView as private-use text. Some
// paths replace that invalid input with U+FFFD before ProseMirror sees it.
function isUnsafeComposerCharacter(character: string): boolean {
  const code = character.codePointAt(0);
  if (code === undefined) return false;
  const control = code <= 0x08 || code === 0x0b || code === 0x0c || (code >= 0x0e && code <= 0x1f) || (code >= 0x7f && code <= 0x9f);
  const invalidScalar = code >= 0xd800 && code <= 0xdfff;
  const privateUse = (code >= 0xe000 && code <= 0xf8ff) || (code >= 0xf0000 && code <= 0xffffd) || (code >= 0x100000 && code <= 0x10fffd);
  const replacement = code === 0xfffc || code === 0xfffd;
  const noncharacter = (code >= 0xfdd0 && code <= 0xfdef) || (code & 0xffff) >= 0xfffe;
  return control || invalidScalar || privateUse || replacement || noncharacter;
}

function sanitizeComposerText(text: string): string {
  return Array.from(text).filter(character => !isUnsafeComposerCharacter(character)).join("");
}

const CleanComposerText = Extension.create({
  name: "cleanComposerText",
  addProseMirrorPlugins: () => [new Plugin({
    filterTransaction: transaction => {
      if (!transaction.docChanged) return true;
      let safe = true;
      transaction.doc.descendants(node => {
        if (node.isText && node.text && sanitizeComposerText(node.text) !== node.text) safe = false;
        return safe;
      });
      return safe;
    },
  })],
});

function inputDocument(draft: ChatDraft): JSONContent {
  const parts = draft.parts?.length ? draft.parts : [{ type: "text" as const, text: draft.content }];
  const skills = new Map<string, JSONContent>();
  let markdown = "";
  for (const part of parts) {
    if (part.type === "skill") {
      const token = `JARVISSKILL${crypto.randomUUID().replace(/-/g, "")}TOKEN`;
      skills.set(token, { type: "skill", attrs: { id: part.id, name: part.name } });
      markdown += token;
    } else if (part.type === "text") markdown += sanitizeComposerText(part.text);
  }
  if (!markdown) return { type: "doc", content: [{ type: "paragraph" }] };
  const expand = (node: JSONContent, code = false): JSONContent[] => {
    if (node.type === "text" && node.text) return node.text.split(code ? /(JARVISSKILL[a-f0-9]+TOKEN)/ : /(JARVISSKILL[a-f0-9]+TOKEN|\n)/).filter(Boolean).map(text =>
      skills.has(text) ? { ...skills.get(text), marks: node.marks } : (!code && text === "\n" ? { type: "hardBreak" } : { ...node, text }));
    return [{ ...node, ...(node.content ? { content: node.content.flatMap(child => expand(child, code || node.type === "codeBlock")) } : {}) }];
  };
  // Keep coding prompts literal when the visual parser cannot preserve their source.
  const document = markdownNeedsSource(markdown, composerMarkdown)
    ? { type: "doc", content: [{ type: "codeBlock", attrs: { source: true }, content: [{ type: "text", text: markdown }] }] }
    : composerMarkdown.parse(markdown);
  return expand(document)[0];
}

function readDraft(editor: Editor): ChatDraft {
  const parts: MessagePart[] = [];
  const skills = new Map<string, MessagePart>();
  const replace = (node: JSONContent): JSONContent => {
    if (node.type === "skill") {
      const token = `JARVISSKILL${crypto.randomUUID().replace(/-/g, "")}TOKEN`;
      skills.set(token, { type: "skill", id: String(node.attrs?.id), name: String(node.attrs?.name) });
      return { type: "text", text: token, marks: node.marks };
    }
    return { ...node, ...(node.content ? { content: node.content.map(replace) } : {}) };
  };
  const markdown = editor.isEmpty ? "" : composerMarkdown.serialize(replace(editor.getJSON()));
  for (const text of markdown.split(/(JARVISSKILL[a-f0-9]+TOKEN)/).filter(Boolean)) parts.push(skills.get(text) ?? { type: "text", text: sanitizeComposerText(text) });
  return { content: draftText(parts), ...(parts.some(part => part.type === "skill") ? { parts } : {}) };
}

const composerExtensions = [
  ...markdownEditorExtensions().map(extension => extension.name === "starterKit" ? extension.configure({ hardBreak: false, codeBlock: false }) : extension),
  // Existing drafts can contain an explicitly selected skill inside a code fence.
  CodeBlock.extend({
    content: "(text|skill)*",
    addAttributes() { return { ...this.parent?.(), source: { default: false, rendered: false, parseHTML: () => false } }; },
    renderMarkdown: (node, helpers, context) => node.attrs?.source
      ? helpers.renderChildren(node.content ?? [])
      : CodeBlock.config.renderMarkdown?.(node, helpers, context) ?? "",
  }),
  HardBreak.extend({ renderMarkdown: () => "\n" }), SkillToken, CleanComposerText,
];
const composerMarkdown = new MarkdownManager({ extensions: composerExtensions });

interface Query { kind: "skill" | "mention"; from: number; to: number; text: string }
type MentionCandidate = { id: string; name: string; description: string; appearance: BotAppearance; token: string };
function composerQuery(editor: Editor, hasMentions: boolean): Query | null {
  const { $from, empty, from } = editor.state.selection;
  if (!empty || !editor.isEditable) return null;
  const before = $from.parent.textBetween(0, $from.parentOffset, "\n", "\ufffc");
  const mention = hasMentions && /(?:^|[^\p{L}\p{N}\p{M}_@-])@([\p{L}\p{N}\p{M}_-]*)$/u.exec(before);
  if (mention) {
    const after = $from.parent.textBetween($from.parentOffset, $from.parent.content.size, "\n", "\ufffc");
    const tail = /^[\p{L}\p{N}\p{M}_-]* ?/u.exec(after)?.[0] ?? "";
    return { kind: "mention", from: from - mention[1].length - 1, to: from + tail.length, text: mention[1] };
  }
  const skill = /(?:^|\s)\/([^\s/\ufffc]*)$/.exec(before);
  return skill ? { kind: "skill", from: from - skill[1].length - 1, to: from, text: skill[1] } : null;
}
const searchable = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "").toLocaleLowerCase();
const origins = { jarvis: "Mutira", agents: ".agents", project: "Projeto", plugin: "Plugin" };
const editorProps = {
  attributes: (state: Editor["state"]) => ({ role: "textbox", "aria-label": "Mensagem", "aria-multiline": "true", spellcheck: "true", autocorrect: "on", autocapitalize: "sentences", "data-empty": String(state.doc.childCount === 1 && state.doc.firstChild?.content.size === 0), "data-placeholder": "Mensagem… / para skills", class: "skill-editor markdown-editor-prose min-h-[84px] max-h-64 w-full overflow-y-auto px-5 pt-4 pb-2 text-[14.5px] leading-relaxed text-foreground outline-none" }),
  transformPastedHTML: (html: string) => sanitizeComposerText(html),
  handlePaste: (view: Editor["view"], event: ClipboardEvent) => {
    if (event.clipboardData?.getData("text/html") && view.state.selection.$from.parent.type.name !== "codeBlock") return false;
    const text = event.clipboardData?.getData("text/plain");
    if (text === undefined) return false;
    if (view.state.selection.$from.parent.type.name === "codeBlock") view.dispatch(view.state.tr.insertText(sanitizeComposerText(text)));
    else {
      const content = inputDocument({ content: text }).content ?? [];
      const nodes = content.map(node => view.state.schema.nodeFromJSON(node));
      const fragment = Fragment.from(nodes);
      view.dispatch(view.state.tr.replaceSelection(content.some(node => node.attrs?.source) ? new Slice(fragment, 0, 0) : Slice.maxOpen(fragment)));
    }
    return true;
  },
  handleTextInput: (view: Editor["view"], from: number, to: number, text: string) => {
    const sanitized = sanitizeComposerText(text);
    if (sanitized === text) return false;
    if (sanitized) view.dispatch(view.state.tr.insertText(sanitized, from, to));
    return true;
  },
  handleDOMEvents: {
    beforeinput: (view: Editor["view"], event: InputEvent) => {
      if (event.inputType !== "insertText" || typeof event.data !== "string") return false;
      const sanitized = sanitizeComposerText(event.data);
      if (sanitized === event.data) return false;
      event.preventDefault();
      if (sanitized) {
        const { from, to } = view.state.selection;
        view.dispatch(view.state.tr.insertText(sanitized, from, to));
      }
      return true;
    },
  },
};

interface Props {
  draft: ChatDraft;
  onChange: (draft: ChatDraft) => void;
  onSend: () => void;
  disabled: boolean;
  compacting: boolean;
  working: boolean;
  children: ReactNode;
  attachments?: ReactNode;
  actions?: ReactNode;
  loading?: ReactNode;
  prediction?: string;
  onAcceptPrediction?: () => void;
  onDismissPrediction?: () => void;
  onFiles?: (files: File[]) => void;
  loadHistory?: (before?: number) => Promise<{ messages: string[]; before: number }>;
  mentions?: MentionCandidate[];
  ref?: Ref<{ focus: () => void }>;
}

export function SkillInput({ draft, onChange, onSend, disabled, compacting, working, children, attachments, actions, loading, prediction, onAcceptPrediction, onDismissPrediction, onFiles, loadHistory, mentions = [], ref }: Props) {
  const [query, setQuery] = useState<Query | null>(null);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const [catalog, setCatalog] = useState<{ skills?: Skill[]; error?: string } | null>(null);
  const [selected, setSelected] = useState("");
  const list = useRef<HTMLDivElement>(null);
  const activeRow = useRef<HTMLDivElement>(null);
  const current = useRef(draft);
  const history = useRef<{ messages: string[]; before?: number; index: number; empty: ChatDraft } | null>(null);
  const historyRequest = useRef(0);
  const historyLoading = useRef(false);
  const cancelHistory = useCallback(() => { history.current = null; historyRequest.current++; historyLoading.current = false; }, []);
  useEffect(() => cancelHistory, [cancelHistory]);
  // React may commit an older echo after a newer editor transaction. Only external
  // draft replacements (queue restoration / successful send) may reset the document.
  const emittedDrafts = useRef(new WeakSet<ChatDraft>());
  const [initialDocument] = useState(() => inputDocument(draft));
  const refreshQuery = (editor: Editor) => {
    const next = composerQuery(editor, mentions.length > 0);
    setQuery(next);
    if (next?.kind !== "skill") setCatalog(null);
    if (!next) { setDismissed(null); setSelected(""); }
  };
  const editor = useEditor({
    extensions: composerExtensions,
    content: initialDocument,
    editable: !disabled,
    editorProps: { ...editorProps, attributes: state => ({ ...editorProps.attributes(state), "data-placeholder": prediction ?? "Mensagem… / para skills", "data-prediction": String(Boolean(prediction)) }) },
    onUpdate: ({ editor }) => { cancelHistory(); const next = readDraft(editor); const files = current.current.parts?.filter(part => part.type === "attachment") ?? []; current.current = files.length ? { ...next, parts: [...(next.parts ?? [{ type: "text", text: next.content }]), ...files] } : next; emittedDrafts.current.add(current.current); onChange(current.current); refreshQuery(editor); },
    onSelectionUpdate: ({ editor }) => refreshQuery(editor),
    onBlur: () => { setQuery(null); setCatalog(null); },
    onFocus: ({ editor }) => refreshQuery(editor),
  });
  useImperativeHandle(ref, () => ({ focus: () => { if (editor && !editor.isDestroyed) { editor.commands.setTextSelection(editor.state.doc.content.size - 1); editor.view.focus(); } } }), [editor]);
  useEffect(() => {
    if (editor && !editor.isDestroyed && !emittedDrafts.current.has(draft) && JSON.stringify(draft) !== JSON.stringify(current.current)) {
      cancelHistory();
      const unchanged = JSON.stringify(inputDocument(draft)) === JSON.stringify(inputDocument(current.current));
      current.current = draft;
      if (unchanged) return;
      editor.commands.setContent(inputDocument(draft), { emitUpdate: false });
      editor.commands.setTextSelection(editor.state.doc.content.size - 1);
      setQuery(null);
    }
  }, [draft, editor, cancelHistory]);
  useEffect(() => {
    if (disabled) cancelHistory();
    if (!editor || editor.isDestroyed) return;
    editor.setEditable(!disabled, false);
    editor.view.dom.setAttribute("aria-disabled", String(disabled));
  }, [editor, disabled, cancelHistory]);
  useEffect(() => {
    if (!editor || editor.isDestroyed) return;
    editor.view.dom.setAttribute("data-placeholder", prediction ?? "Mensagem… / para skills");
    editor.view.dom.setAttribute("data-prediction", String(Boolean(prediction)));
    if (prediction) editor.view.dom.setAttribute("aria-description", "Previsão da próxima mensagem. Pressione TAB para aceitar sem enviar.");
    else editor.view.dom.removeAttribute("aria-description");
  }, [editor, prediction]);
  async function navigateHistory(direction: -1 | 1) {
    if (!editor || !loadHistory || historyLoading.current) return;
    let state = history.current ?? { messages: [], before: undefined, index: 0, empty: current.current };
    history.current = state;
    let index = state.index + direction;
    const request = ++historyRequest.current;
    historyLoading.current = true;
    try {
      while (index < 0 && (state.before === undefined || state.before > 0)) {
        const previous = state.before;
        const page = await loadHistory(previous);
        // An edit, external draft replacement or closed chat invalidates pending reads.
        if (request !== historyRequest.current || editor.isDestroyed || !editor.isEditable) return;
        state = { ...state, messages: [...page.messages, ...state.messages], index: state.index + page.messages.length, before: page.before };
        history.current = state;
        index += page.messages.length;
        if (previous !== undefined && page.before >= previous) break;
      }
      if (index < 0) return;
      const files = current.current.parts?.filter(part => part.type === "attachment") ?? [];
      const text = state.messages[index];
      const next: ChatDraft = index >= state.messages.length ? state.empty : files.length ? { content: text, parts: [{ type: "text", text }, ...files] } : { content: text };
      editor.commands.setContent(inputDocument(next), { emitUpdate: false });
      editor.commands.setTextSelection(editor.state.doc.content.size - 1);
      current.current = next;
      emittedDrafts.current.add(next);
      onChange(next);
      setQuery(null); setCatalog(null);
      if (index >= state.messages.length) cancelHistory();
      else history.current = { ...state, index };
    } catch {
      if (request === historyRequest.current) { cancelHistory(); toast.error("Não foi possível carregar o histórico de mensagens."); }
    } finally {
      if (request === historyRequest.current) historyLoading.current = false;
    }
  }
  const queryKey = query ? `${query.kind}:${query.from}:${query.text}` : null;
  const mentioning = query?.kind === "mention";
  const open = query !== null && dismissed !== queryKey && !disabled && (!mentioning || mentions.length > 0);
  const skillsOpen = open && !mentioning;
  useEffect(() => {
    if (!skillsOpen) return;
    let active = true;
    void invoke("list_skills").then(value => { if (active) setCatalog({ skills: skillsSnapshotSchema.parse(value).skills.filter(skill => skill.enabled) }); })
      .catch(cause => { if (active) setCatalog({ error: skillError(cause) }); });
    return () => { active = false; };
  }, [skillsOpen]);
  const attached = draft.parts?.filter(part => part.type === "skill").map(part => part.id) ?? [];
  const search = query?.text ?? "";
  const mentionSearch = searchable(search);
  const choices: (Skill | MentionCandidate)[] = mentioning
    ? mentions.filter(bot => searchable(bot.name).includes(mentionSearch) || bot.id.toLowerCase().startsWith(mentionSearch))
    : (catalog?.skills ?? []).filter(skill => !attached.includes(skill.id) && `${skill.name} ${skill.description}`.toLocaleLowerCase().includes(search.toLocaleLowerCase()));
  const activeChoice = choices.find(choice => choice.id === selected) ?? choices[0];
  const listLabel = mentioning ? "Bots para mencionar" : "Skills disponíveis";
  const choose = (choice: Skill | MentionCandidate) => {
    if (!editor || !query || disabled) return;
    const range = { from: query.from, to: query.to };
    if ("token" in choice) {
      editor.chain().focus().insertContentAt(range, { type: "text", text: `${choice.token} ` }).run();
    } else {
      if (attached.length >= 8) return;
      editor.chain().focus().insertContentAt(range, [{ type: "skill", attrs: { id: choice.id, name: choice.name } }, { type: "text", text: " " }]).run();
    }
    setQuery(null); setDismissed(null); setSelected("");
  };
  useEffect(() => {
    if (!editor || editor.isDestroyed) return;
    editor.view.dom.setAttribute("aria-expanded", String(open));
    if (open && list.current) editor.view.dom.setAttribute("aria-controls", list.current.id);
    else editor.view.dom.removeAttribute("aria-controls");
    if (open && activeRow.current) editor.view.dom.setAttribute("aria-activedescendant", activeRow.current.id);
    else editor.view.dom.removeAttribute("aria-activedescendant");
  }, [editor, open, activeChoice]);
  return <div onCompositionStartCapture={() => { cancelHistory(); onDismissPrediction?.(); }} onPasteCapture={event => {
    onDismissPrediction?.();
    const files = Array.from(event.clipboardData.files);
    if (files.length) { event.preventDefault(); event.stopPropagation(); if (!disabled) onFiles?.(files); }
  }} onKeyDownCapture={event => {
    if (event.nativeEvent.isComposing || editor?.view.composing || disabled) return;
    if (event.target === editor?.view.dom && event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) onDismissPrediction?.();
    if (event.key === "Tab" && !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey && event.target === editor?.view.dom && !current.current.content && prediction) {
      event.preventDefault(); event.stopPropagation(); onAcceptPrediction?.(); return;
    }
    if (open && event.target === editor?.view.dom) {
      if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); setDismissed(queryKey); setCatalog(null); return; }
      if ((!mentioning || choices.length) && ["ArrowDown", "ArrowUp"].includes(event.key) && !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey) {
        event.preventDefault(); event.stopPropagation();
        const index = choices.findIndex(choice => choice.id === activeChoice?.id);
        const next = choices[(index + (event.key === "ArrowDown" ? 1 : -1) + choices.length) % choices.length];
        if (next) setSelected(next.id);
        return;
      }
      if ((!mentioning || activeChoice) && (event.key === "Enter" || event.key === "Tab") && !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey) {
        event.preventDefault(); event.stopPropagation(); if (activeChoice) choose(activeChoice); return;
      }
    }
    if ((event.key === "ArrowUp" || event.key === "ArrowDown") && event.target === editor?.view.dom && editor.state.selection.empty && !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey && loadHistory && (history.current || (event.key === "ArrowUp" && current.current.content === ""))) {
      event.preventDefault(); event.stopPropagation();
      void navigateHistory(event.key === "ArrowUp" ? -1 : 1);
      return;
    }
    if (event.key === "Enter" && !event.shiftKey && event.target === editor?.view.dom) { event.preventDefault(); event.stopPropagation(); onSend(); }
  }}>
    {open && <Command label={listLabel} shouldFilter={false} value={activeChoice?.id ?? ""} onValueChange={setSelected} className="mx-3 mb-1 h-auto w-auto rounded-lg border border-border bg-card p-1 shadow-lg">
      <CommandList ref={list} label={listLabel} className="max-h-52">
        {!mentioning && !catalog ? <div role="status" aria-label="Carregando skills" className="flex flex-col gap-3 p-3">{[0, 1, 2].map(i => <div key={i} className="flex gap-3"><Skeleton className="size-5" /><Skeleton className="h-4 w-1/3" /><Skeleton className="h-4 flex-1" /></div>)}</div> : !mentioning && catalog?.error ? <p role="alert" className="p-3 text-xs text-destructive">{catalog.error}</p> : !mentioning && attached.length >= 8 ? <p className="p-3 text-xs text-muted-foreground">Limite de 8 skills por mensagem.</p> : choices.length === 0 ? <p role="status" className="p-3 text-xs text-muted-foreground">{mentioning ? "Nenhum bot encontrado." : "Nenhuma skill encontrada."}</p> : choices.map(choice => <CommandItem ref={choice.id === activeChoice?.id ? activeRow : undefined} key={choice.id} value={choice.id} onSelect={() => choose(choice)} onMouseDown={event => event.preventDefault()} className="cursor-pointer gap-2 py-2 text-xs [&>svg:last-child]:hidden">
          {"token" in choice ? <span aria-hidden="true" className="shrink-0"><BotAvatar appearance={choice.appearance} size="small" /></span> : <BookOpen className="text-onedark-purple" aria-hidden="true" />}
          <span className="truncate font-medium">{choice.name}</span><span className="min-w-0 flex-1 truncate text-muted-foreground">{choice.description}</span>{"origin" in choice && <span className="shrink-0 text-[10px] text-muted-foreground">{origins[choice.origin]}</span>}
        </CommandItem>)}
      </CommandList>
    </Command>}
    <InputGroup aria-label="Mensagem e opções de envio" aria-busy={compacting || Boolean(loading)} data-working={working || undefined} className="chat-composer relative isolate h-auto w-full flex-col items-stretch overflow-hidden rounded-2xl border-border bg-card focus-within:border-ring/60 focus-within:ring-1 focus-within:ring-ring/30 dark:bg-card has-disabled:opacity-100 has-disabled:bg-card dark:has-disabled:bg-card">
      {attachments}
      <div className={`relative min-w-0 w-full ${loading ? "min-h-24" : ""} ${actions ? "[&_.skill-editor]:pr-14" : ""}`}>
        <EditorContent editor={editor} aria-hidden={Boolean(loading)} className={loading ? "pointer-events-none blur-[3px] opacity-50 select-none" : undefined} />
        {loading && <div className="absolute inset-0 overflow-hidden bg-card/25">{loading}</div>}
      </div>
      {actions && <InputGroupAddon align="inline-end" className="absolute right-3 top-3 z-10 p-0">{actions}</InputGroupAddon>}
      <InputGroupAddon align="block-end" className="p-0 font-normal select-auto">{children}</InputGroupAddon>
    </InputGroup>
  </div>;
}
