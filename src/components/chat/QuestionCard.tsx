import { useCallback, useEffect, useId, useRef, useState } from "react";
import { Check, ChevronLeft, ChevronRight, PencilLine, Timer, X } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldLabel } from "@/components/ui/field";
import { Hint } from "@/components/ui/hint";
import { Input } from "@/components/TextInput";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { PendingQuestion, QuestionDraft, QuestionResponse } from "@/core/questions";
import { ExpandQuestionVisual, QuestionVisual } from "./QuestionVisual";

export function QuestionCard({ request, drafts, draftKey, onAnswer, onInteract, autoFocus = true, bubble = false, showPreviews = true }: {
  request: PendingQuestion;
  drafts: Map<string, QuestionDraft>;
  draftKey: string;
  onAnswer: (request: PendingQuestion, response: QuestionResponse) => Promise<boolean>;
  onInteract: (request: PendingQuestion) => Promise<boolean>;
  autoFocus?: boolean;
  bubble?: boolean;
  showPreviews?: boolean;
}) {
  const [draft, setDraft] = useState<QuestionDraft>(() => drafts.get(draftKey) ?? { index: 0, answers: {}, custom: {} });
  const [pending, setPending] = useState(false);
  const [remainingSeconds, setRemainingSeconds] = useState<number | null>(null);
  const submitting = useRef(false);
  const pausing = useRef(false);
  const [pausePending, setPausePending] = useState(false);
  const title = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const inputId = useId();
  const question = request.questions[draft.index];
  const answer = draft.answers[question.id];
  const last = draft.index === request.questions.length - 1;
  const ready = request.questions.every(item => draft.answers[item.id]?.value.trim());
  const otherAnswersReady = request.questions.every(item => item.id === question.id || draft.answers[item.id]?.value.trim());
  const hasRecommendations = request.questions.every(item => item.options.some(option => option.recommended));
  const automaticPaused = hasRecommendations && (draft.automaticPaused || !request.deadlineAt);
  const deadline = hasRecommendations && !automaticPaused && !pausePending ? request.deadlineAt : undefined;
  const interact = async () => {
    if (!request.deadlineAt || automaticPaused || pausing.current || submitting.current) return;
    pausing.current = true; setPausePending(true);
    try {
      if (await onInteract(request)) {
        setDraft(current => {
          const next = { ...current, automaticPaused: true };
          drafts.set(draftKey, next);
          return next;
        });
      }
    } finally { pausing.current = false; setPausePending(false); }
  };
  const update = (next: QuestionDraft) => {
    void interact();
    const updated = { ...next, automaticPaused: drafts.get(draftKey)?.automaticPaused };
    drafts.set(draftKey, updated); setDraft(updated);
  };
  const navigate = (index: number) => { update({ ...draft, index }); title.current?.focus(); };
  useEffect(() => { if (autoFocus) title.current?.focus(); }, [autoFocus]);
  const submitResponse = useCallback(async (response: QuestionResponse) => {
    if (submitting.current) return;
    submitting.current = true; setPending(true);
    const accepted = await onAnswer(request, response);
    if (accepted) drafts.delete(draftKey);
    else { submitting.current = false; setPending(false); }
  }, [draftKey, drafts, onAnswer, request]);
  const submit = (cancelled: boolean) => {
    if (!cancelled && !ready) return;
    void submitResponse({ cancelled, answers: cancelled ? [] : request.questions.map(item => draft.answers[item.id]) });
  };
  useEffect(() => {
    if (!deadline || pending) return;
    const tick = () => {
      const remaining = Math.max(0, Math.ceil((deadline - Date.now()) / 1_000));
      setRemainingSeconds(remaining);
    };
    const initial = window.setTimeout(tick, 0);
    const timer = window.setInterval(tick, 250);
    return () => { window.clearTimeout(initial); window.clearInterval(timer); };
  }, [deadline, pending]);
  const submitButton = <Button type="submit" size="sm" className="shrink-0 cursor-pointer rounded-full" disabled={pending || !answer?.value.trim()}>{last ? otherAnswersReady ? "Enviar respostas" : "Revisar" : "Avançar"}</Button>;
  return <Card size="sm" role="region" aria-label="Perguntas do Mutira" aria-busy={pending} className={bubble ? "w-full gap-3 rounded-2xl rounded-bl-md border border-border/70 bg-card py-3 shadow-none ring-0" : "mx-auto mb-3 max-w-4xl rounded-lg"}
    onPointerDownCapture={() => { void interact(); }}
    onKeyDownCapture={() => { void interact(); }}
    onFocusCapture={event => { if (event.target !== title.current) void interact(); }}
    onKeyDown={event => {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); submit(true); }
  }}>
    <CardHeader className="flex flex-row items-start justify-between gap-3">
      <CardTitle id={titleId} ref={title} tabIndex={-1} className="min-w-0 flex-1 break-words outline-none" aria-live="polite">{question.question}</CardTitle>
      <div className="flex shrink-0 items-center gap-1">
        {(automaticPaused || pausePending) && <span role="status" className="text-xs text-muted-foreground">{pausePending ? "Pausando resposta automática…" : "Resposta automática pausada"}</span>}
        {deadline && <Hint content="As recomendações serão enviadas ao fim da contagem. Interagir com a pergunta pausa a resposta automática."><Badge variant="outline" role={remainingSeconds === 0 ? "status" : undefined} aria-live={remainingSeconds === 0 ? "polite" : undefined} className="mr-1 gap-1 font-mono text-[10px] tabular-nums text-onedark-green">
          <Timer aria-hidden="true" className="size-3" />
          <span aria-hidden="true">{remainingSeconds === null ? "…" : remainingSeconds > 0 ? `${remainingSeconds}s` : "Enviando…"}</span>
          <span className="sr-only">{remainingSeconds === null ? "Calculando tempo para resposta recomendada automática" : remainingSeconds > 0 ? `Resposta recomendada automática em ${remainingSeconds} segundos` : "Enviando respostas recomendadas"}</span>
        </Badge></Hint>}
        {request.questions.length > 1 && <>
          <Hint content="Pergunta anterior"><Button variant="ghost" size="icon-xs" className="cursor-pointer" aria-label="Pergunta anterior" disabled={pending || draft.index === 0} onClick={() => navigate(draft.index - 1)}><ChevronLeft /></Button></Hint>
          <span className="text-xs tabular-nums text-muted-foreground">{draft.index + 1} de {request.questions.length}</span>
          <Hint content="Próxima pergunta"><Button variant="ghost" size="icon-xs" className="cursor-pointer" aria-label="Próxima pergunta" disabled={pending || last} onClick={() => navigate(draft.index + 1)}><ChevronRight /></Button></Hint>
        </>}
        {!bubble && <Hint content="Cancelar perguntas"><Button variant="ghost" size="icon-xs" className="cursor-pointer" aria-label="Cancelar perguntas" disabled={pending} onClick={() => submit(true)}><X /></Button></Hint>}
      </div>
    </CardHeader>
    <CardContent>
      <form className="flex flex-col gap-3" onSubmit={event => {
        event.preventDefault();
        if (pending || !answer?.value.trim()) return;
        if (last) { if (ready) submit(false); else navigate(request.questions.findIndex(item => !draft.answers[item.id]?.value.trim())); }
        else navigate(draft.index + 1);
      }}>
        {question.options.length > 0 && <ToggleGroup orientation="vertical" aria-labelledby={titleId} className={`max-h-[42vh] w-full overflow-y-auto ${showPreviews && question.options.some(option => option.preview) ? "grid grid-cols-1 items-start gap-2 sm:grid-cols-2" : ""}`} disabled={pending}
          value={answer?.selectedLabel ? [answer.selectedLabel] : []}
          onValueChange={values => {
            const label = values[0];
            if (typeof label === "string") update({ ...draft, answers: { ...draft.answers, [question.id]: { id: question.id, value: label, selectedLabel: label } } });
          }}>
          {question.options.map((option, index) => <div key={`${question.id}-${index}`} className="flex w-full min-w-0 flex-col"><ToggleGroupItem value={option.label} className="h-auto min-h-10 w-full cursor-pointer justify-start gap-3 px-3 py-2 text-left whitespace-normal">
            <Badge variant={bubble ? "secondary" : "outline"} className={`size-6 shrink-0 justify-center p-0 ${bubble ? "rounded-md bg-primary/10 font-mono text-onedark-blue" : "rounded-full"}`} aria-hidden="true">{bubble ? String.fromCharCode(65 + index) : index + 1}</Badge>
            <span className="flex min-w-0 flex-1 flex-col gap-1.5 break-words"><span className="flex flex-wrap items-center gap-2"><span>{option.label}</span>{option.recommended && <Badge variant="secondary" className="text-[9px] text-onedark-green">Recomendada</Badge>}</span>{showPreviews && option.preview && <span className="block w-full max-w-72"><QuestionVisual preview={option.preview} label={option.label} /></span>}{option.description && <span className="text-xs font-normal text-muted-foreground">{option.description}</span>}</span>
            {answer?.selectedLabel === option.label && <Check aria-hidden="true" data-icon="inline-end" />}
          </ToggleGroupItem>{showPreviews && option.preview && <ExpandQuestionVisual preview={option.preview} label={option.label} />}</div>)}
        </ToggleGroup>}
        <div className="flex items-center gap-2">
          <PencilLine aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
          <Field className="min-w-0 flex-1">
            <FieldLabel className="sr-only" htmlFor={inputId}>Sua resposta</FieldLabel>
            <Input id={inputId} placeholder="Escreva sua resposta…" value={answer?.selectedLabel ? "" : draft.custom[question.id] ?? ""} disabled={pending} maxLength={4000}
              onChange={event => {
                const value = event.target.value;
                update({ ...draft, custom: { ...draft.custom, [question.id]: value }, answers: { ...draft.answers, [question.id]: { id: question.id, value } } });
              }} />
          </Field>
          {!bubble && submitButton}
        </div>
        {bubble && <div className="flex justify-end gap-2">
          <Button type="button" size="sm" variant="ghost" disabled={pending} onClick={() => submit(true)} className="cursor-pointer rounded-full text-muted-foreground">Pular</Button>
          {submitButton}
        </div>}
      </form>
    </CardContent>
  </Card>;
}
