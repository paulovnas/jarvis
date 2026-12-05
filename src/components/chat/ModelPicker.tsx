import { Check, ChevronDown, RefreshCw } from "lucide-react";
import { executorOf, fastModeUnavailable, FAST_USAGE_NOTICE, supportsFastMode, type ExecutionSelection } from "@/core/executors";
import type { ProviderAccount, ProviderModel } from "@/core/provider-accounts";
import { ProviderIcon } from "@/components/ProviderIcon";
import { reasoningLabel, selectableReasoningLevels } from "@/core/reasoning";
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuSeparator, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Hint } from "@/components/ui/hint";
import { cn } from "@/lib/utils";

export interface ModelOptionDef extends Pick<ProviderModel, "reasoningLevels" | "defaultReasoningLevel"> {
  value: string;
  label: string;
  supportsFast?: boolean;
}

export interface ProviderModelGroup {
  provider: string;
  displayName?: string | null;
  executor?: "claude" | "muse";
  providerKind?: ProviderAccount["providerKind"];
  modelsStale?: boolean;
  models: ModelOptionDef[];
  emptyMessage?: string;
}


export type ModelSelection = ExecutionSelection;
export function ModelPicker({ modelGroups, selection, onSelect, onClear, clearLabel = "Nenhum", disabled = false, invalid = false, ariaLabel = "Selecionar modelo de IA", showProviderIdentity = false, allowFastMode = false, onRefresh, refreshing = false, emptyMessage = "Conecte um provedor em Configurações.", triggerClassName, side = "top", allowModelDefault = false }: { modelGroups: ProviderModelGroup[]; selection?: ModelSelection | null; onSelect: (selection: ModelSelection) => void; onClear?: () => void; clearLabel?: string; disabled?: boolean; invalid?: boolean; ariaLabel?: string; showProviderIdentity?: boolean; allowFastMode?: boolean; onRefresh?: () => void; refreshing?: boolean; emptyMessage?: string; triggerClassName?: string; side?: "top" | "bottom"; allowModelDefault?: boolean }) {
  const currentGroup = modelGroups.find(group => executorOf(group) === executorOf(selection) && group.models.some(model => model.value === selection?.model));
  const currentModelDef = currentGroup?.models.find(model => model.value === selection?.model);
  const reasoning = selection?.reasoning;
  const fastAvailable = supportsFastMode(currentGroup?.providerKind, currentModelDef, executorOf(selection));
  const fastRequested = selection?.serviceTier === "priority";
  const fastUnavailable = fastRequested && fastModeUnavailable(currentGroup?.providerKind, currentModelDef, executorOf(selection), currentGroup?.modelsStale);
  const displayModelLabel = currentModelDef ? `${currentModelDef.label}${reasoning ? ` · ${reasoningLabel(reasoning)}` : ""}` : selection ? `${selection.model.split("/").pop()} · Indisponível` : onClear ? clearLabel : modelGroups.some(group => group.models.length) ? "Escolher modelo" : "Nenhum modelo conectado";
  const providerLabel = showProviderIdentity && currentGroup ? currentGroup.displayName ?? currentGroup.provider : null;
  const displayLabel = `${providerLabel ? `${providerLabel} · ${displayModelLabel}` : displayModelLabel}${fastRequested ? fastUnavailable ? " · Fast indisponível" : " · Fast" : ""}`;
  const select = (group: ProviderModelGroup, model: ModelOptionDef, reasoning: string | null) => onSelect({ ...(group.executor ? { executor: group.executor } : {}), model: model.value, reasoning, ...(fastRequested && supportsFastMode(group.providerKind, model, group.executor) ? { serviceTier: "priority" as const } : {}) });
  return (<DropdownMenu>
              <DropdownMenuTrigger
                aria-label={ariaLabel}
                aria-invalid={invalid || fastUnavailable || undefined}
                disabled={disabled}
                className={cn("composer-model flex h-7.5 max-w-full cursor-pointer items-center gap-1 rounded-md px-2 font-mono text-[10px] font-medium shadow-none transition-colors focus-visible:ring-1 focus-visible:ring-ring", invalid || fastUnavailable ? "border border-destructive bg-destructive/10 text-destructive hover:bg-destructive/15" : "border-0 bg-transparent text-foreground hover:bg-secondary hover:text-foreground", triggerClassName)}
              >
                {providerLabel && <ProviderIcon kind={currentGroup?.executor === "claude" ? "claude-code" : currentGroup?.executor === "muse" ? "muse-code" : currentGroup?.providerKind ?? "custom"} className="size-3.5 text-onedark-cyan" />}
                <Hint content={showProviderIdentity ? displayLabel : selection?.model} whenTruncated><span className="min-w-0 truncate">{displayLabel}</span></Hint>
                <ChevronDown className="size-3 shrink-0 text-muted-foreground" />
              </DropdownMenuTrigger>

              <DropdownMenuContent
                align="end"
                side={side}
                sideOffset={8}
                className="min-w-[220px] border-border bg-card p-1.5 text-foreground"
              >
                {selection && (allowFastMode && fastAvailable || fastRequested) && <><DropdownMenuSub>
                  <DropdownMenuSubTrigger className="cursor-pointer text-xs">Velocidade<span className="ml-auto text-muted-foreground">{fastRequested ? "Fast" : "Normal"}</span></DropdownMenuSubTrigger>
                  <DropdownMenuSubContent className="w-60">
                    <DropdownMenuRadioGroup aria-label="Velocidade" value={fastRequested ? "priority" : "normal"} onValueChange={value => { if (value !== "normal" && (value !== "priority" || !allowFastMode || !fastAvailable)) return; const next = { ...selection }; delete next.serviceTier; if (value === "priority") next.serviceTier = "priority"; onSelect(next); }}>
                      <DropdownMenuRadioItem closeOnClick value="normal" className="cursor-pointer">Normal</DropdownMenuRadioItem>
                      <DropdownMenuRadioItem closeOnClick value="priority" disabled={!allowFastMode || !fastAvailable} className="cursor-pointer">Fast</DropdownMenuRadioItem>
                    </DropdownMenuRadioGroup>
                    <DropdownMenuGroup><DropdownMenuLabel className="max-w-60 whitespace-normal text-xs font-normal text-muted-foreground">{fastUnavailable ? "Fast não está disponível neste provedor ou modelo. Selecione Normal ou outro modelo." : FAST_USAGE_NOTICE}</DropdownMenuLabel></DropdownMenuGroup>
                  </DropdownMenuSubContent>
                </DropdownMenuSub><DropdownMenuSeparator /></>}
                {onClear && <><DropdownMenuItem className="cursor-pointer justify-between text-xs" onClick={onClear}>{clearLabel}{!selection && <Check className="size-3 text-primary" />}</DropdownMenuItem><DropdownMenuSeparator /></>}
                {modelGroups.length === 0 ? (
                  <DropdownMenuGroup>
                    <DropdownMenuLabel className="px-2.5 py-2 text-xs font-normal text-muted-foreground">
                      {emptyMessage}
                    </DropdownMenuLabel>
                  </DropdownMenuGroup>
                ) : (
                  modelGroups.map((group) => (
                    <DropdownMenuSub key={group.provider}>
                        <DropdownMenuSubTrigger className="cursor-pointer gap-2 py-2 font-mono text-xs text-onedark-cyan">
                          <ProviderIcon kind={group.executor === "claude" ? "claude-code" : group.executor === "muse" ? "muse-code" : group.providerKind ?? "custom"} className="size-4" />
                          {group.displayName ?? group.provider}
                        </DropdownMenuSubTrigger>
                      <DropdownMenuSubContent className="max-h-[min(480px,70vh)] min-w-[220px] overflow-y-auto border-border bg-card p-1.5 text-foreground">
                        {!group.models.length && <DropdownMenuGroup><DropdownMenuLabel className="max-w-64 whitespace-normal text-xs font-normal text-muted-foreground">{group.emptyMessage ?? "Nenhum modelo disponível."}</DropdownMenuLabel></DropdownMenuGroup>}
                        {group.models.map((option) => {
                          const isSelected = group === currentGroup && option.value === currentModelDef?.value;
                          const levels = selectableReasoningLevels(option.reasoningLevels);

                          if (levels.length > 0) {
                            return (
                              <DropdownMenuSub key={option.value}>
                                <DropdownMenuSubTrigger
                                  className={`cursor-pointer py-1.5 pl-3 pr-2 text-xs hover:bg-secondary ${
                                    isSelected
                                      ? "font-medium text-[#61afef]"
                                      : "text-foreground"
                                  }`}
                                >
                                  <span className="flex-1 truncate">{option.label}</span>
                                  {isSelected && reasoning && (
                                    <span className="mr-1 text-[10px] text-muted-foreground">
                                      {reasoningLabel(reasoning)}
                                    </span>
                                  )}
                                </DropdownMenuSubTrigger>
                                <DropdownMenuSubContent className="min-w-[130px] border-border bg-card p-1 text-foreground">
                                  <DropdownMenuGroup>
                                    <DropdownMenuLabel className="px-2 py-1 text-[10px] font-medium text-muted-foreground">
                                      Raciocínio
                                    </DropdownMenuLabel>
                                    {allowModelDefault && <DropdownMenuItem onClick={() => select(group, option, null)} className="cursor-pointer px-2.5 py-1.5 text-xs">Padrão do modelo</DropdownMenuItem>}
                                    {levels.map((level) => (
                                      <DropdownMenuItem
                                        key={level}
                                        onClick={() => {
                                          select(group, option, level);
                                        }}
                                        className={`flex cursor-pointer items-center justify-between px-2.5 py-1.5 text-xs hover:bg-secondary ${
                                          isSelected && reasoning === level
                                            ? "bg-secondary/50 font-medium text-[#61afef]"
                                            : "text-foreground"
                                        }`}
                                      >
                                        <span>{reasoningLabel(level)}</span>
                                        {isSelected && reasoning === level && (
                                          <Check className="size-3 text-[#61afef]" />
                                        )}
                                      </DropdownMenuItem>
                                    ))}
                                  </DropdownMenuGroup>
                                </DropdownMenuSubContent>
                              </DropdownMenuSub>
                            );
                          }

                          return (
                            <DropdownMenuItem
                              key={option.value}
                              onClick={() => {
                                select(group, option, null);
                              }}
                              className={`flex cursor-pointer items-center justify-between py-1.5 pl-3 pr-2 text-xs hover:bg-secondary ${
                                isSelected
                                  ? "font-medium text-[#61afef]"
                                  : "text-foreground"
                              }`}
                            >
                              <span>{option.label}</span>
                              {isSelected && <Check className="size-3 text-[#61afef]" />}
                            </DropdownMenuItem>
                          );
                        })}
                      </DropdownMenuSubContent>
                    </DropdownMenuSub>
                  ))
                )}
                {onRefresh && <>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem className="cursor-pointer gap-2 text-xs" disabled={refreshing} onClick={onRefresh}>
                    <RefreshCw className={`size-3.5 ${refreshing ? "animate-spin motion-reduce:animate-none" : ""}`} />
                    {refreshing ? "Atualizando modelos…" : "Atualizar lista de modelos"}
                  </DropdownMenuItem>
                </>}
              </DropdownMenuContent>
            </DropdownMenu>);
}
